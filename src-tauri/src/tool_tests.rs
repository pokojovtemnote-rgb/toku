use std::fs;

use serde_json::json;

use crate::tools::{files::Workspace, web};
/// Tempdirs live under the real temp root: on CI the short Windows path
/// (`RUNNER~1`) and the macOS `/var` symlink both fail the workspace
/// validator, so resolve the root before creating the directory.
fn tempdir() -> tempfile::TempDir {
    let base = std::fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
    tempfile::Builder::new()
        .prefix("toku-test-")
        .tempdir_in(base)
        .unwrap()
}

#[tokio::test]
async fn edit_dispatch_requires_approval_and_can_roll_back_by_event_edit_id() {
    use crate::chat::ChatRuntime;
    use crate::db::Db;
    use crate::secrets::MemorySecrets;
    use crate::tools::{dispatch::Dispatch, Approval, Toggles, ToolState};

    let dir = tempdir();
    let path = dir.path().join("sample.txt");
    fs::write(&path, "before\n").unwrap();
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    db.set_tool_setting("workspace", dir.path().to_str())
        .unwrap();
    let state = ToolState::default();
    let secrets = MemorySecrets::default();
    let dispatch = Dispatch::new(
        &db,
        &state,
        &secrets,
        Toggles {
            files: true,
            ..Default::default()
        },
    )
    .unwrap();
    let chat = ChatRuntime::default();
    let job = chat.start("stream", "main").unwrap();
    let args = json!({"path":"sample.txt","content":"after\n"});
    let rejected = dispatch
        .execute("fs_propose_edit", Some(&args), &job, "reject", |approval| {
            assert!(matches!(approval, Approval::Edit { .. }));
            assert_eq!(fs::read_to_string(&path).unwrap(), "before\n");
            chat.respond("main", "stream", "reject", false, None)
                .unwrap();
        })
        .await
        .unwrap();
    assert!(rejected.is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), "before\n");
    let mut id = String::new();
    let applied = dispatch
        .execute("fs_propose_edit", Some(&args), &job, "apply", |approval| {
            let Approval::Edit { edit_id, diff, .. } = approval else {
                panic!("expected edit approval");
            };
            assert!(diff.contains("-before\n+after\n"));
            assert_eq!(fs::read_to_string(&path).unwrap(), "before\n");
            id = edit_id;
            chat.respond("main", "stream", "apply", true, None).unwrap();
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(applied["editId"], id);
    assert_eq!(fs::read_to_string(&path).unwrap(), "after\n");
    state.rollback(&id).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "before\n");
    assert!(state.rollback(&id).is_err());
}

