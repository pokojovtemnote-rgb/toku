use std::fs;
use std::time::Duration;

use tiny_http::{Header, Response, Server};
use tokio::sync::watch;

use crate::download::{
    interrupted,
    paths::{destination, relative_parts},
    transfer::{PartState, Transfer},
    Control, DownloadPhase, DownloadProgress, Downloads, Progress,
};
use crate::hf::HfClient;

const HASH: &str = "bef57ec7f53a6d40beb640a780a639c83bc29ac8a9816f1fc6c5c6dcd93c4721";

async fn run(
    seeded: bool,
    replies: Vec<(Option<&'static str>, u16, &'static str, &'static str)>,
    expected_hash: &str,
) -> Result<Vec<u8>, &'static str> {
    let server = Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/model.gguf", server.server_addr())
        .parse()
        .unwrap();
    let thread = std::thread::spawn(move || {
        for (range, code, etag, body) in replies {
            let request = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            let actual = request
                .headers()
                .iter()
                .find(|header| header.field.equiv("Range"))
                .map(|header| header.value.as_str());
            assert_eq!(actual, range);
            let mut response = Response::from_string(body)
                .with_status_code(code)
                .with_header(Header::from_bytes("ETag", etag).unwrap());
            if code == 206 {
                response = response
                    .with_header(Header::from_bytes("Content-Range", "bytes 3-5/6").unwrap());
            } else if code == 416 {
                response =
                    response.with_header(Header::from_bytes("Content-Range", "bytes */5").unwrap());
            }
            request.respond(response).unwrap();
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.gguf");
    let client = HfClient::new("").unwrap();
    let mut transfer = Transfer::new(&client, url, path.clone(), Some(6), Some(expected_hash));
    if seeded {
        fs::write(transfer.part(), b"abc").unwrap();
        fs::write(
            transfer.sidecar(),
            serde_json::to_vec(&PartState {
                etag: Some("\"old\"".into()),
                total: Some(6),
                url: transfer.url.to_string(),
            })
            .unwrap(),
        )
        .unwrap();
    }
    let (_tx, mut control) = watch::channel(Control::Run);
    let result = transfer.run(&mut control, |_, _, _, _| {}).await;
    thread.join().unwrap();
    match result {
        Ok(_) => {
            assert!(!transfer.part().exists());
            assert!(!transfer.sidecar().exists());
            Ok(fs::read(path).unwrap())
        }
        Err(error) => {
            assert!(!path.exists());
            Err(error.code)
        }
    }
}

#[tokio::test]
async fn full_download_publishes_verified_file() {
    assert_eq!(
        run(false, vec![(None, 200, "\"new\"", "abcdef")], HASH)
            .await
            .unwrap(),
        b"abcdef"
    );
}

#[tokio::test]
async fn resume_appends_only_matching_etag() {
    assert_eq!(
        run(true, vec![(Some("bytes=3-"), 206, "\"old\"", "def")], HASH)
            .await
            .unwrap(),
        b"abcdef"
    );
}

#[tokio::test]
async fn changed_etag_discards_partial_and_restarts() {
    let replies = vec![
        (Some("bytes=3-"), 206, "\"new\"", "xyz"),
        (None, 200, "\"new\"", "abcdef"),
    ];
    assert_eq!(run(true, replies, HASH).await.unwrap(), b"abcdef");
}

#[tokio::test]
async fn full_response_to_range_request_restarts_without_appending() {
    let replies = vec![
        (Some("bytes=3-"), 200, "\"old\"", "abcdef"),
        (None, 200, "\"old\"", "abcdef"),
    ];
    assert_eq!(run(true, replies, HASH).await.unwrap(), b"abcdef");
}

#[tokio::test]
async fn unsatisfiable_range_with_wrong_length_restarts() {
    let replies = vec![
        (Some("bytes=3-"), 416, "\"old\"", ""),
        (None, 200, "\"old\"", "abcdef"),
    ];
    assert_eq!(run(true, replies, HASH).await.unwrap(), b"abcdef");
}

#[tokio::test]
async fn unauthorized_requires_hf_token() {
    assert_eq!(
        run(false, vec![(None, 401, "\"new\"", "")], HASH).await,
        Err("hf_auth_required")
    );
}

#[tokio::test]
async fn wrong_sha256_is_never_published() {
    assert_eq!(
        run(false, vec![(None, 200, "\"new\"", "abcxyz")], HASH).await,
        Err("download_failed")
    );
}

#[test]
fn rejects_traversal_and_windows_path_aliases() {
    for path in [
        "../model.gguf",
        "sub/../model.gguf",
        "/abs.gguf",
        "C:/file.gguf",
        "sub\\file.gguf",
        "sub//file.gguf",
        "NUL.gguf",
        "abc./file.gguf",
        "x:y.gguf",
    ] {
        assert_eq!(
            relative_parts(path).unwrap_err().code,
            "download_failed",
            "{path}"
        );
    }
    assert_eq!(
        relative_parts("shards/model.gguf").unwrap(),
        ["shards", "model.gguf"]
    );
}

#[test]
fn progress_uses_zero_based_file_index() {
    let events = std::sync::Mutex::new(Vec::<DownloadProgress>::new());
    let event = |progress| events.lock().unwrap().push(progress);
    let progress = Progress {
        id: "test",
        repo: "owner/repo",
        filename: "model.gguf",
        index: 0,
        count: 2,
        event: &event,
        received: 0,
        total: Some(12),
        file_received: 3,
        file_total: Some(6),
    };
    progress.emit(DownloadPhase::Downloading, 0, None);
    let events = events.lock().unwrap();
    assert_eq!(events[0].file_index, 0);
    assert_eq!(events[0].percent, 25.0);
}

#[test]
fn duplicate_download_id_cannot_replace_running_job() {
    let downloads = Downloads::default();
    let files = vec!["model.gguf".into()];
    let first = downloads.start("same", "owner/first", &files).unwrap();
    assert!(downloads.start("same", "owner/second", &files).is_err());
    assert!(downloads.pause("same").unwrap());
    assert_eq!(*first.receiver.borrow(), Control::Pause);
}

#[test]
fn cancelling_paused_job_only_removes_partial_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("models");
    let downloads = Downloads::default();
    let files = vec!["model.gguf".into()];
    let job = downloads.start("id", "owner/repo", &files).unwrap();
    let path = destination(&root, "owner/repo", &files[0], true).unwrap();
    fs::write(&path, b"verified").unwrap();
    let part = path.with_extension("gguf.part");
    let sidecar = path.with_extension("gguf.part.json");
    fs::write(&part, b"partial").unwrap();
    fs::write(&sidecar, b"{}").unwrap();
    assert!(downloads.pause("id").unwrap());
    assert_eq!(*job.receiver.borrow(), Control::Pause);
    drop(job);
    assert!(downloads.cancel("id", &root).unwrap());
    assert!(path.exists());
    assert!(!part.exists() && !sidecar.exists());
}

#[test]
fn pause_reports_paused_error() {
    let paused = interrupted(Control::Pause);
    assert_eq!(paused.code, "download_paused");
    assert!(paused.retryable);

    let cancelled = interrupted(Control::Cancel);
    assert_eq!(cancelled.code, "download_cancelled");
    assert!(!cancelled.retryable);
}
