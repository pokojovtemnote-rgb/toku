use std::io::Write;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};
use tiny_http::{Header, Request, Response, Server};

use super::runtime::{has_output_loop, ThinkSplitter};
use super::*;
use crate::db::Db;
use crate::providers::ProviderProtocol;

fn request() -> ChatStreamReq {
    serde_json::from_value(json!({
        "streamId": "test-stream",
        "conversationId": null,
        "target": {
            "kind": "provider", "modelId": "model", "modelName": "Model",
            "providerId": "provider", "providerName": "Provider", "preset": "custom",
            "supportsVision": true
        },
        "messages": [
            {"role": "system", "content": "System prompt"},
            {"role": "user", "content": "Describe this", "attachments": [
                {"id": "image", "kind": "image", "mime": "image/png", "name": "picture.png", "dataBase64": "AA=="}
            ]}
        ],
        "temperature": 0.5
    })).unwrap()
}

fn endpoint(base_url: String, protocol: ProviderProtocol) -> TargetEndpoint {
    TargetEndpoint {
        base_url,
        protocol,
        preset: "custom".into(),
        key: Some("example-key".into()),
        model: "model".into(),
        model_label: "Model".into(),
        provider_id: Some("provider".into()),
        local_context: None,
        supports_vision: true,
    }
}

fn serve(action: impl FnOnce(Request) + Send + 'static) -> (String, std::thread::JoinHandle<()>) {
    let server = Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", server.server_addr());
    (
        url,
        std::thread::spawn(move || {
            let request = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            action(request);
        }),
    )
}

fn header<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|header| header.field.equiv(name))
        .map(|header| header.value.as_str())
}

fn respond(request: Request, body: impl Into<String>) {
    request
        .respond(
            Response::from_string(body)
                .with_header(Header::from_bytes("Content-Type", "text/event-stream").unwrap()),
        )
        .unwrap();
}

#[test]
fn think_tags_are_split_at_every_byte_boundary() {
    let text = "a<think>b<think>c</think>d</think>e<THINK>F</THINK><th";
    for boundary in 0..=text.len() {
        let mut splitter = ThinkSplitter::default();
        let mut output = (String::new(), String::new());
        let mut emit = |reasoning, delta: &str| {
            if reasoning {
                output.1.push_str(delta);
            } else {
                output.0.push_str(delta);
            }
        };
        splitter.feed(&text[..boundary], &mut emit);
        splitter.feed(&text[boundary..], &mut emit);
        splitter.flush(emit);
        assert_eq!(
            output,
            ("ae<THINK>F</THINK>".into(), "bcd".into()),
            "split at {boundary}"
        );
    }
    let mut splitter = ThinkSplitter::default();
    let mut output = String::new();
    for byte in b"x<think>y</think>z" {
        splitter.feed(
            std::str::from_utf8(std::slice::from_ref(byte)).unwrap(),
            |reasoning, text| {
                output.push_str(if reasoning { "!" } else { "" });
                output.push_str(text);
            },
        );
    }
    assert_eq!(output, "x!yz");
}

