use std::time::Duration;

use reqwest::{header::HeaderValue, Client, RequestBuilder, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{AppError, AppResult};

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ProviderProtocol {
    Openai,
    Anthropic,
}

impl ProviderProtocol {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Anthropic => "anthropic",
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderPreset {
    pub id: &'static str,
    name: &'static str,
    base_url: &'static str,
    protocol: ProviderProtocol,
    pub key_optional: bool,
}

impl ProviderPreset {
    const fn new(id: &'static str, name: &'static str, base_url: &'static str) -> Self {
        Self {
            id,
            name,
            base_url,
            protocol: ProviderProtocol::Openai,
            key_optional: false,
        }
    }
}

pub(crate) const PRESETS: &[ProviderPreset] = &[
    ProviderPreset::new("openrouter", "OpenRouter", "https://openrouter.ai/api/v1"),
    ProviderPreset::new(
        "gemini",
        "Google Gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
    ),
    ProviderPreset::new("groq", "Groq", "https://api.groq.com/openai/v1"),
    ProviderPreset::new("deepseek", "DeepSeek", "https://api.deepseek.com/v1"),
    ProviderPreset::new("openai", "OpenAI", "https://api.openai.com/v1"),
    ProviderPreset {
        protocol: ProviderProtocol::Anthropic,
        ..ProviderPreset::new("anthropic", "Anthropic", "https://api.anthropic.com")
    },
    ProviderPreset::new("opencode-zen", "OpenCode Zen", "https://opencode.ai/zen/v1"),
    ProviderPreset {
        key_optional: true,
        ..ProviderPreset::new("custom", "Custom OpenAI-compatible", "")
    },
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderProfile {
    pub id: String,
    pub preset: String,
    pub name: String,
    pub base_url: String,
    pub protocol: ProviderProtocol,
    pub enabled_models: Vec<String>,
    pub supports_vision: bool,
    pub has_key: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderSaveReq {
    pub id: Option<String>,
    pub preset: String,
    pub name: String,
    pub base_url: String,
    pub protocol: ProviderProtocol,
    pub enabled_models: Vec<String>,
    pub supports_vision: bool,
    pub api_key: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderTestReq {
    pub provider_id: Option<String>,
    pub preset: String,
    pub base_url: String,
    pub protocol: ProviderProtocol,
    pub api_key: Option<String>,
}

#[derive(Deserialize)]
struct ModelsResponse {
    data: Vec<ListedModel>,
}

#[derive(Deserialize)]
struct ListedModel {
    id: String,
    name: Option<String>,
    display_name: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderModel {
    pub id: String,
    pub name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderTestResult {
    pub models: Vec<ProviderModel>,
    pub warning: Option<String>,
}

pub(crate) fn normalize_base_url(raw: &str) -> AppResult<String> {
    let raw = raw.trim();
    let parseable =
        if raw == "localhost" || raw.starts_with("localhost:") || raw.starts_with("localhost/") {
            format!("http://{raw}")
        } else {
            raw.to_owned()
        };
    let invalid = || {
        AppError::new(
            "provider_invalid",
            "Enter an HTTP(S) base URL without credentials, query, or fragment",
            false,
        )
    };
    let url = Url::parse(&parseable).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

pub(crate) fn preset(id: &str) -> AppResult<&'static ProviderPreset> {
    PRESETS
        .iter()
        .find(|preset| preset.id == id)
        .ok_or_else(|| AppError::new("provider_invalid", "Unknown provider preset", false))
}

/// Read paths (chat startup) must keep working for profiles saved with a
/// preset that has since been retired; only new saves and tests validate.
pub(crate) fn key_optional(id: &str) -> bool {
    preset(id).map(|preset| preset.key_optional).unwrap_or(true)
}

/// Anthropic expects requests under /v1/messages, while its documented base
/// URL is the bare origin. Accept both forms without rewriting other URLs.
pub(crate) fn api_base_url(base_url: &str, protocol: ProviderProtocol) -> String {
    let base_url = base_url.trim_end_matches('/');
    if protocol == ProviderProtocol::Anthropic {
        let has_path = Url::parse(base_url)
            .map(|url| !url.path().trim_matches('/').is_empty())
            .unwrap_or(false);
        if !has_path {
            return format!("{base_url}/v1");
        }
    }
    base_url.to_owned()
}

pub(crate) fn http_client() -> AppResult<Client> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(180))
        .build()
        .map_err(|_| unreachable())
}

pub(crate) fn authenticated(
    mut request: RequestBuilder,
    preset: &str,
    protocol: ProviderProtocol,
    key: Option<&str>,
) -> AppResult<RequestBuilder> {
    if protocol == ProviderProtocol::Anthropic {
        request = request.header("anthropic-version", "2023-06-01");
    }
    if let Some(key) = key.filter(|key| !key.is_empty()) {
        let (header, raw) = match protocol {
            ProviderProtocol::Openai => ("authorization", format!("Bearer {key}")),
            ProviderProtocol::Anthropic => ("x-api-key", key.to_owned()),
        };
        let mut value = HeaderValue::from_str(&raw).map_err(|_| auth_error())?;
        value.set_sensitive(true);
        request = request.header(header, value);
    }
    if preset == "openrouter" {
        request = request
            .header("HTTP-Referer", "https://github.com/toku-app/toku")
            .header("X-Title", "Toku");
    }
    Ok(request)
}

pub(crate) fn auth_error() -> AppError {
    AppError::new(
        "provider_auth",
        "The provider requires a valid API key",
        false,
    )
}

pub(crate) fn unreachable() -> AppError {
    AppError::new(
        "provider_unreachable",
        "Could not reach the model endpoint",
        true,
    )
}

fn clip_detail(detail: &str, limit: usize) -> String {
    let mut clipped = detail.chars().take(limit).collect::<String>();
    if detail.chars().count() > limit {
        clipped.push('…');
    }
    clipped
}

fn error_detail(body: &str) -> Option<String> {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .or_else(|| value.get("error").and_then(Value::as_str))
                .or_else(|| value.get("message").and_then(Value::as_str))
                .or_else(|| value.get("detail").and_then(Value::as_str))
                .map(str::to_owned)
        })
        .or_else(|| {
            let text = body.split_whitespace().collect::<Vec<_>>().join(" ");
            (!text.is_empty()).then_some(text)
        })?;
    Some(clip_detail(&detail, 300))
}

pub(crate) fn response_error(status: StatusCode, body: &str) -> AppError {
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return auth_error();
    }
    let detail = error_detail(body)
        .or_else(|| status.canonical_reason().map(str::to_owned))
        .unwrap_or_else(|| "The endpoint rejected the request".into());
    AppError::new(
        "provider_response",
        format!("HTTP {}: {detail}", status.as_u16()),
        status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS,
    )
}

pub(crate) async fn test(
    req: ProviderTestReq,
    key: Option<String>,
) -> AppResult<ProviderTestResult> {
    let url = api_base_url(&normalize_base_url(&req.base_url)?, req.protocol);
    let request = authenticated(
        http_client()?.get(format!("{url}/models")),
        &req.preset,
        req.protocol,
        key.as_deref(),
    )?;
    let response = tokio::time::timeout(Duration::from_secs(20), request.send())
        .await
        .map_err(|_| unreachable())?
        .map_err(|_| unreachable())?;
    let status = response.status();
    if status == StatusCode::NOT_FOUND && req.protocol == ProviderProtocol::Anthropic {
        return Ok(ProviderTestResult {
            models: ["claude-sonnet-4-6", "claude-opus-4-6", "claude-haiku-4-5"]
                .into_iter()
                .map(|id| ProviderModel {
                    id: id.into(),
                    name: id.into(),
                })
                .collect(),
            warning: Some("Model listing is unavailable; showing common Claude model IDs".into()),
        });
    }
    if !status.is_success() {
        let detail = tokio::time::timeout(Duration::from_secs(20), response.text())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        return Err(response_error(status, &detail));
    }
    let result: ModelsResponse = tokio::time::timeout(Duration::from_secs(20), response.json())
        .await
        .map_err(|_| unreachable())?
        .map_err(|error| {
            if error.is_decode() {
                AppError::new(
                    "provider_response",
                    "The provider returned an invalid model list",
                    false,
                )
            } else {
                unreachable()
            }
        })?;
    let models = result
        .data
        .into_iter()
        .map(|model| ProviderModel {
            name: model
                .name
                .or(model.display_name)
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| model.id.clone()),
            id: model.id,
        })
        .collect();
    Ok(ProviderTestResult {
        models,
        warning: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_http::{Response, Server};

    async fn test_models(
        preset: &str,
        protocol: ProviderProtocol,
        status: u16,
        body: &'static str,
    ) -> AppResult<ProviderTestResult> {
        let server = Server::http("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}/v1/", server.server_addr());
        let is_openrouter = preset == "openrouter";
        let server = std::thread::spawn(move || {
            let request = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            let header = |name| {
                request
                    .headers()
                    .iter()
                    .find(|header| header.field.equiv(name))
                    .map(|header| header.value.as_str())
            };
            assert_eq!(request.url(), "/v1/models");
            if protocol == ProviderProtocol::Anthropic {
                assert_eq!(header("x-api-key"), Some("example-key"));
                assert_eq!(header("anthropic-version"), Some("2023-06-01"));
            } else {
                assert_eq!(header("Authorization"), Some("Bearer example-key"));
            }
            if is_openrouter {
                assert_eq!(
                    header("HTTP-Referer"),
                    Some("https://github.com/toku-app/toku")
                );
                assert_eq!(header("X-Title"), Some("Toku"));
            }
            request
                .respond(Response::from_string(body).with_status_code(status))
                .unwrap();
        });
        let result = test(
            ProviderTestReq {
                provider_id: None,
                preset: preset.into(),
                base_url,
                protocol,
                api_key: None,
            },
            Some("example-key".into()),
        )
        .await;
        server.join().unwrap();
        result
    }

    #[tokio::test]
    async fn listing_models_parses_ids_names_and_openrouter_headers() {
        let result = test_models(
            "openrouter",
            ProviderProtocol::Openai,
            200,
            r#"{"data":[{"id":"named","name":"Human name"},{"id":"fallback"}]}"#,
        )
        .await
        .unwrap();
        assert_eq!(result.models[0].name, "Human name");
        assert_eq!(result.models[1].name, "fallback");
        assert!(result.warning.is_none());
    }

    #[tokio::test]
    async fn listing_models_maps_unauthorized_without_exposing_credentials() {
        let error = test_models(
            "openai",
            ProviderProtocol::Openai,
            401,
            r#"{"error":"example-key"}"#,
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error.code, "provider_auth");
        assert!(!error.message.contains("example-key"));
    }

    #[tokio::test]
    async fn anthropic_404_returns_fallback_models_with_warning() {
        let result = test_models("anthropic", ProviderProtocol::Anthropic, 404, "")
            .await
            .unwrap();
        assert!(!result.models.is_empty());
        assert!(result.warning.is_some());
    }

    #[test]
    fn http_errors_surface_json_error_message() {
        let error = response_error(
            StatusCode::BAD_REQUEST,
            r#"{"error":{"message":"Invalid value for 'tools'","type":"invalid_request_error"}}"#,
        );
        assert_eq!(error.code, "provider_response");
        assert_eq!(error.message, "HTTP 400: Invalid value for 'tools'");
        assert!(!error.retryable);
    }

    #[test]
    fn http_errors_use_plain_text_when_json_has_no_message() {
        let error = response_error(StatusCode::BAD_REQUEST, "upstream rejected the request");
        assert_eq!(error.message, "HTTP 400: upstream rejected the request");
    }

    #[test]
    fn http_errors_truncate_long_details() {
        let body = "x".repeat(400);
        let error = response_error(StatusCode::INTERNAL_SERVER_ERROR, &body);
        assert!(error.message.starts_with("HTTP 500: xxx"));
        assert!(error.message.ends_with('…'));
        assert!(error.message.chars().count() <= 315);
        assert!(error.retryable);
    }

    #[test]
    fn http_auth_errors_do_not_echo_the_body() {
        let error = response_error(
            StatusCode::UNAUTHORIZED,
            r#"{"error":{"message":"example-key"}}"#,
        );
        assert_eq!(error.code, "provider_auth");
        assert!(!error.message.contains("example-key"));
    }

    #[test]
    fn catalog_contains_only_supported_presets_in_order() {
        let ids: Vec<_> = PRESETS.iter().map(|preset| preset.id).collect();
        assert_eq!(
            ids,
            [
                "openrouter",
                "gemini",
                "groq",
                "deepseek",
                "openai",
                "anthropic",
                "opencode-zen",
                "custom",
            ]
        );
        assert!(matches!(
            preset("anthropic").unwrap().protocol,
            ProviderProtocol::Anthropic
        ));
        assert_eq!(
            preset("anthropic").unwrap().base_url,
            "https://api.anthropic.com"
        );
        assert_eq!(
            preset("opencode-zen").unwrap().base_url,
            "https://opencode.ai/zen/v1"
        );
        assert!(!preset("opencode-zen").unwrap().key_optional);
        assert!(preset("opencode-go").is_err());
        assert!(preset("ollama").is_err());
    }

    #[test]
    fn retired_presets_load_on_read_paths_but_still_validate_for_writes() {
        assert!(key_optional("opencode-go"));
        assert!(key_optional("custom"));
        assert!(!key_optional("openrouter"));
        assert!(preset("opencode-go").is_err());
    }

    #[test]
    fn anthropic_api_base_gets_version_segment_only_when_missing() {
        assert_eq!(
            api_base_url("https://api.anthropic.com", ProviderProtocol::Anthropic),
            "https://api.anthropic.com/v1"
        );
        assert_eq!(
            api_base_url("https://api.anthropic.com/v1/", ProviderProtocol::Anthropic),
            "https://api.anthropic.com/v1"
        );
        assert_eq!(
            api_base_url("https://api.openai.com/v1", ProviderProtocol::Openai),
            "https://api.openai.com/v1"
        );
    }
}
