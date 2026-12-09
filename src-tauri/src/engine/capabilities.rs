use std::path::Path;
use std::process::Output;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use super::{engine_error, process::engine_command, EngineCapabilities, EngineInstall};
use crate::error::{AppError, AppResult};

static CACHE_LOCK: Mutex<()> = Mutex::const_new(());
const CACHE_VERSION: u32 = 1;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CachedCapabilities {
    cache_version: u32,
    driver_version: Option<String>,
    capabilities: EngineCapabilities,
}

pub async fn probe_engine(
    install: &EngineInstall,
    driver: Option<&str>,
) -> AppResult<EngineCapabilities> {
    let _guard = CACHE_LOCK.lock().await;
    let directory = Path::new(&install.path);
    let cache_path = directory.join(".capabilities.json");
    if let Ok(bytes) = tokio::fs::read(&cache_path).await {
        if let Ok(cached) = serde_json::from_slice::<CachedCapabilities>(&bytes) {
            if cached.cache_version == CACHE_VERSION && cached.driver_version.as_deref() == driver {
                return Ok(cached.capabilities);
            }
        }
    }

    let version = run_probe(install, "--version", 5, true).await?;
    let version = parse_version(&output_text(&version))?;
    let help = run_probe(install, "--help", 10, false).await?;
    let mut capabilities = parse_help(&output_text(&help));
    capabilities.version = version;
    if capabilities.list_devices {
        let output = run_probe(install, "--list-devices", 15, false).await?;
        capabilities.devices = parse_devices(&output_text(&output));
    }

    let cached = CachedCapabilities {
        cache_version: CACHE_VERSION,
        driver_version: driver.map(str::to_owned),
        capabilities,
    };
    let file = tempfile::NamedTempFile::new_in(directory).map_err(probe_error)?;
    serde_json::to_writer(file.as_file(), &cached).map_err(probe_error)?;
    file.persist(cache_path).map_err(probe_error)?;
    Ok(cached.capabilities)
}

async fn run_probe(
    install: &EngineInstall,
    arg: &str,
    seconds: u64,
    allow_exit_one: bool,
) -> AppResult<Output> {
    let mut command = engine_command(install);
    let output = tokio::time::timeout(Duration::from_secs(seconds), command.arg(arg).output())
        .await
        .map_err(|_| probe_error(format!("{arg} timed out")))?
        .map_err(probe_error)?;
    if output.status.success() || (allow_exit_one && output.status.code() == Some(1)) {
        Ok(output)
    } else {
        Err(probe_error(format!("{arg} exited with {}", output.status)))
    }
}

fn output_text(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !text.is_empty() && !output.stderr.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text
}

fn parse_version(text: &str) -> AppResult<String> {
    text.lines()
        .filter_map(|line| line.trim_start().strip_prefix("version:"))
        .find_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .ok_or_else(|| probe_error("No version line in engine output"))
}

fn parse_help(text: &str) -> EngineCapabilities {
    let cache = text.contains("--cache-type-k");
    EngineCapabilities {
        version: String::new(),
        n_cpu_moe: text.contains("--n-cpu-moe"),
        flash_attn: text.contains("-fa,") || text.contains("--flash-attn"),
        kv_q8_0: cache && text.contains("q8_0"),
        kv_q4_0: cache && text.contains("q4_0"),
        fit: text.contains("-fit"),
        jinja: text.contains("--jinja"),
        reasoning_format: text
            .split_whitespace()
            .any(|arg| arg == "--reasoning-format"),
        list_devices: text.contains("--list-devices"),
        devices: Vec::new(),
        help_len: text.len(),
    }
}

fn parse_devices(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(64)
        .map(|line| line.chars().take(512).collect())
        .collect()
}

fn probe_error(error: impl ToString) -> AppError {
    engine_error("engine_probe", error, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_requires_a_version_line() {
        assert_eq!(
            parse_version("log\nversion: 1.1.1-dev (build 13077, commit abc)\n").unwrap(),
            "1.1.1-dev"
        );
        assert_eq!(
            parse_version("unrelated log").unwrap_err().code,
            "engine_probe"
        );
    }

    #[test]
    fn help_detects_optional_features() {
        let text =
            "--n-cpu-moe\n--jinja\n--reasoning-format FORMAT\n-fa,\n--cache-type-k: f16, q8_0, q4_0\n-fit\n--list-devices";
        let caps = parse_help(text);
        assert!(caps.n_cpu_moe && caps.jinja && caps.flash_attn && caps.fit && caps.list_devices);
        assert!(caps.kv_q8_0 && caps.kv_q4_0);
        assert!(caps.reasoning_format);
        assert!(!parse_help("--reasoning-format-other").reasoning_format);
        assert_eq!(caps.help_len, text.len());
        assert!(!parse_help("q8_0 q4_0").kv_q8_0);
    }

    #[test]
    fn devices_are_trimmed_and_bounded() {
        let text = format!("\n  GPU  \n{}\n{}", "é".repeat(600), "other\n".repeat(80));
        let devices = parse_devices(&text);
        assert_eq!(devices[0], "GPU");
        assert_eq!(devices[1].chars().count(), 512);
        assert_eq!(devices.len(), 64);
    }
}