#[tokio::test]
async fn openai_stream_sends_vision_and_persists_reasoning_and_usage() {
    let (url, server) = serve(|mut request| {
        assert_eq!(request.url(), "/v1/chat/completions");
        assert_eq!(
            header(&request, "authorization"),
            Some("Bearer example-key")
        );
        let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
        assert_eq!(
            body,
            json!({
                "model":"model", "stream":true, "temperature":0.5,
                "stream_options":{"include_usage":true},
                "messages":[{"role":"system","content":"System prompt"},{"role":"user","content":[
                    {"type":"text","text":"Describe this"},
                    {"type":"image_url","image_url":{"url":"data:image/png;base64,AA=="}}
                ]}]
            })
        );
        respond(request, concat!(
            ": heartbeat\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"direct\",\"content\":\"<th\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"ink>hidden</thi\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"nk>Привет\"}}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":9}}\n\n",
            "data: [DONE]\n\n",
        ));
    });
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let runtime = ChatRuntime::default();
    let events = Mutex::new(Vec::new());
    let result = run_stream(
        &db,
        request(),
        endpoint(url, ProviderProtocol::Openai),
        runtime.start("test-stream", "main").unwrap(),
        |event| {
            events
                .lock()
                .unwrap()
                .push(serde_json::to_value(event).unwrap());
            true
        },
    )
    .await
    .unwrap();
    server.join().unwrap();
    let events = events.into_inner().unwrap();
    assert_eq!(
        events
            .iter()
            .map(|event| event["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["start", "reasoning", "reasoning", "delta", "usage", "done"]
    );
    assert_eq!(events[0]["conversationId"], result.conversation_id);
    assert_eq!(events[0]["assistantMessageId"], result.assistant_message_id);
    assert_eq!(
        events[4],
        json!({"type":"usage", "promptTokens":12, "completionTokens":9})
    );
    let detail = db.chat(&result.conversation_id).unwrap();
    assert_eq!(detail.summary.message_count, 2);
    let [user, assistant] = detail.messages.as_slice() else {
        panic!("expected both turns")
    };
    assert_eq!(user.attachments.len(), 1);
    assert_eq!(assistant.content, "Привет");
    assert_eq!(assistant.reasoning.as_deref(), Some("directhidden"));
    assert_eq!(assistant.completion_tokens, Some(9));
    assert_eq!(assistant.model_label.as_deref(), Some("Model"));
    assert_eq!(assistant.provider_id.as_deref(), Some("provider"));
    assert!(assistant.ttft_ms.is_some());
    assert!(assistant.tok_per_sec.unwrap() > 0.0);
    assert!(runtime.start("test-stream", "main").is_ok());
}

#[tokio::test]
async fn anthropic_stream_sends_native_vision_and_merges_usage() {
    let (url, server) = serve(|mut request| {
        assert_eq!(request.url(), "/v1/messages");
        assert_eq!(header(&request, "x-api-key"), Some("example-key"));
        assert_eq!(header(&request, "anthropic-version"), Some("2023-06-01"));
        assert_eq!(header(&request, "content-type"), Some("application/json"));
        assert_eq!(header(&request, "authorization"), None);
        let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
        assert_eq!(
            body,
            json!({
                "model":"model", "stream":true, "system":"System prompt", "max_tokens":4096, "temperature":0.5,
                "messages":[{"role":"user","content":[
                    {"type":"text","text":"Describe this"},
                    {"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}}
                ]}]
            })
        );
        respond(request, concat!(
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":4,\"output_tokens\":1}}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"reason\"}}\n\n",
            "event: ping\ndata: {\"type\":\"ping\"}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"reply\"}}\n\n",
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":8}}\n\n",
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        ));
    });
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let runtime = ChatRuntime::default();
    let events = Mutex::new(Vec::new());
    let result = run_stream(
        &db,
        request(),
        endpoint(url, ProviderProtocol::Anthropic),
        runtime.start("test-stream", "main").unwrap(),
        |event| {
            events
                .lock()
                .unwrap()
                .push(serde_json::to_value(event).unwrap());
            true
        },
    )
    .await
    .unwrap();
    server.join().unwrap();
    let events = events.into_inner().unwrap();
    assert_eq!(events[1], json!({"type":"reasoning","delta":"reason"}));
    assert_eq!(events[2], json!({"type":"delta","delta":"reply"}));
    assert_eq!(
        events[3],
        json!({"type":"usage","promptTokens":4,"completionTokens":8})
    );
    let detail = db.chat(&result.conversation_id).unwrap();
    assert_eq!(detail.messages[1].reasoning.as_deref(), Some("reason"));
    assert_eq!(detail.messages[1].content, "reply");
}

#[tokio::test]
async fn abort_and_disconnected_channel_stop_http_and_persist_partial() {
    for disconnect in [false, true] {
        let (stop, closed) = std::sync::mpsc::channel();
        let (url, server) = serve(move |request| {
            let mut socket = request.into_writer();
            let chunk =
                b"data: {\"choices\":[{\"delta\":{\"content\":\"partial<think>discarded\"}}]}\n\n";
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n", chunk.len()).unwrap();
            socket.write_all(chunk).unwrap();
            socket.write_all(b"\r\n").unwrap();
            socket.flush().unwrap();
            // Hold the response open. Completion before this signal proves the
            // client did not wait for EOF or [DONE].
            closed.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        let runtime = ChatRuntime::default();
        let job = runtime.start("test-stream", "main").unwrap();
        assert_eq!(
            runtime.start("test-stream", "main").err().unwrap().code,
            "chat_busy"
        );
        assert_eq!(
            runtime.start("other", "main").err().unwrap().code,
            "chat_busy"
        );
        let events = Mutex::new(Vec::new());
        let result = tokio::time::timeout(
            Duration::from_secs(4),
            run_stream(
                &db,
                request(),
                endpoint(url, ProviderProtocol::Openai),
                job,
                |event| {
                    let delta = matches!(event, ChatEvent::Delta { .. });
                    events
                        .lock()
                        .unwrap()
                        .push(serde_json::to_value(event).unwrap());
                    if delta && !disconnect {
                        runtime.abort("test-stream", "main");
                    }
                    !(delta && disconnect)
                },
            ),
        )
        .await
        .unwrap()
        .unwrap();
        stop.send(()).unwrap();
        server.join().unwrap();
        assert!(runtime.start("test-stream", "main").is_ok());
        let events = events.into_inner().unwrap();
        assert_eq!(events[2]["type"], "aborted");
        assert_eq!(events[2]["message"]["content"], "partial");
        assert_eq!(events[2]["conversation"]["messageCount"], 2);
        assert_eq!(
            db.chat(&result.conversation_id).unwrap().messages[1].content,
            "partial"
        );
    }
}

#[tokio::test]
async fn stream_error_keeps_partial_history_without_echoing_provider_body() {
    let (url, server) = serve(|request| {
        respond(
            request,
            concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
                "data: {\"error\":{\"message\":\"example-key\"}}\n\n",
            ),
        )
    });
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let runtime = ChatRuntime::default();
    let events = Mutex::new(Vec::new());
    let error = run_stream(
        &db,
        request(),
        endpoint(url, ProviderProtocol::Openai),
        runtime.start("test-stream", "main").unwrap(),
        |event| {
            events
                .lock()
                .unwrap()
                .push(serde_json::to_value(event).unwrap());
            true
        },
    )
    .await
    .err()
    .unwrap();
    server.join().unwrap();
    assert_eq!(error.code, "chat_response");
    assert!(!error.message.contains("example-key"));
    let events = events.into_inner().unwrap();
    assert_eq!(events[2]["type"], "error");
    assert!(!events[2].to_string().contains("example-key"));
    let id = events[0]["conversationId"].as_str().unwrap();
    assert_eq!(db.chat(id).unwrap().messages[1].content, "partial");
    assert!(runtime.start("test-stream", "main").is_ok());
}

#[test]
fn attachment_validation_limits_decoded_bytes() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    let target = endpoint(String::new(), ProviderProtocol::Openai);
    let mut req = request();
    for (mime, data, expected) in [
        ("image/gif", "AA==".into(), "attachment_invalid"),
        ("image/png", "bad%".into(), "attachment_invalid"),
        (
            "image/webp",
            STANDARD.encode(vec![0; 20 * 1024 * 1024 + 1]),
            "attachment_too_large",
        ),
    ] {
        req.messages[1].attachments = vec![ChatAttachment::Image {
            mime: mime.into(),
            data_base64: data,
            id: "image".into(),
            name: "test".into(),
        }];
        assert_eq!(target.payload(&req).unwrap_err().code, expected);
    }
}

#[test]
fn text_attachments_are_allowed_without_vision_and_inlined() {
    let target = endpoint(String::new(), ProviderProtocol::Openai);
    let mut req = request();
    req.messages[1].attachments = vec![ChatAttachment::Text {
        mime: "text/plain".into(),
        text: "inside notes".into(),
        id: "text".into(),
        name: "notes.txt".into(),
    }];
    let body = target.payload(&req).unwrap();
    let content = body["messages"][1]["content"].as_str().unwrap();
    assert!(content.contains("notes.txt"));
    assert!(content.contains("inside notes"));
}

#[tokio::test]
async fn both_provider_loops_send_native_results_and_persist_final_answer() {
    use crate::secrets::MemorySecrets;
    use crate::tools::ToolState;

    for protocol in [ProviderProtocol::Openai, ProviderProtocol::Anthropic] {
        let server = Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", server.server_addr());
        let thread = std::thread::spawn(move || {
            let mut first = server
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .unwrap();
            let body: Value = serde_json::from_reader(first.as_reader()).unwrap();
            let names = body["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| {
                    tool.get("name")
                        .unwrap_or(&tool["function"]["name"])
                        .as_str()
                        .unwrap()
                })
                .collect::<Vec<_>>();
            assert!(names.contains(&"fs_read"));
            assert!(!names.contains(&"terminal_run"));
            let anthropic = protocol == ProviderProtocol::Anthropic;
            if anthropic {
                respond(first, concat!(
                    "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"Checking the workspace. \"}}\n\n",
                    "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                    "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_mock\",\"name\":\"fs_read\",\"input\":{}}}\n\n",
                    "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\\\"sam\"}}\n\n",
                    "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"ple.txt\\\"}\"}}\n\n",
                    "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
                    "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"}}\n\n",
                    "data: {\"type\":\"message_stop\"}\n\n",
                ));
            } else {
                respond(first, concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"Checking the workspace. \"}}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_mock\",\"type\":\"function\",\"function\":{\"name\":\"fs_read\",\"arguments\":\"{\\\"path\\\":\\\"sam\"}}]}}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"ple.txt\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                    "data: [DONE]\n\n",
                ));
            }
            let mut second = server
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .unwrap();
            let body: Value = serde_json::from_reader(second.as_reader()).unwrap();
            let messages = body["messages"].as_array().unwrap();
            let result = messages.last().unwrap();
            if anthropic {
                assert_eq!(result["role"], "user");
                assert_eq!(result["content"][0]["type"], "tool_result");
                assert_eq!(result["content"][0]["tool_use_id"], "toolu_mock");
                assert!(result["content"][0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("local fixture"));
                respond(second, "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"final\"}}\n\ndata: {\"type\":\"message_stop\"}\n\n");
            } else {
                assert_eq!(result["role"], "tool");
                assert_eq!(result["tool_call_id"], "call_mock");
                assert!(result["content"]
                    .as_str()
                    .unwrap()
                    .contains("local fixture"));
                respond(
                    second,
                    "data: {\"choices\":[{\"delta\":{\"content\":\"final\"}}]}\n\ndata: [DONE]\n\n",
                );
            }
        });
        let base =
            std::fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        let dir = tempfile::Builder::new()
            .prefix("toku-test-")
            .tempdir_in(base)
            .unwrap();
        std::fs::write(dir.path().join("sample.txt"), "local fixture").unwrap();
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        db.set_tool_setting("workspace", dir.path().to_str())
            .unwrap();
        let runtime = ChatRuntime::default();
        let mut req = request();
        req.tools = Some(crate::tools::Toggles {
            files: true,
            ..Default::default()
        });
        let events = Mutex::new(Vec::new());
        let result = run_stream_with_tools(
            &db,
            req,
            endpoint(url, protocol),
            runtime.start("test-stream", "main").unwrap(),
            &ToolState::default(),
            &MemorySecrets::default(),
            |event| {
                events
                    .lock()
                    .unwrap()
                    .push(serde_json::to_value(event).unwrap());
                true
            },
        )
        .await
        .unwrap();
        thread.join().unwrap();
        assert!(events
            .into_inner()
            .unwrap()
            .iter()
            .any(|event| event["type"] == "toolResult" && event["status"] == "success"));
        assert_eq!(
            db.chat(&result.conversation_id).unwrap().messages[1].content,
            "final"
        );
    }
}

