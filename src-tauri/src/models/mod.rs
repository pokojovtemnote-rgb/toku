mod import;
pub mod scan;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::gguf::GgufMetadata;

pub use import::import_paths;

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteReport {
    pub verified_deleted: bool,
    pub freed_bytes: u64,
    pub remaining_paths: Vec<String>,
    pub stopped_engine: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModel {
    pub id: String,
    pub name: String,
    pub architecture: String,
    pub quantization: Option<String>,
    pub size_bytes: u64,
    pub path: PathBuf,
    pub split_paths: Vec<PathBuf>,
    pub mmproj_path: Option<PathBuf>,
    pub source: String,
    pub source_repo: Option<String>,
    pub status: String,
    pub metadata: GgufMetadata,
    pub created_at_ms: u64,
}

pub(crate) fn is_gguf(name: &str) -> bool {
    name.get(name.len().saturating_sub(5)..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".gguf"))
}

pub(crate) fn is_mmproj(name: &str) -> bool {
    name.get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("mmproj"))
}

pub(crate) fn split_name(name: &str) -> Option<(&str, u32, u32)> {
    if !is_gguf(name) {
        return None;
    }
    let (left, count) = name[..name.len() - 5].rsplit_once("-of-")?;
    let (base, index) = left.rsplit_once('-')?;
    if index.len() != 5
        || count.len() != 5
        || !index
            .bytes()
            .chain(count.bytes())
            .all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let index = index.parse().ok()?;
    let count = count.parse().ok()?;
    Some((base, index, count))
}
