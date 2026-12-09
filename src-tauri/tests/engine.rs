use std::net::TcpListener;
use std::time::Duration;

use toku_lib::engine::process::pick_free_port;
use toku_lib::engine::{Backend, EngineInstall, EngineLaunchReq, EngineRuntime, EngineState};

fn fixture(model_path: String) -> (EngineInstall, EngineLaunchReq) {
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_fake_llama_server"));
    (
        EngineInstall {
            spec_id: "fake".into(),
            backend: Backend::Cpu,
            path: exe.parent().unwrap().display().to_string(),
            executable: exe.display().to_string(),
            version: "fake".into(),
            installed_at_ms: 0,
            size_bytes: 0,
        },
        EngineLaunchReq {
            model_path,
            ctx: None,
            n_gpu_layers: None,
        },
    )
}

#[test]
fn busy_port_is_skipped() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    assert_ne!(
        pick_free_port().unwrap(),
        listener.local_addr().unwrap().port()
    );
}

#[tokio::test]
async fn process_crash_reports_failed_and_frees_port() {
    tokio::time::timeout(Duration::from_secs(15), async {
        // Scope FAKE_CRASH to an isolated test process rather than mutating
        // the environment read by the other tests and their children.
        if std::env::var_os("TOKU_CRASH_TEST_CHILD").is_none() {
            let output = tokio::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "process_crash_reports_failed_and_frees_port"])
                .env("TOKU_CRASH_TEST_CHILD", "1")
                .env("FAKE_CRASH", "1")
                .kill_on_drop(true)
                .output()
                .await
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
            return;
        }
        let runtime = EngineRuntime::default();
        let directory = tempfile::tempdir().unwrap();
        let port_file = directory.path().join("crash-port");
        let (install, req) = fixture(port_file.display().to_string());
        let status = runtime.launch(&install, &req).await.unwrap();
        assert_eq!(status.state, EngineState::Failed);
        assert!(status.error.unwrap().contains("fake crash"));
        assert_eq!(status.port, None);
        let port = std::fs::read_to_string(port_file)
            .unwrap()
            .parse::<u16>()
            .unwrap();
        assert!(TcpListener::bind(("127.0.0.1", port)).is_ok());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn launch_health_ready_and_stop_frees_port() {
    tokio::time::timeout(Duration::from_secs(15), async {
        let runtime = EngineRuntime::default();
        let (install, req) = fixture("model.gguf".into());
        let status = runtime.launch(&install, &req).await.unwrap();
        assert_eq!(status.state, EngineState::Ready);
        let port = status.port.unwrap();
        assert!(TcpListener::bind(("127.0.0.1", port)).is_err());
        assert_eq!(
            runtime.stop("other-run").await.unwrap_err().code,
            "engine_stop"
        );
        let stopped = runtime
            .stop(status.run_id.as_deref().unwrap())
            .await
            .unwrap();
        assert_eq!(stopped.state, EngineState::Installed);
        assert_eq!(stopped.run_id, None);
        assert!(TcpListener::bind(("127.0.0.1", port)).is_ok());
    })
    .await
    .unwrap();
}