#[test]
fn output_loop_detector_requires_a_long_repeated_tail() {
    assert!(!has_output_loop(&"a".repeat(119)));
    assert!(has_output_loop(&"a".repeat(120)));
    assert!(has_output_loop(&format!("prefix {}", "1-1-1-".repeat(20))));
    assert!(has_output_loop(&"я".repeat(120)));
    assert!(has_output_loop(&"0123456789abcdef".repeat(8)));
    assert!(!has_output_loop(&"0123456789abcdefg".repeat(8)));
    let prose: String = (0..240)
        .map(|index| char::from(b'a' + (index % 26) as u8))
        .collect();
    assert!(!has_output_loop(&prose));
}

#[tokio::test]
async fn abort_drops_a_slow_stream_and_frees_the_runtime() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Instant;

    let writes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&writes);
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let (url, server) = serve(move |request| {
        let mut socket = request.into_writer();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n"
        )
        .unwrap();
        socket.flush().unwrap();
        let mut index = 0;
        loop {
            if stopped.try_recv().is_ok() {
                break;
            }
            let data =
                format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"t{index} \"}}}}]}}\n\n");
            let chunk = format!("{:x}\r\n{data}\r\n", data.len());
            if socket
                .write_all(chunk.as_bytes())
                .and_then(|()| socket.flush())
                .is_err()
            {
                break;
            }
            counted.fetch_add(1, Ordering::SeqCst);
            index += 1;
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let runtime = ChatRuntime::default();
    let events = Mutex::new(Vec::new());
    let abort_at = Mutex::new(None::<Instant>);
    let deltas = AtomicUsize::new(0);
    let result = run_stream(
        &db,
        request(),
        endpoint(url, ProviderProtocol::Openai),
        runtime.start("test-stream", "main").unwrap(),
        |event| {
            let delta = matches!(event, ChatEvent::Delta { .. });
            events
                .lock()
                .unwrap()
                .push(serde_json::to_value(event).unwrap());
            if delta && deltas.fetch_add(1, Ordering::SeqCst) == 2 {
                runtime.abort("test-stream", "main");
                *abort_at.lock().unwrap() = Some(Instant::now());
            }
            true
        },
    )
    .await
    .unwrap();
    let elapsed = abort_at.lock().unwrap().unwrap().elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "abort took {elapsed:?}"
    );
    assert!(runtime.start("next-stream", "main").is_ok());
    let events = events.into_inner().unwrap();
    assert_eq!(events.last().unwrap()["type"], "aborted");
    assert!(events.iter().any(|event| event["type"] == "delta"));
    let detail = db.chat(&result.conversation_id).unwrap();
    assert!(detail.messages[1].content.starts_with("t0 "));
    assert!(detail.messages[1].content.contains("t2 "));

    tokio::time::sleep(Duration::from_millis(50)).await;
    let before = writes.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(250)).await;
    let after = writes.load(Ordering::SeqCst);
    assert_eq!(before, after, "the client kept reading after abort");
    let _ = stop.send(());
    server.join().unwrap();
}

