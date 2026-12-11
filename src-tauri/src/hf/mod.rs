use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::time::Duration;

use futures_util::future::join_all;
use reqwest::{header, Client, Response, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::db::Settings;
use crate::download::{failed, paths::relative_parts};
use crate::error::{AppError, AppResult};
use crate::gguf::quantization_from_name;
use crate::hardware::{select_gpu, HardwareReport, MemoryKind};
use crate::models::{is_gguf, split_name};
use crate::tuner::memory::gpu_budget;

const TIMEOUT: Duration = Duration::from_secs(20);

/// KV cache allowance for the catalog estimate. The catalog has no GGUF
/// metadata yet, so a small fixed share is budgeted here; the tuner computes
/// the exact cache once the model is downloaded.
const KV_CACHE_ALLOWANCE: u64 = 512 << 20;
/// llama.cpp runtime/workspace buffers on top of the weights. The catalog only
/// knows the file size; the tuner refines this once the GGUF metadata is
/// available.
const RUNTIME_OVERHEAD: u64 = 512 << 20;
/// Memory kept for the OS, the compositor and the app itself.
const OS_RAM_RESERVE: u64 = 4 * crate::tuner::memory::GIB;
/// Quantizations at or above this rank are acceptable defaults.
const QUALITY_FLOOR: u8 = 45;
/// Lower bound of the Q4 family; anything below it is a degraded fallback.
const QUALITY_MIN: u8 = 40;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HfSearchResult {
    pub id: String,
    pub author: String,
    pub downloads: u64,
    pub likes: u64,
    pub gated: bool,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelFile {
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
    pub quantization: Option<String>,
    pub split_index: Option<u32>,
    pub split_count: Option<u32>,
    pub kind: &'static str,
}

#[derive(Debug)]
pub struct QuantGroup {
    pub key: String,
    pub label: String,
    pub files: Vec<ModelFile>,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FitStatus {
    FitsVram,
    MoeOffload,
    PartialRam,
    TooLarge,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuantEstimate {
    pub quant_id: String,
    pub label: String,
    pub size_bytes: u64,
    pub required_vram_bytes: u64,
    pub required_ram_bytes: u64,
    pub status: FitStatus,
    pub recommended: bool,
    /// True when the pick had to fall back to a sub-Q4 quantization because
    /// nothing better fits the machine.
    pub quality_reduced: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MmprojEstimate {
    pub id: String,
    pub label: String,
    pub size_bytes: u64,
    pub recommended: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoAssessment {
    pub repo: String,
    pub recommended_quant_id: Option<String>,
    pub quants: Vec<QuantEstimate>,
    pub recommended_mmproj_id: Option<String>,
    pub mmprojs: Vec<MmprojEstimate>,
    pub note: Option<String>,
    /// RAM that was free on the machine when the assessment was made.
    pub ram_available_bytes: u64,
    /// True when the recommended quant fits the hardware, but the RAM that is
    /// free right now is below what launching it will touch. The verdict stays
    /// green/amber; the UI shows a compact “close other apps” hint.
    pub ram_free_short: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendedModel {
    pub repo: String,
    pub name: String,
    pub reason: String,
    pub quant_id: Option<String>,
    pub mmproj_id: Option<String>,
    pub size_bytes: u64,
    pub status: FitStatus,
}

/// A curated, known-good GGUF repository for local inference. The reasons are
/// deliberately language-neutral fallbacks: the UI localizes each repo by id,
/// while the backend keeps working for clients that do not have a dictionary.
struct RecommendedEntry {
    repo: &'static str,
    name: &'static str,
    reason: &'static str,
    /// Minimum total RAM for offering the repo. Everything else is safe on a
    /// 16 GiB machine; the heavy MoE is only offered with real headroom.
    min_ram_gib: u64,
}

/// Primary -> compact -> vision -> code -> heavy. Every repo was verified to
/// publish a complete Q4_K_M (or better) GGUF on Hugging Face; the assessment
/// below still re-checks the live file list before offering a download.
static RECOMMENDED_REPOS: [RecommendedEntry; 5] = [
    RecommendedEntry {
        repo: "Qwen/Qwen3-8B-GGUF",
        name: "Qwen3 8B",
        reason: "Q4_K_M · ~5 GB · primary for 8 GB VRAM",
        min_ram_gib: 0,
    },
    RecommendedEntry {
        repo: "Qwen/Qwen3-4B-GGUF",
        name: "Qwen3 4B",
        reason: "Q4_K_M · ~2.5 GB · compact and fast",
        min_ram_gib: 0,
    },
    RecommendedEntry {
        repo: "unsloth/Qwen3-VL-4B-Instruct-GGUF",
        name: "Qwen3-VL 4B",
        reason: "Q4_K_M · ~2.5 GB · vision via mmproj",
        min_ram_gib: 0,
    },
    RecommendedEntry {
        repo: "Qwen/Qwen2.5-Coder-7B-Instruct-GGUF",
        name: "Qwen2.5-Coder 7B",
        reason: "Q4_K_M · ~4.7 GB · code generation",
        min_ram_gib: 0,
    },
    RecommendedEntry {
        repo: "unsloth/Qwen3-30B-A3B-GGUF",
        name: "Qwen3 30B-A3B",
        reason: "Q4_K_M · ~18.6 GB · MoE for 24 GB RAM+",
        min_ram_gib: 24,
    },
];

/// Curated entries that fit the machine's RAM. The heavy MoE stays hidden on
/// 16 GiB systems even though it could technically be memory-mapped.
fn catalog_for(hardware: &HardwareReport) -> Vec<&'static RecommendedEntry> {
    let gib = crate::tuner::memory::GIB;
    RECOMMENDED_REPOS
        .iter()
        .filter(|entry| hardware.ram_total_bytes >= entry.min_ram_gib.saturating_mul(gib))
        .collect()
}

#[derive(Deserialize)]
struct Repo {
    id: String,
    author: Option<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    likes: u64,
    gated: Option<Gated>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    siblings: Vec<Sibling>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Gated {
    Flag(bool),
    Mode(String),
}

#[derive(Deserialize)]
struct Sibling {
    rfilename: String,
    size: Option<u64>,
    lfs: Option<Lfs>,
}

#[derive(Deserialize)]
struct Lfs {
    size: Option<u64>,
    oid: Option<String>,
    sha256: Option<String>,
}

impl Sibling {
    fn model_file(self) -> Option<ModelFile> {
        let kind = file_kind(&self.rfilename)?;
        let basename = basename(&self.rfilename);
        let split = split_name(basename);
        Some(ModelFile {
            size_bytes: self.size.or_else(|| self.lfs.as_ref()?.size).unwrap_or(0),
            sha256: self.lfs.and_then(|lfs| lfs.oid.or(lfs.sha256)),
            quantization: quant_label(basename),
            split_index: split.map(|(_, index, _)| index),
            split_count: split.map(|(_, _, count)| count),
            kind,
            filename: self.rfilename,
        })
    }
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn file_kind(path: &str) -> Option<&'static str> {
    if !is_gguf(path) {
        return None;
    }
    let path = path.to_ascii_lowercase();
    if [
        "mtp",
        "draft",
        "imatrix",
        "lora",
        "embedding",
        "text-encoder",
        "vision-encoder",
    ]
    .iter()
    .any(|marker| path.contains(marker))
    {
        return None;
    }
    Some(if path.contains("mmproj") {
        "mmproj"
    } else {
        "model"
    })
}

fn quant_label(filename: &str) -> Option<String> {
    let filename = basename(filename);
    if !is_gguf(filename) {
        return None;
    }
    let stem = split_name(filename)
        .map_or_else(|| &filename[..filename.len() - 5], |(base, _, _)| base)
        .to_ascii_uppercase();
    let mut parts = stem.rsplit(['-', '.', ' ']).peekable();
    while let Some(part) = parts.next() {
        if parts.peek() == Some(&"UD")
            && !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Some(format!("UD-{part}"));
        }
        if let Some(quant) = quantization_from_name(part) {
            return Some(quant);
        }
    }
    None
}

#[cfg(test)]
#[test]
fn quant_label_strips_huihui_repo_prefix_and_suffixes() {
    for (suffix, label) in [
        ("Q4_K_M.gguf", "Q4_K_M"),
        ("IQ4_XS-00001-of-00002.gguf", "IQ4_XS"),
        ("IQ3_S.gguf", "IQ3_S"),
        ("UD-Q4_K_XL.gguf", "UD-Q4_K_XL"),
        ("Q4_K-reference-IQ3_S-imatrix.gguf", "IQ3_S"),
        ("UD-Q4_K_XL-imatrix.gguf", "UD-Q4_K_XL"),
    ] {
        let filename = format!("huihui-ai/Huihui-Qwen3-1-27B-abliterated-{suffix}");
        assert_eq!(quant_label(&filename).as_deref(), Some(label));
    }
}

pub fn main_quant_groups(files: &[ModelFile]) -> Vec<QuantGroup> {
    let mut groups = BTreeMap::<(&str, Option<u32>), BTreeMap<u32, &ModelFile>>::new();
    for file in files
        .iter()
        .filter(|file| file.kind == "model" && file_kind(&file.filename) == Some("model"))
    {
        let filename = file.filename.as_str();
        let (base, count, index) = match split_name(filename) {
            Some((base, index, count)) if (1..=count).contains(&index) => {
                (base, Some(count), index)
            }
            Some(_) => continue,
            None => (&filename[..filename.len() - 5], None, 1),
        };
        groups.entry((base, count)).or_default().insert(index, file);
    }
    let mut result = Vec::new();
    for ((base, count), files) in groups {
        if files.len() != count.unwrap_or(1) as usize {
            continue;
        }
        let files = files.into_values().cloned().collect::<Vec<_>>();
        let label = quant_label(basename(&files[0].filename))
            .or_else(|| files[0].quantization.clone())
            .unwrap_or_else(|| basename(base).to_owned());
        let key = if let Some(count) = count {
            format!("{base}-of-{count:05}")
        } else {
            base.to_owned()
        };
        let size_bytes = files
            .iter()
            .fold(0u64, |sum, file| sum.saturating_add(file.size_bytes));
        result.push(QuantGroup {
            key,
            label,
            files,
            size_bytes,
        });
    }
    if let Some(max) = result.iter().map(|group| group.size_bytes).max() {
        result.retain(|group| u128::from(group.size_bytes) * 10 >= u128::from(max));
    }
    result
}

fn percent(bytes: u64, percent: u64) -> u64 {
    (u128::from(bytes) * u128::from(percent) / 100).min(u128::from(u64::MAX)) as u64
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RepoConfig {
    #[serde(default)]
    num_experts: Option<u32>,
    #[serde(default)]
    num_local_experts: Option<u32>,
    #[serde(default)]
    n_routed_experts: Option<u32>,
    #[serde(default)]
    num_experts_per_tok: Option<u32>,
    #[serde(default)]
    model_type: Option<String>,
    #[serde(default)]
    architectures: Option<Vec<String>>,
    #[serde(default)]
    text_config: Option<Box<RepoConfig>>,
}

impl RepoConfig {
    fn is_moe(&self) -> bool {
        let routed = [
            self.num_experts,
            self.num_local_experts,
            self.n_routed_experts,
        ]
        .into_iter()
        .flatten()
        .any(|count| count > 1);
        let per_token = self.num_experts_per_tok.is_some_and(|count| count > 1);
        let architecture = self
            .model_type
            .as_deref()
            .into_iter()
            .chain(self.architectures.iter().flatten().map(String::as_str))
            .any(|value| {
                let value = value.to_ascii_lowercase();
                value.contains("moe") || value.contains("mixtral") || value.contains("deepseekv")
            });
        routed
            || per_token
            || architecture
            || self.text_config.as_deref().is_some_and(RepoConfig::is_moe)
    }
}

/// MoE detection from the repository name and tags, used before `config.json`
/// is available (or when the repository has none).
pub(crate) fn looks_like_moe(repo: &str, tags: &[String]) -> bool {
    let values = std::iter::once(repo)
        .chain(tags.iter().map(String::as_str))
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();
    values.iter().any(|value| {
        if value.contains("distill") {
            return false;
        }
        if ["moe", "mixtral", "expert"]
            .iter()
            .any(|marker| value.contains(marker))
        {
            return true;
        }
        if value.contains("deepseek")
            && ["-v2", "-v3", "-r1", "v2", "v3"]
                .iter()
                .any(|marker| value.contains(marker))
        {
            return true;
        }
        value
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|token| {
                let expert_token = token
                    .strip_prefix('a')
                    .and_then(|rest| rest.strip_suffix('b'))
                    .is_some_and(|digits| {
                        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                    });
                let grouped = token.split_once('x').is_some_and(|(left, right)| {
                    let experts = right.strip_suffix('b');
                    !left.is_empty()
                        && left.bytes().all(|byte| byte.is_ascii_digit())
                        && experts.is_some_and(|digits| {
                            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                        })
                });
                expert_token || grouped
            })
    })
}

/// Rough quality tier of a quantization label. Used only to keep the catalog
/// from offering broken IQ1/IQ2 files when a Q4 fits.
fn quant_quality(label: &str) -> u8 {
    let label = label.to_ascii_uppercase();
    let label = label.strip_prefix("UD-").unwrap_or(&label);
    if label.starts_with("BF16") || label.starts_with("F16") {
        80
    } else if label.starts_with("Q8") {
        70
    } else if label.starts_with("Q6") {
        60
    } else if label.starts_with("Q5") {
        50
    } else if label.starts_with("Q4_K_XL") {
        47
    } else if label.starts_with("Q4_K_M") {
        46
    } else if label.starts_with("Q4_K_S") {
        44
    } else if label.starts_with("Q4_K") {
        45
    } else if label.starts_with("Q4") {
        44
    } else if label.starts_with("IQ4") {
        43
    } else if label.starts_with("Q3") {
        35
    } else if label.starts_with("IQ3") {
        30
    } else if label.starts_with("Q2") {
        25
    } else if label.starts_with("IQ2") {
        20
    } else if label.starts_with("IQ1") {
        10
    } else {
        0
    }
}

/// True for quantizations that are known to degrade noticeably: IQ1/IQ2,
/// plain Q2 and the whole Q3 family (including IQ3). Q4 and above are fine.
/// Accepts a bare quant label, a filename or a full model path.
pub(crate) fn is_low_quant(value: &str) -> bool {
    value
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_ascii_uppercase)
        .any(|token| {
            token == "Q2"
                || token == "Q3"
                || token.starts_with("IQ1")
                || token.starts_with("IQ2")
                || token.starts_with("IQ3")
        })
}

/// A recommendation is only usable when the picked quant is Q4_K_M or better.
/// This is the final guard that keeps IQ1/IQ2/Q2/Q3 (and weaker Q4 variants)
/// out of the curated catalog even if a repository changes its file list.
fn recommendation_is_usable(assessment: &RepoAssessment) -> bool {
    assessment
        .quants
        .iter()
        .find(|quant| quant.recommended)
        .is_some_and(|quant| !is_low_quant(&quant.label) && quant_quality(&quant.label) >= 46)
}

pub(crate) fn assess_repo(
    repo: &str,
    tags: &[String],
    files: &[ModelFile],
    hardware: &HardwareReport,
    settings: &Settings,
    config: Option<&RepoConfig>,
) -> RepoAssessment {
    let backend = settings
        .preferred_backend
        .as_deref()
        .map(str::to_ascii_lowercase);
    let gpu = select_gpu(hardware, backend.as_deref());
    let vram = gpu.map_or(0, |gpu| percent(gpu_budget(hardware, gpu), 90));
    let unified =
        gpu.is_some_and(|gpu| matches!(gpu.memory_kind, MemoryKind::Unified | MemoryKind::Shared));
    // RAM the catalog may promise: total memory minus the OS/desktop reserve.
    // The live tuner re-plans against the actually available memory once the
    // GGUF metadata is known, so this estimate stays stable while the user is
    // still browsing.
    let pool = hardware.ram_total_bytes.saturating_sub(OS_RAM_RESERVE);
    let (vram, ram) = if unified {
        let vram = vram.min(pool);
        (vram, pool.saturating_sub(vram))
    } else {
        (vram, pool)
    };
    let moe = looks_like_moe(repo, tags) || config.is_some_and(RepoConfig::is_moe);

    let mut mmprojs = files
        .iter()
        .filter(|file| file.kind == "mmproj")
        .map(|file| MmprojEstimate {
            id: file.filename.clone(),
            label: file
                .quantization
                .clone()
                .unwrap_or_else(|| basename(&file.filename).to_owned()),
            size_bytes: file.size_bytes,
            recommended: false,
        })
        .collect::<Vec<_>>();
    mmprojs.sort_by(|a, b| a.id.cmp(&b.id));
    let recommended_mmproj_id = mmprojs
        .iter_mut()
        .min_by_key(|projector| {
            let name = basename(&projector.id).to_ascii_lowercase();
            let is_f16 = name
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .any(|part| part == "f16");
            (!is_f16, projector.size_bytes == 0, projector.size_bytes)
        })
        .map(|projector| {
            projector.recommended = true;
            projector.id.clone()
        });
    let projector_bytes = mmprojs
        .iter()
        .find(|projector| projector.recommended)
        .map_or(0, |projector| projector.size_bytes);

    let total = vram.saturating_add(ram);
    let mut quants = main_quant_groups(files)
        .into_iter()
        .map(|group| {
            let size = group.size_bytes;
            // The catalog cannot see GGUF metadata yet, so the honest estimate
            // is the weight file, the optional projector, a small KV cache
            // allowance and llama.cpp's runtime buffers. Count each component
            // exactly once: VRAM + RAM must add up to `needed`, not double the
            // weights, the KV cache or the context.
            let needed = size
                .saturating_add(projector_bytes)
                .saturating_add(KV_CACHE_ALLOWANCE)
                .saturating_add(RUNTIME_OVERHEAD);
            let (status, required_vram_bytes, required_ram_bytes) = if size == 0 {
                (FitStatus::TooLarge, 0, 0)
            } else if needed <= vram {
                // The whole footprint fits on the GPU; keep the runtime buffers
                // in the RAM side of the estimate instead of adding them twice.
                (
                    FitStatus::FitsVram,
                    needed.saturating_sub(RUNTIME_OVERHEAD),
                    RUNTIME_OVERHEAD,
                )
            } else if needed <= total {
                // The file is memory-mapped: the share that does not fit in
                // VRAM is read from RAM, and the runtime buffers stay in RAM.
                let vram_part = vram.min(needed.saturating_sub(RUNTIME_OVERHEAD));
                let status = if moe && vram > 0 {
                    FitStatus::MoeOffload
                } else {
                    FitStatus::PartialRam
                };
                (status, vram_part, needed.saturating_sub(vram_part))
            } else {
                let vram_part = vram.min(needed);
                (
                    FitStatus::TooLarge,
                    vram_part,
                    needed.saturating_sub(vram_part),
                )
            };
            QuantEstimate {
                quant_id: group.key,
                label: group.label,
                size_bytes: size,
                required_vram_bytes,
                required_ram_bytes,
                status,
                recommended: false,
                quality_reduced: false,
            }
        })
        .collect::<Vec<_>>();
    quants.sort_by_key(|quant| quant.size_bytes);
    let pick = |floor: u8| {
        quants
            .iter()
            .enumerate()
            .filter(|(_, quant)| quant.status != FitStatus::TooLarge)
            .filter(|(_, quant)| quant_quality(&quant.label) >= floor)
            .min_by_key(|(_, quant)| quant.size_bytes)
            .map(|(index, _)| index)
    };
    let chosen = pick(QUALITY_FLOOR)
        .or_else(|| pick(QUALITY_MIN))
        .or_else(|| {
            // Nothing in the Q4 range fits: fall back to the best compact quant and
            // flag it so the UI can warn about the quality drop.
            quants
                .iter()
                .enumerate()
                .filter(|(_, quant)| quant.status != FitStatus::TooLarge)
                .max_by_key(|(_, quant)| (quant_quality(&quant.label), Reverse(quant.size_bytes)))
                .map(|(index, _)| index)
        });
    let recommended_quant_id = chosen.map(|index| {
        let quant = &mut quants[index];
        quant.recommended = true;
        quant.quality_reduced = quant_quality(&quant.label) < QUALITY_MIN;
        quant.quant_id.clone()
    });

    let ram_available_bytes = hardware.ram_available_bytes;
    // A quant that fits the hardware can still be awkward to launch while other
    // apps hold most of the RAM. Keep the verdict green/amber (never TooLarge
    // just because memory is busy right now) and expose a compact warning so
    // the UI can ask the user to close something first.
    let ram_free_short = ram_available_bytes > 0
        && chosen.is_some_and(|index| {
            let quant = &quants[index];
            if quant.status == FitStatus::TooLarge {
                return false;
            }
            let required = if quant.status == FitStatus::FitsVram {
                quant.required_ram_bytes
            } else {
                // A hybrid load memory-maps the whole GGUF; the offloaded share
                // and the KV cache live in RAM, so use the file footprint as the
                // honest ask instead of only the non-VRAM slice.
                quant.size_bytes.max(quant.required_ram_bytes)
            };
            required > ram_available_bytes
        });

    RepoAssessment {
        repo: repo.into(),
        recommended_quant_id,
        quants,
        recommended_mmproj_id,
        mmprojs,
        note: Some("Оценка по размеру файла, точный план — после скачивания.".into()),
        ram_available_bytes,
        ram_free_short,
    }
}

pub(crate) struct HfClient {
    client: Client,
    token: String,
}

impl HfClient {
    pub async fn from_secrets(
        secrets: &std::sync::Arc<dyn crate::secrets::SecretStore>,
    ) -> AppResult<Self> {
        let secrets = secrets.clone();
        let token = tokio::task::spawn_blocking(move || secrets.hf_token())
            .await
            .map_err(|_| AppError::internal("Could not read the Hugging Face credential"))??;
        Self::new(token.as_deref().unwrap_or_default())
    }

    pub fn new(token: &str) -> AppResult<Self> {
        let client = Client::builder()
            .no_proxy()
            .connect_timeout(TIMEOUT)
            .read_timeout(TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("Toku/0.4")
            .build()
            .map_err(http_error)?;
        Ok(Self {
            client,
            token: token.trim().to_owned(),
        })
    }

    pub async fn search(&self, query: &str, limit: u32) -> AppResult<Vec<HfSearchResult>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let repos = self.json(search_url(query, limit)?).await?;
        Ok(search_results(repos))
    }

    pub async fn repo_files(&self, repo: &str) -> AppResult<Vec<ModelFile>> {
        let repo = self.repo(repo).await?;
        let files = repo
            .siblings
            .into_iter()
            .filter_map(Sibling::model_file)
            .collect::<Vec<_>>();
        Ok(main_quant_groups(&files)
            .into_iter()
            .flat_map(|group| group.files)
            .chain(files.into_iter().filter(|file| file.kind == "mmproj"))
            .collect())
    }

    pub async fn assess(
        &self,
        repo: &str,
        hardware: &HardwareReport,
        settings: &Settings,
    ) -> AppResult<RepoAssessment> {
        let data = self.repo(repo).await?;
        let has_config = data
            .siblings
            .iter()
            .any(|sibling| sibling.rfilename == "config.json");
        let config = if has_config {
            self.repo_config(&data.id).await.ok()
        } else {
            None
        };
        let files = data
            .siblings
            .into_iter()
            .filter_map(Sibling::model_file)
            .collect::<Vec<_>>();
        Ok(assess_repo(
            &data.id,
            &data.tags,
            &files,
            hardware,
            settings,
            config.as_ref(),
        ))
    }

    pub async fn recommended(
        &self,
        hardware: &HardwareReport,
        settings: &Settings,
    ) -> AppResult<Vec<RecommendedModel>> {
        let entries = catalog_for(hardware);
        let assessed = join_all(entries.into_iter().map(|entry| async move {
            self.assess(entry.repo, hardware, settings)
                .await
                .map(|assessment| (entry, assessment))
        }))
        .await;
        let mut models = Vec::with_capacity(assessed.len());
        for result in assessed {
            let (entry, assessment) = result?;
            if !recommendation_is_usable(&assessment) {
                continue;
            }
            let quant = assessment.quants.iter().find(|quant| quant.recommended);
            models.push(RecommendedModel {
                repo: assessment.repo,
                name: entry.name.into(),
                reason: entry.reason.into(),
                quant_id: assessment.recommended_quant_id,
                mmproj_id: assessment.recommended_mmproj_id,
                size_bytes: quant.map_or(0, |quant| quant.size_bytes),
                status: quant.map_or(FitStatus::TooLarge, |quant| quant.status),
            });
        }
        Ok(models)
    }

    async fn repo(&self, repo: &str) -> AppResult<Repo> {
        let mut url = hf_url(["api", "models"].into_iter().chain(repo_parts(repo)?))?;
        url.query_pairs_mut().append_pair("blobs", "true");
        self.json(url).await
    }

    async fn repo_config(&self, repo: &str) -> AppResult<RepoConfig> {
        let url = hf_url(
            repo_parts(repo)?
                .into_iter()
                .chain(["raw", "main", "config.json"]),
        )?;
        self.json(url).await
    }

    async fn json<T: DeserializeOwned>(&self, url: Url) -> AppResult<T> {
        tokio::time::timeout(TIMEOUT, async {
            self.get(url, None)
                .await?
                .error_for_status()
                .map_err(http_error)?
                .json()
                .await
                .map_err(http_error)
        })
        .await
        .map_err(|_| failed("Hugging Face did not respond within 20 seconds"))?
    }

    pub async fn get(&self, mut url: Url, range: Option<(u64, &str)>) -> AppResult<Response> {
        for _ in 0..=10 {
            let mut request = self
                .client
                .get(url.clone())
                .header(header::ACCEPT_ENCODING, "identity");
            if url.scheme() == "https"
                && url.host_str() == Some("huggingface.co")
                && url.port_or_known_default() == Some(443)
                && !self.token.is_empty()
            {
                request = request.bearer_auth(&self.token);
            }
            if let Some((start, etag)) = range {
                request = request
                    .header(header::RANGE, format!("bytes={start}-"))
                    .header(header::IF_RANGE, etag);
            }
            let response = request.send().await.map_err(http_error)?;
            match response.status() {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                    return Err(AppError {
                        code: "hf_auth_required",
                        message:
                            "This Hugging Face repository may require access and a valid token."
                                .into(),
                        retryable: false,
                    })
                }
                StatusCode::MOVED_PERMANENTLY
                | StatusCode::FOUND
                | StatusCode::SEE_OTHER
                | StatusCode::TEMPORARY_REDIRECT
                | StatusCode::PERMANENT_REDIRECT => {
                    let location = response
                        .headers()
                        .get(header::LOCATION)
                        .and_then(|value| value.to_str().ok())
                        .ok_or_else(|| {
                            failed("Hugging Face returned a redirect without Location")
                        })?;
                    let next = url.join(location).map_err(failed)?;
                    if next.scheme() != "https"
                        || !next.username().is_empty()
                        || next.password().is_some()
                    {
                        return Err(failed("Invalid Hugging Face redirect URL"));
                    }
                    url = next;
                }
                _ => return Ok(response),
            }
        }
        Err(failed("Too many Hugging Face redirects"))
    }
}

fn search_url(query: &str, limit: u32) -> AppResult<Url> {
    let mut url = hf_url(["api", "models"])?;
    url.query_pairs_mut()
        .append_pair("search", query)
        .append_pair("limit", &limit.to_string())
        .append_pair("full", "true")
        .append_pair("filter", "gguf");
    Ok(url)
}

fn search_results(repos: Vec<Repo>) -> Vec<HfSearchResult> {
    let mut results: Vec<_> = repos
        .into_iter()
        .filter(|repo| {
            let excluded = std::iter::once(repo.id.as_str())
                .chain(repo.author.as_deref())
                .any(|name| {
                    let name = name.to_ascii_lowercase();
                    ["lora", "adapter", "embedding", "reranker"]
                        .iter()
                        .any(|marker| name.contains(marker))
                });
            !excluded
                && repo
                    .siblings
                    .iter()
                    .any(|file| file_kind(&file.rfilename) == Some("model"))
        })
        .map(|repo| HfSearchResult {
            author: repo.author.unwrap_or_else(|| {
                repo.id
                    .split_once('/')
                    .map_or("", |(owner, _)| owner)
                    .to_owned()
            }),
            id: repo.id,
            downloads: repo.downloads,
            likes: repo.likes,
            gated: match repo.gated {
                Some(Gated::Flag(flag)) => flag,
                Some(Gated::Mode(mode)) => matches!(mode.as_str(), "auto" | "manual"),
                None => false,
            },
            tags: repo.tags,
        })
        .collect();
    results.sort_by_key(|repo| Reverse(repo.downloads));
    results
}

pub(crate) fn repo_parts(repo: &str) -> AppResult<Vec<&str>> {
    let parts = relative_parts(repo)?;
    if parts.len() > 2
        || parts.iter().any(|part| {
            !part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        })
    {
        return Err(failed("Invalid Hugging Face repository name"));
    }
    Ok(parts)
}

pub(crate) fn resolve_url(repo: &str, name: &str) -> AppResult<Url> {
    hf_url(
        repo_parts(repo)?
            .into_iter()
            .chain(["resolve", "main"])
            .chain(relative_parts(name)?),
    )
}

fn hf_url<'a>(parts: impl IntoIterator<Item = &'a str>) -> AppResult<Url> {
    let mut url = Url::parse("https://huggingface.co").map_err(failed)?;
    url.path_segments_mut()
        .map_err(|_| failed("Invalid Hugging Face base URL"))?
        .extend(parts);
    Ok(url)
}

pub(crate) fn http_error(error: reqwest::Error) -> AppError {
    // Signed CDN URLs contain credentials in their query parameters.
    failed(error.without_url())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tuner::memory::GIB;

    #[test]
    fn search_url_requests_only_gguf_and_preserves_search_options() {
        let url = search_url("Qwen & GGUF", 30).unwrap();
        assert_eq!(url.host_str(), Some("huggingface.co"));
        assert_eq!(url.path(), "/api/models");
        let params: BTreeMap<_, _> = url.query_pairs().collect();
        for (key, value) in [
            ("search", "Qwen & GGUF"),
            ("limit", "30"),
            ("full", "true"),
            ("filter", "gguf"),
        ] {
            assert_eq!(params.get(key).map(|param| param.as_ref()), Some(value));
        }
    }

    #[test]
    fn search_keeps_only_repos_with_main_gguf_weights_and_no_excluded_markers() {
        let repos =
            serde_json::from_str(include_str!("../../tests/fixtures/hf-search.json")).unwrap();
        let results = search_results(repos);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "publisher/Model-GGUF");
        assert_eq!(results[0].author, "publisher");
    }

    #[test]
    fn search_ranks_matches_by_descending_downloads() {
        let repos = serde_json::from_str(
            r#"[
                {"id":"publisher/less", "downloads":1, "siblings":[{"rfilename":"less.gguf"}]},
                {"id":"publisher/more", "downloads":5, "siblings":[{"rfilename":"more.gguf"}]}
            ]"#,
        )
        .unwrap();
        let results = search_results(repos);
        let ids: Vec<_> = results.iter().map(|repo| repo.id.as_str()).collect();
        assert_eq!(ids, ["publisher/more", "publisher/less"]);
    }

    fn qwen_files() -> Vec<ModelFile> {
        let siblings: Vec<Sibling> = serde_json::from_str(include_str!(
            "../../tests/fixtures/qwen4-35b-a3b-siblings.json"
        ))
        .unwrap();
        siblings
            .into_iter()
            .filter_map(Sibling::model_file)
            .collect()
    }

    #[test]
    fn qwen_snapshot_excludes_mtp_and_retains_complete_weight_groups() {
        let groups = main_quant_groups(&qwen_files());
        assert!(groups.iter().all(|group| {
            !matches!(group.label.as_str(), "Q4_K" | "Q5_K" | "BF16")
                || group.size_bytes >= 4_000_000_000
        }));
        assert!(groups.iter().all(|group| group.files.iter().all(|file| {
            !file.filename.starts_with("MTP/")
                && file
                    .split_count
                    .is_none_or(|count| count as usize == group.files.len())
        })));
        let xl = groups
            .iter()
            .find(|group| group.label == "UD-Q4_K_XL")
            .unwrap();
        assert_eq!(xl.size_bytes, 36_239_364_384);
    }

    #[test]
    fn grouping_rejects_small_and_incomplete_groups_independently_of_names() {
        let raw = r#"[
            {"rfilename":"main-Q4_K-00002-of-00002.gguf","size":600},
            {"rfilename":"main-Q4_K-00001-of-00002.gguf","size":400},
            {"rfilename":"sub/incomplete-Q5_K-00001-of-00002.gguf","size":50000},
            {"rfilename":"extra-Q4_0.gguf","size":99},
            {"rfilename":"other-Q4_1.gguf","size":100},
            {"rfilename":"sub/vision-encoder-F16.gguf","size":2000}
        ]"#;
        let siblings: Vec<Sibling> = serde_json::from_str(raw).unwrap();
        let files = siblings
            .into_iter()
            .filter_map(Sibling::model_file)
            .collect::<Vec<_>>();
        let groups = main_quant_groups(&files);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].files[0].split_index, Some(1));
        assert_eq!(groups[0].size_bytes, 1000);
        assert_eq!(groups[1].size_bytes, 100);
    }

    fn test_hardware(vram: u64, ram: u64, unified: bool) -> HardwareReport {
        use crate::hardware::{Confidence, GpuReport, MemoryKind};

        let mut hw = HardwareReport {
            os: if unified { "macos" } else { "windows" }.into(),
            arch: if unified { "aarch64" } else { "x86_64" }.into(),
            cpu_name: "test".into(),
            cpu_flags: Default::default(),
            cpu_logical_cores: 8,
            cpu_physical_cores: Default::default(),
            probed_at_ms: 0,
            confidence: Confidence::High,
            ram_total_bytes: ram * GIB,
            ram_available_bytes: ram * GIB,
            gpus: Vec::new(),
        };
        if vram > 0 {
            hw.gpus.push(GpuReport {
                id: "test".into(),
                name: "test".into(),
                driver_version: None,
                backends: vec![if unified { "metal" } else { "vulkan" }.into()],
                total_bytes: Some(vram * GIB),
                free_bytes: Some(vram * GIB),
                memory_kind: if unified {
                    MemoryKind::Unified
                } else {
                    MemoryKind::Dedicated
                },
                discrete: !unified,
                hardware_id: None,
                probe_state: crate::hardware::ProbeState::Verified,
            });
        }
        hw
    }

    #[test]
    fn assessment_does_not_recommend_an_oversized_quant() {
        let quant = Sibling {
            rfilename: "DeepSeek-Q4_K.gguf".into(),
            size: Some(221_000_000_000),
            lfs: None,
        }
        .model_file()
        .unwrap();
        let report = assess_repo(
            "test/DeepSeek",
            &["moe".into()],
            &[quant],
            &test_hardware(8, 32, false),
            &Settings::default(),
            None,
        );

        assert_eq!(report.quants.len(), 1);
        assert_eq!(report.quants[0].status, FitStatus::TooLarge);
        assert!(!report.quants[0].recommended);
        assert_eq!(report.recommended_quant_id, None);
    }

    #[test]
    fn assessment_recommends_a_fitting_quant_over_a_zero_size_entry() {
        let raw = r#"[
            {"rfilename":"Tiny-Q2_K.gguf","size":0},
            {"rfilename":"Tiny-Q4_K.gguf","size":3221225472}
        ]"#;
        let siblings: Vec<Sibling> = serde_json::from_str(raw).unwrap();
        let files = siblings
            .into_iter()
            .filter_map(Sibling::model_file)
            .collect::<Vec<_>>();
        let report = assess_repo(
            "test/tiny",
            &[],
            &files,
            &test_hardware(8, 32, false),
            &Settings::default(),
            None,
        );

        let mut recommended = report.quants.iter().filter(|quant| quant.recommended);
        let quant = recommended.next().unwrap();
        assert!(recommended.next().is_none());
        assert_eq!(quant.status, FitStatus::FitsVram);
        assert_eq!(quant.quant_id, "Tiny-Q4_K");
        assert_eq!(report.recommended_quant_id.as_deref(), Some("Tiny-Q4_K"));
    }

    #[test]
    fn catalog_contains_the_five_curated_repos_and_not_gemma() {
        let repos = RECOMMENDED_REPOS
            .iter()
            .map(|entry| entry.repo)
            .collect::<Vec<_>>();
        assert_eq!(
            repos,
            vec![
                "Qwen/Qwen3-8B-GGUF",
                "Qwen/Qwen3-4B-GGUF",
                "unsloth/Qwen3-VL-4B-Instruct-GGUF",
                "Qwen/Qwen2.5-Coder-7B-Instruct-GGUF",
                "unsloth/Qwen3-30B-A3B-GGUF",
            ]
        );
        assert!(
            !repos
                .iter()
                .any(|repo| repo.to_ascii_lowercase().contains("gemma")),
            "Gemma must stay out of the curated catalog"
        );
    }

    #[test]
    fn heavy_moe_is_only_offered_on_24_gib_or_more() {
        let heavy = "unsloth/Qwen3-30B-A3B-GGUF";
        let offered = |ram: u64| {
            catalog_for(&test_hardware(8, ram, false))
                .iter()
                .any(|entry| entry.repo == heavy)
        };
        assert!(!offered(16));
        assert!(!offered(23));
        assert!(offered(24));
        assert!(offered(32));
    }

    #[test]
    fn catalog_order_is_primary_compact_vision_code_heavy() {
        let repos = RECOMMENDED_REPOS
            .iter()
            .map(|entry| entry.repo)
            .collect::<Vec<_>>();
        assert_eq!(repos[0], "Qwen/Qwen3-8B-GGUF");
        assert_eq!(repos[1], "Qwen/Qwen3-4B-GGUF");
        assert_eq!(repos[2], "unsloth/Qwen3-VL-4B-Instruct-GGUF");
        assert_eq!(repos[3], "Qwen/Qwen2.5-Coder-7B-Instruct-GGUF");
        assert_eq!(repos[4], "unsloth/Qwen3-30B-A3B-GGUF");
    }

    #[test]
    fn low_quant_detection_flags_iq1_iq2_q2_and_q3() {
        for low in [
            "Qwen3-8B-IQ1_S.gguf",
            "Qwen3-8B-UD-IQ2_XXS.gguf",
            "Qwen3-4B-Q2_K.gguf",
            "Qwen3-4B-Q3_K_M.gguf",
            "Qwen3-4B-IQ3_XS.gguf",
            "IQ2_XS",
        ] {
            assert!(is_low_quant(low), "{low} must be low");
        }
        for ok in [
            "Qwen3-8B-Q4_K_M.gguf",
            "Qwen3-8B-UD-Q4_K_XL.gguf",
            "Qwen3-4B-Q4_K_S.gguf",
            "Qwen3-4B-IQ4_XS.gguf",
            "Qwen3-4B-Q5_K_M.gguf",
            "Qwen3-4B-Q8_0.gguf",
            "Qwen3-4B-BF16.gguf",
            "Qwen/Qwen3-4B-GGUF",
            "Qwen2.5-Coder-7B-Instruct",
        ] {
            assert!(!is_low_quant(ok), "{ok} must not be low");
        }
    }

    #[test]
    fn recommendations_skip_repos_without_a_q4_k_m_or_better_pick() {
        let degraded = files_from_raw(
            r#"[
                {"rfilename":"tiny-IQ2_XS.gguf","size":1500000000},
                {"rfilename":"tiny-Q3_K_M.gguf","size":2000000000}
            ]"#,
        );
        let report = assess_repo(
            "acme/tiny",
            &[],
            &degraded,
            &test_hardware(8, 32, false),
            &Settings::default(),
            None,
        );
        assert!(!recommendation_is_usable(&report));

        let q4 = files_from_raw(
            r#"[
                {"rfilename":"tiny-Q3_K_M.gguf","size":2000000000},
                {"rfilename":"tiny-Q4_K_M.gguf","size":2800000000}
            ]"#,
        );
        let report = assess_repo(
            "acme/tiny",
            &[],
            &q4,
            &test_hardware(8, 32, false),
            &Settings::default(),
            None,
        );
        assert_eq!(report.recommended_quant_id.as_deref(), Some("tiny-Q4_K_M"));
        assert!(recommendation_is_usable(&report));

        let q4_s = files_from_raw(
            r#"[
                {"rfilename":"tiny-Q4_K_S.gguf","size":2600000000}
            ]"#,
        );
        let report = assess_repo(
            "acme/tiny",
            &[],
            &q4_s,
            &test_hardware(8, 32, false),
            &Settings::default(),
            None,
        );
        assert_eq!(report.recommended_quant_id.as_deref(), Some("tiny-Q4_K_S"));
        assert!(
            !recommendation_is_usable(&report),
            "Q4_K_S is below the Q4_K_M+ catalog floor"
        );
    }

    fn files_from_raw(raw: &str) -> Vec<ModelFile> {
        let siblings: Vec<Sibling> = serde_json::from_str(raw).unwrap();
        siblings
            .into_iter()
            .filter_map(Sibling::model_file)
            .collect::<Vec<_>>()
    }

    #[test]
    fn moe_quants_plan_a_hybrid_offload_on_eight_gigabytes_of_vram() {
        let files = files_from_raw(
            r#"[
                {"rfilename":"Qwen4-35B-A3B-UD-IQ2_XXS.gguf","size":18038862643},
                {"rfilename":"Qwen4-35B-A3B-UD-Q4_K_M.gguf","size":24373941002},
                {"rfilename":"Qwen4-35B-A3B-Q8_0.gguf","size":40802189312},
                {"rfilename":"Qwen4-35B-A3B-BF16.gguf","size":75161927680}
            ]"#,
        );
        let report = assess_repo(
            "unsloth/Qwen4-35B-A3B-GGUF",
            &[],
            &files,
            &test_hardware(8, 32, false),
            &Settings::default(),
            None,
        );
        let by_label = |label: &str| {
            report
                .quants
                .iter()
                .find(|quant| quant.label == label)
                .unwrap()
        };
        for small in ["UD-IQ2_XXS", "UD-Q4_K_M"] {
            let quant = by_label(small);
            assert_eq!(quant.status, FitStatus::MoeOffload, "{small}");
            assert!(quant.required_vram_bytes <= 7 * GIB, "{small}");
            assert!(
                quant.required_ram_bytes > quant.required_vram_bytes,
                "{small} must offload more than it keeps on the GPU"
            );
            assert!(
                quant.required_vram_bytes + quant.required_ram_bytes >= quant.size_bytes,
                "{small} must budget the whole file"
            );
        }
        assert_eq!(by_label("Q8_0").status, FitStatus::TooLarge);
        assert_eq!(by_label("BF16").status, FitStatus::TooLarge);
        assert_eq!(
            report.recommended_quant_id.as_deref(),
            Some("Qwen4-35B-A3B-UD-Q4_K_M")
        );
    }

    #[test]
    fn moe_estimates_stay_close_to_the_weight_size_on_eight_gigabytes() {
        // Both quants fit an 8 GiB GPU + 32 GiB RAM machine through MoE
        // offload. The old 6% multiplier plus the separately reported VRAM
        // share made the estimate look several gigabytes larger than the file.
        let files = files_from_raw(
            r#"[
                {"rfilename":"Qwen4-35B-A3B-IQ4_XS.gguf","size":21500000000},
                {"rfilename":"Qwen4-35B-A3B-Q4_K_M.gguf","size":24500000000}
            ]"#,
        );
        let report = assess_repo(
            "AtomicChat/Qwen4-35B-A3B-GGUF",
            &[],
            &files,
            &test_hardware(8, 32, false),
            &Settings::default(),
            None,
        );
        let overhead = KV_CACHE_ALLOWANCE + RUNTIME_OVERHEAD;
        for (label, size) in [("IQ4_XS", 21_500_000_000u64), ("Q4_K_M", 24_500_000_000u64)] {
            let quant = report
                .quants
                .iter()
                .find(|quant| quant.label == label)
                .unwrap();
            assert_eq!(quant.status, FitStatus::MoeOffload, "{label}");
            assert_eq!(quant.size_bytes, size, "{label}");
            let estimated = quant.required_vram_bytes + quant.required_ram_bytes;
            assert_eq!(
                estimated,
                size + overhead,
                "{label}: VRAM + RAM must be the weight plus one small overhead"
            );
            assert!(
                estimated - size <= 2 * GIB,
                "{label}: {} bytes of phantom overhead",
                estimated - size
            );
        }
        assert_eq!(
            report.recommended_quant_id.as_deref(),
            Some("Qwen4-35B-A3B-Q4_K_M")
        );
    }

    #[test]
    fn moe_detection_uses_config_and_name_patterns() {
        let files = files_from_raw(
            r#"[
                {"rfilename":"model-Q4_K_M.gguf","size":21474836480}
            ]"#,
        );
        let config = RepoConfig {
            num_experts: Some(64),
            ..RepoConfig::default()
        };
        let with_config = assess_repo(
            "acme/unknown-arch",
            &[],
            &files,
            &test_hardware(8, 32, false),
            &Settings::default(),
            Some(&config),
        );
        assert_eq!(with_config.quants[0].status, FitStatus::MoeOffload);

        let dense = assess_repo(
            "acme/unknown-arch",
            &[],
            &files,
            &test_hardware(8, 32, false),
            &Settings::default(),
            None,
        );
        assert_eq!(dense.quants[0].status, FitStatus::PartialRam);

        for (name, expected) in [
            ("unsloth/Qwen4-35B-A3B-GGUF", true),
            ("mistralai/Mixtral-8x7B-Instruct-v0.1", true),
            ("deepseek-ai/DeepSeek-V3", true),
            ("acme/MoE-7B", true),
            ("Qwen/Qwen3-4B-GGUF", false),
            ("unsloth/gemma-3-4b-it-GGUF", false),
            ("bartowski/DeepSeek-Coder-V2-Lite-Instruct-GGUF", true),
        ] {
            assert_eq!(looks_like_moe(name, &[]), expected, "{name}");
        }
    }

    #[test]
    fn recommendation_skips_degraded_quants_when_q4_fits() {
        let files = files_from_raw(
            r#"[
                {"rfilename":"tiny-UD-IQ1_S.gguf","size":1181116006},
                {"rfilename":"tiny-UD-IQ2_S.gguf","size":1288490189},
                {"rfilename":"tiny-Q4_K_M.gguf","size":2791728743},
                {"rfilename":"tiny-Q5_K_M.gguf","size":3435973837}
            ]"#,
        );
        let report = assess_repo(
            "acme/tiny",
            &[],
            &files,
            &test_hardware(8, 32, false),
            &Settings::default(),
            None,
        );
        assert_eq!(report.recommended_quant_id.as_deref(), Some("tiny-Q4_K_M"));
        let recommended = report
            .quants
            .iter()
            .find(|quant| quant.recommended)
            .unwrap();
        assert!(!recommended.quality_reduced);
    }

    #[test]
    fn recommendation_prefers_q4_k_m_over_q4_k_s() {
        let files = files_from_raw(
            r#"[
                {"rfilename":"tiny-Q4_K_S.gguf","size":2362232012},
                {"rfilename":"tiny-Q4_K_M.gguf","size":2500000000}
            ]"#,
        );
        let report = assess_repo(
            "acme/tiny",
            &[],
            &files,
            &test_hardware(8, 32, false),
            &Settings::default(),
            None,
        );
        assert_eq!(report.recommended_quant_id.as_deref(), Some("tiny-Q4_K_M"));
    }

    #[test]
    fn recommendation_marks_reduced_quality_when_nothing_above_iq3_fits() {
        let files = files_from_raw(
            r#"[
                {"rfilename":"big-UD-IQ2_XXS.gguf","size":26628797235},
                {"rfilename":"big-UD-IQ3_S.gguf","size":30000000000}
            ]"#,
        );
        let report = assess_repo(
            "acme/big",
            &["moe".into()],
            &files,
            &test_hardware(8, 32, false),
            &Settings::default(),
            None,
        );
        assert_eq!(report.recommended_quant_id.as_deref(), Some("big-UD-IQ3_S"));
        let recommended = report
            .quants
            .iter()
            .find(|quant| quant.recommended)
            .unwrap();
        assert!(recommended.quality_reduced);
    }

    #[test]
    fn full_vram_fit_keeps_a_small_ram_allowance() {
        let files = files_from_raw(
            r#"[
                {"rfilename":"tiny-Q4_K_M.gguf","size":2791728743}
            ]"#,
        );
        let report = assess_repo(
            "acme/tiny",
            &[],
            &files,
            &test_hardware(16, 32, false),
            &Settings::default(),
            None,
        );
        let quant = &report.quants[0];
        assert_eq!(quant.status, FitStatus::FitsVram);
        assert_eq!(quant.required_ram_bytes, RUNTIME_OVERHEAD);
        assert_eq!(
            quant.required_vram_bytes + quant.required_ram_bytes,
            quant.size_bytes + KV_CACHE_ALLOWANCE + RUNTIME_OVERHEAD,
            "runtime buffers must be budgeted exactly once"
        );
    }

    #[test]
    fn assessment_prefers_a_usable_quant_across_memory_profiles() {
        let raw = r#"[
            {"rfilename":"Tiny-Q4_K.gguf","size":3000000000},
            {"rfilename":"Tiny-Q5_K.gguf","size":7516192768},
            {"rfilename":"Tiny-BF16.gguf","size":21474836480},
            {"rfilename":"mmproj-BF16.gguf","size":10},
            {"rfilename":"nested/tiny-mmproj-F16.gguf","size":20},
            {"rfilename":"mmproj-F32.gguf","size":30}
        ]"#;
        let siblings: Vec<Sibling> = serde_json::from_str(raw).unwrap();
        let files = siblings
            .into_iter()
            .filter_map(Sibling::model_file)
            .collect::<Vec<_>>();
        use FitStatus::*;
        for (vram, ram, unified, expected) in [
            (0, 8, false, [PartialRam, TooLarge, TooLarge]),
            (6, 16, false, [FitsVram, MoeOffload, TooLarge]),
            (8, 32, false, [FitsVram, MoeOffload, MoeOffload]),
            (16, 64, false, [FitsVram, FitsVram, MoeOffload]),
            (24, 64, false, [FitsVram, FitsVram, MoeOffload]),
            (24, 24, true, [FitsVram, FitsVram, TooLarge]),
        ] {
            let hw = test_hardware(vram, ram, unified);
            let report = assess_repo(
                "test/tiny",
                &["family_moe".into()],
                &files,
                &hw,
                &Settings::default(),
                None,
            );
            assert_eq!(
                report.quants.iter().map(|q| q.status).collect::<Vec<_>>(),
                expected
            );
            assert_eq!(report.quants.iter().filter(|q| q.recommended).count(), 1);
            assert_eq!(report.recommended_quant_id.as_deref(), Some("Tiny-Q4_K"));
            assert_eq!(
                report.recommended_mmproj_id.as_deref(),
                Some("nested/tiny-mmproj-F16.gguf")
            );
        }
    }

    #[test]
    fn busy_ram_warns_without_flagging_a_hardware_fitting_quant() {
        // 8 GiB VRAM / 32 GiB total RAM / only 5 GiB free right now.
        let mut hardware = test_hardware(8, 32, false);
        hardware.ram_available_bytes = 5 * GIB;

        let fitting = files_from_raw(
            r#"[
                {"rfilename":"Huihui-Qwen4-27B-abliterated-UD-Q4_K_M.gguf","size":10000000000}
            ]"#,
        );
        let report = assess_repo(
            "huihui-ai/Huihui-Qwen4-27B-abliterated-GGUF",
            &[],
            &fitting,
            &hardware,
            &Settings::default(),
            None,
        );
        let quant = &report.quants[0];
        assert_ne!(quant.status, FitStatus::TooLarge);
        assert!(
            matches!(quant.status, FitStatus::MoeOffload | FitStatus::PartialRam),
            "{:?}",
            quant.status
        );
        assert_eq!(report.ram_available_bytes, 5 * GIB);
        assert!(report.ram_free_short);

        let oversized = files_from_raw(
            r#"[
                {"rfilename":"Huihui-Qwen4-27B-BF16.gguf","size":40000000000}
            ]"#,
        );
        let report = assess_repo(
            "huihui-ai/Huihui-Qwen4-27B-abliterated-GGUF",
            &[],
            &oversized,
            &hardware,
            &Settings::default(),
            None,
        );
        assert_eq!(report.quants[0].status, FitStatus::TooLarge);
        assert!(!report.ram_free_short);
    }
}
