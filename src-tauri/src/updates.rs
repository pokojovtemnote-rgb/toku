use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::error::{AppError, AppResult};
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use tauri::State;

const KEY: &str = "update_cache";
const ENDPOINT: &str = "https://api.github.com/repos/pokojovtemnote-rgb/toku/releases/latest";

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateResult {
    pub checked_at: u64,
    pub version: String,
    pub available: bool,
    pub url: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    draft: bool,
    prerelease: bool,
}

fn version(tag: &str) -> AppResult<semver::Version> {
    semver::Version::parse(tag.strip_prefix('v').unwrap_or(tag))
        .map_err(|error| AppError::new("update_failed", error.to_string(), true))
}

async fn fetch(url: &str) -> AppResult<UpdateResult> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .user_agent(concat!("Toku/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| AppError::new("update_failed", e.to_string(), true))?;
    let release: Release = client
        .get(url)
        .send()
        .await
        .map_err(|e| AppError::new("update_failed", e.to_string(), true))?
        .error_for_status()
        .map_err(|e| AppError::new("update_failed", e.to_string(), true))?
        .json()
        .await
        .map_err(|e| AppError::new("update_failed", e.to_string(), true))?;
    let latest = version(&release.tag_name)?;
    if release.draft || release.prerelease || !latest.pre.is_empty() {
        return Err(AppError::new(
            "update_failed",
            "No stable release available",
            true,
        ));
    }
    let url = reqwest::Url::parse(&release.html_url)
        .map_err(|e| AppError::new("update_failed", e.to_string(), true))?;
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || !url
            .path()
            .starts_with("/pokojovtemnote-rgb/toku/releases/tag/")
    {
        return Err(AppError::new("update_failed", "Invalid release URL", false));
    }
    Ok(UpdateResult {
        checked_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        available: latest > version(env!("CARGO_PKG_VERSION"))?,
        version: release.tag_name,
        url: url.into(),
    })
}

fn fresh(cached: &UpdateResult, now: u64) -> bool {
    now >= cached.checked_at && now - cached.checked_at < 12 * 60 * 60
}
#[tauri::command]
pub fn cached_updates(state: State<'_, AppState>) -> AppResult<Option<UpdateResult>> {
    Ok(state
        .db
        .tool_setting(KEY)?
        .and_then(|raw| serde_json::from_str(&raw).ok()))
}
#[tauri::command]
pub async fn check_updates(force: bool, state: State<'_, AppState>) -> AppResult<UpdateResult> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if !force {
        if let Some(raw) = state.db.tool_setting(KEY)? {
            if let Ok(cached) = serde_json::from_str::<UpdateResult>(&raw) {
                if fresh(&cached, now) {
                    return Ok(cached);
                }
            }
        }
    }
    #[cfg(debug_assertions)]
    let endpoint = std::env::var("TOKU_DATA_DIR")
        .ok()
        .and_then(|_| std::env::var("TOKU_UPDATE_TEST_URL").ok())
        .unwrap_or_else(|| ENDPOINT.into());
    #[cfg(not(debug_assertions))]
    let endpoint = ENDPOINT.to_string();
    let result = fetch(&endpoint).await?;
    let raw = serde_json::to_string(&result).map_err(|e| AppError::internal(e.to_string()))?;
    state.db.set_tool_setting(KEY, Some(&raw))?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_result_expires_after_twelve_hours() {
        let cached = UpdateResult {
            checked_at: 100,
            version: "v1.0.0".into(),
            available: false,
            url: String::new(),
        };
        assert!(fresh(&cached, 100 + 12 * 60 * 60 - 1));
        assert!(!fresh(&cached, 100 + 12 * 60 * 60));
        assert!(!fresh(&cached, 99));
    }
    #[test]
    fn semver_compares_numbers_and_prereleases() {
        assert!(version("v0.10.0").unwrap() > version("0.3.0").unwrap());
        assert!(version("v0.3.0-rc.1").unwrap() < version("v0.3.0").unwrap());
        assert!(version("invalid").is_err());
    }

    #[tokio::test]
    async fn mock_server_returns_stable_new_release() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.server_addr());
        let worker = std::thread::spawn(move || {
            let request = server.recv().unwrap();
            let body = r#"{"tag_name":"v9.0.0","html_url":"https://github.com/pokojovtemnote-rgb/toku/releases/tag/v9.0.0","draft":false,"prerelease":false}"#;
            request
                .respond(tiny_http::Response::from_string(body))
                .unwrap();
        });
        let result = fetch(&url).await.unwrap();
        worker.join().unwrap();
        assert!(result.available);
        assert_eq!(result.version, "v9.0.0");
    }
    #[tokio::test]
    async fn slow_server_times_out() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.server_addr());
        let worker = std::thread::spawn(move || {
            let _request = server.recv().unwrap();
            std::thread::sleep(Duration::from_secs(6));
        });
        assert_eq!(fetch(&url).await.err().unwrap().code, "update_failed");
        worker.join().unwrap();
    }
    #[tokio::test]
    async fn network_failure_is_reported() {
        let error = fetch("http://127.0.0.1:1").await.err().unwrap();
        assert_eq!(error.code, "update_failed");
    }
}