#[tokio::test]
async fn repetition_loop_stops_the_stream_and_keeps_the_prefix() {
    let (url, server) = serve(|request| {
        let body = format!(
            "data: {}\n\ndata: {}\n\n",
            json!({"choices":[{"delta":{"content":"prefix "}}]}),
            json!({"choices":[{"delta":{"content":"1-1-1-".repeat(30)}}]}),
        );
        respond(request, body);
    });
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let runtime = ChatRuntime::default();
    let events = Mutex::new(Vec::new());
    let error = run_stream(
        &db,
        request(),
        endpoint(url, ProviderProtocol::Openai),
        runtime.start("test-stream", "main").unwrap(),
        |event| {
            events
                .lock()
                .unwrap()
                .push(serde_json::to_value(event).unwrap());
            true
        },
    )
    .await
    .err()
    .unwrap();
    server.join().unwrap();
    assert_eq!(error.code, "output_loop");
    let events = events.into_inner().unwrap();
    assert_eq!(events[1]["type"], "delta");
    assert_eq!(events[2]["type"], "delta");
    assert!(events[2]["delta"].as_str().unwrap().starts_with("1-1-1-"));
    assert_eq!(events[3]["type"], "error");
    assert_eq!(events[3]["code"], "output_loop");
    let conversation = events[0]["conversationId"].as_str().unwrap();
    let content = &db.chat(conversation).unwrap().messages[1].content;
    assert!(content.starts_with("prefix "));
    assert!(content.contains(&"1-1-1-".repeat(20)));
    assert!(runtime.start("next-stream", "main").is_ok());
}

