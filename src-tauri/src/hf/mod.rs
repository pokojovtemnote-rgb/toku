use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::{header, Client, Response, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::db::Settings;
use crate::download::{failed, paths::relative_parts};
use crate::error::{AppError, AppResult};
use crate::gguf::quantization_from_name;
use crate::hardware::{select_gpu, HardwareReport};
use crate::models::{is_gguf, split_name};
use crate::tuner::memory::{gpu_budget, ram_budget, GIB};

const TIMEOUT: Duration = Duration::from_secs(20);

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

const RECOMMENDED_REPOS: [(&str, &str, &str); 4] = [
    (
        "Qwen/Qwen3-4B-GGUF",
        "Qwen3 4B",
        "Компактная Dense-модель для быстрых ответов.",
    ),
    (
        "unsloth/gemma-3-4b-it-GGUF",
        "Gemma 3 4B IT",
        "Компактная модель Google для диалога и работы с текстом.",
    ),
    (
        "bartowski/DeepSeek-Coder-V2-Lite-Instruct-GGUF",
        "DeepSeek Coder V2 Lite Instruct",
        "Генерация, разбор и исправление кода.",
    ),
    (
        "unsloth/Qwen3-VL-4B-Instruct-GGUF",
        "Qwen3-VL 4B",
        "Работа с изображениями через отдельный проектор.",
    ),
];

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
    gguf: Option<RepoGguf>,
}