#[tokio::test]
async fn write_dispatch_creates_a_new_file_only_after_approval_and_rolls_back() {
    use crate::chat::ChatRuntime;
    use crate::db::Db;
    use crate::secrets::MemorySecrets;
    use crate::tools::{dispatch::Dispatch, Approval, Toggles, ToolState};

    let dir = tempdir();
    let path = dir.path().join("created.txt");
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    db.set_tool_setting("workspace", dir.path().to_str())
        .unwrap();
    let state = ToolState::default();
    let secrets = MemorySecrets::default();
    let dispatch = Dispatch::new(
        &db,
        &state,
        &secrets,
        Toggles {
            files: true,
            ..Default::default()
        },
    )
    .unwrap();
    let chat = ChatRuntime::default();
    let job = chat.start("stream", "main").unwrap();
    let args = json!({"path":"created.txt","content":"hello\nworld\n"});
    let rejected = dispatch
        .execute("fs_write", Some(&args), &job, "reject", |approval| {
            let Approval::Edit { diff, .. } = approval else {
                panic!("expected create approval");
            };
            assert!(diff.starts_with("--- /dev/null\n+++ b/created.txt\n"));
            assert!(diff.contains("+hello\n+world\n"));
            assert!(!path.exists());
            chat.respond("main", "stream", "reject", false, None)
                .unwrap();
        })
        .await
        .unwrap();
    assert!(rejected.is_none());
    assert!(!path.exists());
    let mut id = String::new();
    let applied = dispatch
        .execute("fs_write", Some(&args), &job, "apply", |approval| {
            let Approval::Edit { edit_id, diff, .. } = approval else {
                panic!("expected create approval");
            };
            assert!(diff.starts_with("--- /dev/null\n+++ b/created.txt\n"));
            assert!(!path.exists());
            id = edit_id;
            chat.respond("main", "stream", "apply", true, None).unwrap();
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(applied["editId"], id);
    assert_eq!(applied["path"], "created.txt");
    assert_eq!(applied["created"], true);
    assert!(applied["diff"]
        .as_str()
        .unwrap()
        .starts_with("--- /dev/null\n+++ b/created.txt\n"));
    assert_eq!(fs::read_to_string(&path).unwrap(), "hello\nworld\n");
    state.rollback(&id).unwrap();
    assert!(!path.exists());
    assert!(state.rollback(&id).is_err());
}

#[test]
fn create_rejects_existing_targets_missing_parents_and_path_traversal() {
    let dir = tempdir();
    let existing = dir.path().join("existing.txt");
    fs::write(&existing, "old\n").unwrap();
    let workspace = Workspace::open(dir.path()).unwrap();
    let error = workspace.create("existing.txt", "new\n").err().unwrap();
    assert_eq!(error.code, "file_exists");
    assert_eq!(fs::read_to_string(&existing).unwrap(), "old\n");
    for path in [
        "../outside.txt",
        ".git/config",
        "missing/nested.txt",
        "external/file.txt",
    ] {
        assert!(workspace.create(path, "new\n").is_err(), "{path}");
    }
    let edit = workspace.create("new.txt", "").unwrap();
    assert!(edit.created);
    assert!(edit.diff.starts_with("--- /dev/null\n+++ b/new.txt\n"));
    edit.apply(&workspace).unwrap();
    assert_eq!(fs::read_to_string(dir.path().join("new.txt")).unwrap(), "");
    edit.rollback(&workspace).unwrap();
    assert!(!dir.path().join("new.txt").exists());
}

#[tokio::test]
async fn mcp_dispatch_never_connects_for_a_denied_or_unapproved_call() {
    use crate::chat::ChatRuntime;
    use crate::db::Db;
    use crate::providers::ProviderProtocol;
    use crate::secrets::MemorySecrets;
    use crate::tools::{dispatch::Dispatch, mcp, Approval, Toggles, ToolState};

    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let record = mcp::Record {
        config: mcp::Config {
            id: "fixture".into(),
            name: "Fixture".into(),
            enabled: true,
            transport: mcp::Transport::Http,
            url: Some(format!("http://{}", server.local_addr().unwrap())),
            allowed_tools: vec!["echo".into()],
            ..Default::default()
        },
        tools: ["echo", "hidden"]
            .into_iter()
            .map(|name| mcp::McpTool {
                name: name.into(),
                description: name.into(),
                input_schema: json!({"type":"object"}),
            })
            .collect(),
        ..Default::default()
    };
    db.mcp_save_record(&record).unwrap();
    let state = ToolState::default();
    let secrets = MemorySecrets::default();
    let dispatch = Dispatch::new(
        &db,
        &state,
        &secrets,
        Toggles {
            mcp: true,
            ..Default::default()
        },
    )
    .unwrap();
    let definitions = dispatch.definitions(ProviderProtocol::Openai).unwrap();
    assert_eq!(definitions.as_array().unwrap().len(), 1);
    let name = definitions[0]["function"]["name"].as_str().unwrap();
    let chat = ChatRuntime::default();
    let job = chat.start("stream", "main").unwrap();
    let rejected = dispatch
        .execute(name, Some(&json!({})), &job, "reject", |approval| {
            assert!(matches!(approval, Approval::Mcp { tool, .. } if tool == "echo"));
            assert_eq!(
                server.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            chat.respond("main", "stream", "reject", false, None)
                .unwrap();
        })
        .await
        .unwrap();
    assert!(rejected.is_none());
    assert_eq!(
        server.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    db.mcp_delete_record(&record.config.id).unwrap();
    assert!(dispatch
        .execute(name, Some(&json!({})), &job, "deleted", |_| panic!(
            "deleted server asked for approval"
        ))
        .await
        .is_err());
}

#[test]
fn workspace_rejects_parent_git_and_external_links() {
    let parent = tempdir();
    let root = parent.path().join("workspace");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join(".git")).unwrap();
    fs::write(root.join(".git/config"), "secret").unwrap();
    fs::write(parent.path().join("outside"), "secret").unwrap();
    fs::hard_link(parent.path().join("outside"), root.join("hardlink")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(parent.path(), root.join("external")).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(root.join("external"))
        .arg(parent.path())
        .output()
        .unwrap()
        .status
        .success());
    let workspace = Workspace::open(&root).unwrap();
    for path in [
        "../outside",
        ".git/config",
        ".GIT/config",
        "external/outside",
        "hardlink",
        parent.path().join("outside").to_str().unwrap(),
    ] {
        assert!(workspace.read(path, 1, 10).is_err(), "{path}");
    }
    assert!(workspace.list("external").is_err());
}

#[test]
fn proposed_edit_does_not_replace_a_different_file_with_identical_contents() {
    let dir = tempdir();
    let path = dir.path().join("sample.txt");
    fs::write(&path, "before\n").unwrap();
    let workspace = Workspace::open(dir.path()).unwrap();
    let edit = workspace.propose("sample.txt", "after\n").unwrap();
    fs::rename(&path, dir.path().join("moved.txt")).unwrap();
    fs::write(&path, "before\n").unwrap();
    assert_eq!(edit.apply(&workspace).unwrap_err().code, "edit_conflict");
    assert_eq!(fs::read_to_string(path).unwrap(), "before\n");
}

#[test]
fn proposed_edit_is_inert_then_applies_and_rolls_back_with_conflict_checks() {
    let dir = tempdir();
    let path = dir.path().join("sample.txt");
    fs::write(&path, "before\n").unwrap();
    let workspace = Workspace::open(dir.path()).unwrap();
    let edit = workspace.propose("sample.txt", "after\n").unwrap();
    assert!(edit.diff.contains("-before\n+after\n"));
    assert_eq!(fs::read_to_string(&path).unwrap(), "before\n");
    fs::write(&path, "other\n").unwrap();
    assert_eq!(edit.apply(&workspace).unwrap_err().code, "edit_conflict");
    fs::write(&path, "before\n").unwrap();
    edit.apply(&workspace).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "after\n");
    fs::write(&path, "later\n").unwrap();
    assert_eq!(edit.rollback(&workspace).unwrap_err().code, "edit_conflict");
    fs::write(&path, "after\n").unwrap();
    edit.rollback(&workspace).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "before\n");
}

#[tokio::test]
async fn web_rejects_loopback_and_metadata_before_connecting() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    for url in [
        format!("http://{}/", listener.local_addr().unwrap()),
        "http://169.254.169.254/".into(),
        "http://[::ffff:127.0.0.1]/".into(),
    ] {
        let error = web::fetch(&url).await.unwrap_err();
        assert_eq!(error.code, "web_blocked");
        assert!(error.message.contains("private"));
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[tokio::test]
async fn terminal_requires_a_bound_one_use_decision_and_runs_only_the_final_command() {
    use crate::chat::ChatRuntime;
    use crate::tools::terminal;

    let runtime = ChatRuntime::default();
    let job = runtime.start("stream", "main").unwrap();
    let dir = tempdir();
    let output = dir.path().join("approved.txt");
    let request = terminal::Proposal::new(dir.path(), "echo original > original.txt").unwrap();
    let waiting = request.execute(&job, "call", |_| {
        assert!(!output.exists());
        assert!(runtime
            .respond("other", "stream", "call", true, Some("echo wrong".into()))
            .is_err());
        assert!(runtime
            .respond("main", "wrong", "call", true, Some("echo wrong".into()))
            .is_err());
        assert!(runtime
            .respond("main", "stream", "wrong", true, Some("echo wrong".into()))
            .is_err());
        assert!(runtime
            .respond("main", "stream", "call", true, None)
            .is_err());
        runtime
            .respond(
                "main",
                "stream",
                "call",
                true,
                Some("echo approved > approved.txt".into()),
            )
            .unwrap();
        assert!(runtime
            .respond("main", "stream", "call", true, Some("echo again".into()))
            .is_err());
    });
    assert!(!output.exists());
    assert!(waiting.await.unwrap().is_some());
    assert_eq!(fs::read_to_string(output).unwrap().trim(), "approved");
    assert!(!dir.path().join("original.txt").exists());
    let rejected = request
        .execute(&job, "rejected", |_| {
            runtime
                .respond("main", "stream", "rejected", false, None)
                .unwrap();
        })
        .await
        .unwrap();
    assert!(rejected.is_none());
    assert!(!dir.path().join("original.txt").exists());
    let cancelled = request
        .execute(&job, "cancelled", |_| {
            runtime.abort("stream", "main");
            assert!(runtime
                .respond(
                    "main",
                    "stream",
                    "cancelled",
                    true,
                    Some("echo late > original.txt".into())
                )
                .is_err());
        })
        .await
        .unwrap();
    assert!(cancelled.is_none());
}

#[tokio::test]
async fn http_mcp_accepts_sse_before_eof_and_sends_negotiated_headers() {
    use crate::tools::mcp::{Config, Session, Transport};
    use std::io::Write;
    use std::time::Duration;
    use tiny_http::{Header, Response, Server};

    let server = Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", server.server_addr());
    let (release, hold) = std::sync::mpsc::channel();
    let peer = std::thread::spawn(move || {
        for expected in [
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call",
        ] {
            let mut request = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            let body: serde_json::Value = serde_json::from_reader(request.as_reader()).unwrap();
            assert_eq!(body["method"], expected);
            assert_eq!(request.url(), "/mcp");
            let header = |name| {
                request
                    .headers()
                    .iter()
                    .find(|header| header.field.equiv(name))
                    .unwrap()
                    .value
                    .as_str()
            };
            assert_eq!(header("authorization"), "Bearer test-auth");
            if expected != "initialize" {
                assert_eq!(header("mcp-session-id"), "test-session");
                assert_eq!(header("mcp-protocol-version"), "2025-03-26");
            }
            match expected {
                "notifications/initialized" => request.respond(Response::empty(202)).unwrap(),
                "tools/call" => {
                    let mut writer = request.into_writer();
                    let event = format!(
                        "data: {}\n\n",
                        json!({
                            "jsonrpc":"2.0","id": body["id"],"result":{"content":[{"type":"text","text":"echo"}]}
                        })
                    );
                    write!(writer, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n", event.len(), event).unwrap();
                    writer.flush().unwrap();
                    hold.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                _ => {
                    let result = if expected == "initialize" {
                        json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
                    } else {
                        json!({"tools":[{"name":"echo","inputSchema":{"type":"object"}}]})
                    };
                    request
                        .respond(
                            Response::from_string(
                                json!({"jsonrpc":"2.0","id":body["id"],"result":result})
                                    .to_string(),
                            )
                            .with_header(
                                Header::from_bytes("content-type", "application/json").unwrap(),
                            )
                            .with_header(
                                Header::from_bytes("mcp-session-id", "test-session").unwrap(),
                            ),
                        )
                        .unwrap();
                }
            }
        }
    });
    let config = Config {
        id: "http".into(),
        name: "HTTP fixture".into(),
        enabled: true,
        transport: Transport::Http,
        url: Some(url),
        ..Default::default()
    };
    let mut session = Session::connect(&config, Some("test-auth")).await.unwrap();
    assert_eq!(session.list().await.unwrap()[0].name, "echo");
    let reply = tokio::time::timeout(Duration::from_secs(3), session.call("echo", &json!({})))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reply["content"][0]["text"], "echo");
    release.send(()).unwrap();
    peer.join().unwrap();
}

#[tokio::test]
async fn stdio_mcp_initializes_lists_and_calls_a_real_benign_server() {
    use crate::tools::mcp::{Config, Session, Transport};

    let config = Config {
        id: "fixture".into(),
        name: "Fixture".into(),
        enabled: true,
        transport: Transport::Stdio,
        command: Some(std::env::current_exe().unwrap().to_string_lossy().into()),
        args: vec![
            "--exact".into(),
            "tool_tests::stdio_fixture".into(),
            "--nocapture".into(),
            "--ignored".into(),
        ],
        url: None,
        allowed_tools: vec!["echo".into()],
    };
    let mut session = Session::connect(&config, None).await.unwrap();
    assert_eq!(session.list().await.unwrap()[0].name, "echo");
    assert_eq!(
        session
            .call("echo", &json!({"text":"hello"}))
            .await
            .unwrap()["content"][0]["text"],
        "hello"
    );
}

#[test]
#[ignore = "spawned as a stdio MCP peer by the transport test"]
fn stdio_fixture() {
    use serde_json::Value;
    use std::io::{BufRead, Write};

    println!(); // Separate the test harness prefix from JSON-RPC output.
    let mut initialized = false;
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        let result = match request["method"].as_str().unwrap() {
            "initialize" => {
                json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
            }
            "notifications/initialized" => {
                initialized = true;
                continue;
            }
            "tools/list" if initialized => {
                json!({"tools":[{"name":"echo","inputSchema":{"type":"object"}}]})
            }
            "tools/call" if initialized => {
                json!({"content":[{"type":"text","text":request["params"]["arguments"]["text"]}]})
            }
            _ => panic!("unexpected fixture request: {request}"),
        };
        println!(
            "{}",
            json!({"jsonrpc":"2.0","id":request["id"],"result":result})
        );
        std::io::stdout().flush().unwrap();
    }
}

#[tokio::test]
async fn shutdown_waits_for_the_http_mcp_session_delete() {
    use crate::tools::mcp::{Config, Record, Transport};
    use crate::tools::ToolState;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tiny_http::{Header, Method, Response, Server};

    let server = Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", server.server_addr());
    let deleted = Arc::new(AtomicBool::new(false));
    let observed = deleted.clone();
    let peer = std::thread::spawn(move || {
        let mut init = server
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        let body: serde_json::Value = serde_json::from_reader(init.as_reader()).unwrap();
        assert_eq!(body["method"], "initialize");
        init.respond(
            Response::from_string(
                json!({
                    "jsonrpc": "2.0",
                    "id": body["id"],
                    "result": { "protocolVersion": "2025-03-26" }
                })
                .to_string(),
            )
            .with_header(Header::from_bytes("content-type", "application/json").unwrap())
            .with_header(Header::from_bytes("mcp-session-id", "shutdown-fixture").unwrap()),
        )
        .unwrap();
        server
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap()
            .respond(Response::empty(202))
            .unwrap();
        let delete = server
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        assert_eq!(*delete.method(), Method::Delete);
        let header = |name| {
            delete
                .headers()
                .iter()
                .find(|header| header.field.equiv(name))
                .unwrap()
                .value
                .as_str()
        };
        assert_eq!(header("mcp-session-id"), "shutdown-fixture");
        assert_eq!(header("mcp-protocol-version"), "2025-03-26");
        std::thread::sleep(Duration::from_millis(100));
        observed.store(true, Ordering::Release);
        delete.respond(Response::empty(204)).unwrap();
    });
    let tools = Arc::new(ToolState::default());
    let active = tools.clone();
    let (ready, wait) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        active
            .run_mcp(|operation| async {
                let record = Record {
                    config: Config {
                        id: "fixture".into(),
                        name: "HTTP fixture".into(),
                        enabled: true,
                        transport: Transport::Http,
                        url: Some(url),
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let _session = record.connect(None, operation).await?;
                ready.send(()).unwrap();
                std::future::pending::<crate::error::AppResult<()>>().await
            })
            .await
    });
    wait.await.unwrap();
    tools.shutdown_mcp().await;
    assert!(
        deleted.load(Ordering::Acquire),
        "shutdown must wait for DELETE"
    );
    assert_eq!(task.await.unwrap().unwrap_err().code, "app_shutting_down");
    peer.join().unwrap();
}