#[test]
fn cloud_pdf_guard_requires_the_exact_provider_even_in_prior_turns() {
    let mut req = request();
    req.messages[1].attachments = serde_json::from_value(json!([{
        "id": "pdf-test", "kind": "pdf", "name": "fixture.pdf",
        "text": "Private audio transcript", "pageCount": 2, "truncated": false
    }]))
    .unwrap();
    req.messages.push(ChatTurn {
        role: ChatRole::Assistant,
        content: "Earlier answer".into(),
        reasoning: None,
        attachments: Vec::new(),
    });
    req.messages.push(ChatTurn {
        role: ChatRole::User,
        content: "A follow-up question".into(),
        reasoning: None,
        attachments: Vec::new(),
    });
    let mut target = endpoint("http://127.0.0.1:1234/v1".into(), ProviderProtocol::Openai);
    assert_eq!(
        target.payload(&req).unwrap_err().code,
        "pdf_cloud_confirmation"
    );
    req.confirm_pdf_provider_id = Some("other-provider".into());
    assert_eq!(
        target.payload(&req).unwrap_err().code,
        "pdf_cloud_confirmation"
    );
    req.confirm_pdf_provider_id = Some("provider".into());
    let payload = target.payload(&req).unwrap();
    assert!(payload.to_string().contains("--- fixture.pdf ---"));
    assert!(payload.to_string().contains("Private audio transcript"));

    target.provider_id = None;
    target.local_context = Some(512);
    req.confirm_pdf_provider_id = None;
    assert!(target.payload(&req).is_ok());

    req.messages[3].content = "large".repeat(512);
    assert_eq!(target.payload(&req).unwrap_err().code, "pdf_context_limit");
}