#[derive(Deserialize)]
struct RepoGguf {
    context_length: Option<u32>,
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

pub(crate) fn assess_repo(
    repo: &str,
    tags: &[String],
    files: &[ModelFile],
    hardware: &HardwareReport,
    settings: &Settings,
    context_length: Option<u32>,
) -> RepoAssessment {
    let backend = settings
        .preferred_backend
        .as_deref()
        .map(str::to_ascii_lowercase);
    let gpu = select_gpu(hardware, backend.as_deref());
    let vram = gpu.map_or(0, |gpu| percent(gpu_budget(hardware, gpu), 90));
    let ram = percent(ram_budget(hardware), 85);
    let moe = std::iter::once(repo)
        .chain(tags.iter().map(String::as_str))
        .any(|text| {
            let text = text.to_ascii_lowercase();
            ["a3b", "a22b", "moe", "expert"]
                .iter()
                .any(|marker| text.contains(marker))
        });
    // Keep the fixed full-offload estimate. For the estimated RAM remainder,
    // apportion half the reserve to KV at the tuner's base context.
    const VRAM_OVERHEAD: u64 = 512 << 20;
    let resident_weight = gpu.map_or(0, |gpu| {
        let total = gpu.total_bytes.unwrap_or(hardware.ram_total_bytes);
        let (base_ctx, _, _) = crate::tuner::profile(total);
        let ctx = settings
            .ctx_limit
            .unwrap_or(base_ctx)
            .min(base_ctx)
            .min(context_length.unwrap_or(base_ctx))
            .max(128);
        let runtime_reserve = VRAM_OVERHEAD / 2;
        let kv_reserve = runtime_reserve * u64::from(ctx) / u64::from(base_ctx);
        let available = vram.saturating_sub(runtime_reserve + kv_reserve);
        (u128::from(available) * 100 / 106) as u64
    });
    let mut quants = main_quant_groups(files)
        .into_iter()
        .map(|group| {
            let size = group.size_bytes;
            let required_vram_bytes = percent(size, 106).saturating_add(VRAM_OVERHEAD);
            let status = if size == 0 {
                FitStatus::TooLarge
            } else if required_vram_bytes <= vram {
                FitStatus::FitsVram
            } else if size <= ram && moe && vram > 0 {
                FitStatus::MoeOffload
            } else if size <= ram {
                FitStatus::PartialRam
            } else {
                FitStatus::TooLarge
            };
            QuantEstimate {
                quant_id: group.key,
                label: group.label,
                size_bytes: size,
                required_vram_bytes,
                required_ram_bytes: if status == FitStatus::FitsVram {
                    size.saturating_add(2 * GIB)
                } else {
                    size.saturating_sub(resident_weight)
                },
                status,
                recommended: false,
            }
        })
        .collect::<Vec<_>>();
    quants.sort_by_key(|quant| quant.size_bytes);
    let recommended_quant_id = quants
        .iter_mut()
        .filter(|quant| quant.status != FitStatus::TooLarge)
        .min_by_key(|quant| (quant.status, quant.size_bytes))
        .map(|quant| {
            quant.recommended = true;
            quant.quant_id.clone()
        });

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

    RepoAssessment {
        repo: repo.into(),
        recommended_quant_id,
        quants,
        recommended_mmproj_id,
        mmprojs,
        note: Some("Оценка по размеру файла, точный план — после скачивания.".into()),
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
        let files = data
            .siblings
            .into_iter()
            .filter_map(Sibling::model_file)
            .collect::<Vec<_>>();
        let context_length = data.gguf.and_then(|gguf| gguf.context_length);
        Ok(assess_repo(
            &data.id,
            &data.tags,
            &files,
            hardware,
            settings,
            context_length,
        ))
    }

    pub async fn recommended(
        &self,
        hardware: &HardwareReport,
        settings: &Settings,
    ) -> AppResult<Vec<RecommendedModel>> {
        let [first, second, third, fourth] =
            RECOMMENDED_REPOS.map(|(repo, name, reason)| async move {
                let assessment = self.assess(repo, hardware, settings).await?;
                let quant = assessment
                    .quants
                    .into_iter()
                    .find(|quant| quant.recommended);
                Ok::<_, AppError>(RecommendedModel {
                    repo: assessment.repo,
                    name: name.into(),
                    reason: reason.into(),
                    quant_id: assessment.recommended_quant_id,
                    mmproj_id: assessment.recommended_mmproj_id,
                    size_bytes: quant.as_ref().map_or(0, |quant| quant.size_bytes),
                    status: quant.map_or(FitStatus::TooLarge, |quant| quant.status),
                })
            });
        let (first, second, third, fourth) = tokio::try_join!(first, second, third, fourth)?;
        Ok(vec![first, second, third, fourth])
    }

    async fn repo(&self, repo: &str) -> AppResult<Repo> {
        let mut url = hf_url(["api", "models"].into_iter().chain(repo_parts(repo)?))?;
        url.query_pairs_mut().append_pair("blobs", "true");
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
        .map_err(|_| failed("Hugging Face не ответил за 20 секунд"))?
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
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(AppError {
                    code: "hf_auth_required",
                    message: "Репозиторий Hugging Face может требовать доступа (gated). Запросите доступ и укажите действующий токен HF в настройках.".into(),
                    retryable: false,
                }),
                StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND | StatusCode::SEE_OTHER
                | StatusCode::TEMPORARY_REDIRECT | StatusCode::PERMANENT_REDIRECT => {
                    let location = response.headers().get(header::LOCATION)
                        .and_then(|value| value.to_str().ok())
                        .ok_or_else(|| failed("Hugging Face вернул перенаправление без Location"))?;
                    let next = url.join(location).map_err(failed)?;
                    if next.scheme() != "https" || !next.username().is_empty() || next.password().is_some() {
                        return Err(failed("Недопустимый адрес перенаправления Hugging Face"));
                    }
                    url = next;
                }
                _ => return Ok(response),
            }
        }
        Err(failed("Слишком много перенаправлений Hugging Face"))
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
        return Err(failed("Недопустимое имя репозитория Hugging Face"));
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
        .map_err(|_| failed("Неверный базовый адрес Hugging Face"))?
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
    fn recommended_repos_span_at_least_three_owners() {
        let owners = RECOMMENDED_REPOS
            .iter()
            .map(|(repo, _, _)| repo.split_once('/').unwrap().0.to_ascii_lowercase())
            .collect::<std::collections::BTreeSet<_>>();

        assert_eq!(RECOMMENDED_REPOS.len(), 4);
        assert!(owners.len() >= 3, "found only {owners:?}");
    }

    #[test]
    fn assessment_prefers_a_usable_quant_across_memory_profiles() {
        let raw = r#"[
            {"rfilename":"Tiny-Q4_K.gguf","size":3221225472},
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
            if vram == 6 {
                let capped = assess_repo(
                    "test/tiny",
                    &["family_moe".into()],
                    &files,
                    &hw,
                    &Settings {
                        ctx_limit: Some(2048),
                        ..Settings::default()
                    },
                    None,
                );
                assert_eq!(
                    capped.quants[1].required_vram_bytes,
                    report.quants[1].required_vram_bytes
                );
                assert!(capped.quants[1].required_ram_bytes < report.quants[1].required_ram_bytes);
            }
        }
    }
}