#[tokio::test]
async fn rejected_cloud_pdf_does_not_save_history_or_connect() {
    let server = Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", server.server_addr());
    let mut req = request();
    req.messages[1].attachments = serde_json::from_value(json!([{
        "id": "privacy-fixture", "kind": "pdf", "name": "fixture.pdf",
        "text": "Private text", "pageCount": 1, "truncated": false
    }]))
    .unwrap();
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let runtime = ChatRuntime::default();
    let job = runtime.start(&req.stream_id, "window").unwrap();
    let result = run_stream(
        &db,
        req,
        endpoint(url, ProviderProtocol::Openai),
        job,
        |_| true,
    )
    .await;
    assert_eq!(result.err().unwrap().code, "pdf_cloud_confirmation");
    assert!(db.chats().unwrap().is_empty());
    assert!(server
        .recv_timeout(Duration::from_millis(100))
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn approved_pdf_stream_sends_extracted_text_and_persists_metadata() {
    let (url, server) = serve(|mut request| {
        let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
        assert_eq!(
            body["messages"][1]["content"],
            "Describe this\n\n--- fixture.pdf ---\nExtracted text"
        );
        assert!(body.get("confirmPdfProviderId").is_none());
        respond(
            request,
            "data: {\"choices\":[{\"delta\":{\"content\":\"Acknowledged\"}}]}\n\ndata: [DONE]\n\n",
        );
    });
    let attachment = json!({
        "id": "persistence-fixture", "kind": "pdf", "name": "fixture.pdf",
        "text": "Extracted text", "pageCount": 2, "truncated": true
    });
    let mut req = request();
    req.messages[1].attachments = serde_json::from_value(json!([attachment])).unwrap();
    req.confirm_pdf_provider_id = Some("provider".into());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chat.db");
    let db = Db::open(&path).unwrap();
    let runtime = ChatRuntime::default();
    let job = runtime.start(&req.stream_id, "window").unwrap();
    let result = run_stream(
        &db,
        req,
        endpoint(url, ProviderProtocol::Openai),
        job,
        |_| true,
    )
    .await
    .unwrap();
    server.join().unwrap();
    drop(db);
    let detail = Db::open(&path)
        .unwrap()
        .chat(&result.conversation_id)
        .unwrap();
    assert_eq!(
        serde_json::to_value(&detail.messages[0].attachments).unwrap(),
        json!([attachment])
    );
}

#[tokio::test]
async fn pdf_context_rejected_after_system_prompt_does_not_save_history() {
    let mut req = request();
    req.max_tokens = Some(128);
    req.tools = Some(crate::tools::Toggles {
        web: true,
        ..Default::default()
    });
    req.messages[1].attachments = serde_json::from_value(json!([{
        "id": "context-fixture", "kind": "pdf", "name": "fixture.pdf",
        "text": "x".repeat(1030), "pageCount": 1, "truncated": false,
    }]))
    .unwrap();
    let mut target = endpoint("http://127.0.0.1:1234/v1".into(), ProviderProtocol::Openai);
    target.provider_id = None;
    target.local_context = Some(512);
    assert!(target.payload(&req).is_ok());
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let runtime = ChatRuntime::default();
    let job = runtime.start(&req.stream_id, "window").unwrap();
    let result = run_stream(&db, req, target, job, |_| true).await;
    assert_eq!(result.err().unwrap().code, "pdf_context_limit");
    assert!(db.chats().unwrap().is_empty());
}
