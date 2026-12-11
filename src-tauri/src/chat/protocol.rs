use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::history::normalize_turns;
use super::tool_protocol::Round;
use super::{ChatAttachment, ChatRole, ChatStreamReq, ChatTurn};
use crate::error::{AppError, AppResult};
use crate::providers::{self, ProviderProtocol};

const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const MAX_SSE_EVENT_BYTES: usize = 8 * 1024 * 1024;
/// Rough character budget for a local `llama-server` request. 48k chars is
/// about 12k tokens, comfortably below the 16k default context while leaving
/// room for the reply and tool schemas.
const LOCAL_CONTEXT_CHARS: usize = 48_000;

/// Replaces the oldest, largest tool outputs with a short marker so long
/// agent chains cannot overflow `n_ctx` with `exceeds the available context
/// size`. Tool-call pairing is preserved: only the content shrinks.
fn trim_local_context(body: &mut Value) {
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    let mut total = messages
        .iter()
        .map(|message| message["content"].as_str().map(str::len).unwrap_or(0))
        .sum::<usize>();
    if total <= LOCAL_CONTEXT_CHARS {
        return;
    }
    const MARKER: &str = "[older tool output trimmed to fit the context window]";
    for message in messages.iter_mut() {
        if message["role"] != "tool" {
            continue;
        }
        let length = message["content"].as_str().map(str::len).unwrap_or(0);
        if length > 512 {
            message["content"] = json!(MARKER);
            total = total.saturating_sub(length) + MARKER.len();
        }
        if total <= LOCAL_CONTEXT_CHARS {
            break;
        }
    }
}

pub(crate) struct TargetEndpoint {
    pub base_url: String,
    pub protocol: ProviderProtocol,
    pub preset: String,
    pub key: Option<String>,
    pub model: String,
    pub model_label: String,
    pub provider_id: Option<String>,
    pub local_context: Option<u32>,
    pub supports_vision: bool,
}

impl TargetEndpoint {
    pub(super) fn payload(&self, req: &ChatStreamReq) -> AppResult<Value> {
        let anthropic = self.protocol == ProviderProtocol::Anthropic;
        self.guard_pdf_payload(req)?;
        for turn in &req.messages {
            if !turn.attachments.is_empty() {
                if turn.role != ChatRole::User {
                    return Err(AppError::new(
                        "attachment_invalid",
                        "Attachments are only accepted on user messages",
                        false,
                    ));
                }
                for attachment in &turn.attachments {
                    validate_attachment(attachment, self.supports_vision)?;
                }
            }
        }
        let mut system = Vec::new();
        let mut turns = Vec::new();
        for turn in &req.messages {
            if anthropic && turn.role == ChatRole::System {
                system.push(turn.content.as_str());
            } else {
                turns.push(turn.clone());
            }
        }
        // Normalize after Anthropic system extraction so users separated only
        // by an extracted system turn are merged on the wire as well.
        let turns = normalize_turns(&turns);
        let messages = turns
            .iter()
            .map(|turn| {
                json!({ "role": turn.role.as_str(), "content": message_content(turn, anthropic) })
            })
            .collect::<Vec<_>>();
        let mut body = json!({ "model": self.model, "messages": messages, "stream": true });
        if anthropic {
            body["max_tokens"] = json!(req.max_tokens.unwrap_or(4096));
            if !system.is_empty() {
                body["system"] = json!(system.join("\n\n"));
            }
        } else {
            // OpenCode Go's OpenAI-compatible gateway rejects stream_options.
            if self.preset != "opencode-go" {
                body["stream_options"] = json!({ "include_usage": true });
            }
            if let Some(max_tokens) = req.max_tokens {
                body["max_tokens"] = json!(max_tokens);
            }
        }
        if let Some(temperature) = req.temperature {
            body["temperature"] = json!(temperature);
        }
        Ok(body)
    }

    fn guard_pdf_payload(&self, req: &ChatStreamReq) -> AppResult<()> {
        let has_pdf = req.messages.iter().any(|turn| {
            turn.attachments
                .iter()
                .any(|item| matches!(item, ChatAttachment::Pdf { .. }))
        });
        if !has_pdf {
            return Ok(());
        }
        if let Some(provider_id) = &self.provider_id {
            if req.confirm_pdf_provider_id.as_ref() != Some(provider_id) {
                return Err(AppError::new(
                    "pdf_cloud_confirmation",
                    "Confirm sending PDF text to the selected provider",
                    false,
                ));
            }
        }
        if let Some(ctx) = self.local_context {
            // Reserve room for the reply and chat template, using the existing
            // local approximation of roughly three UTF-8 bytes per token.
            let reserve = req.max_tokens.unwrap_or(ctx / 4).max(128);
            let budget = (ctx.saturating_sub(reserve) as usize * 3).min(LOCAL_CONTEXT_CHARS);
            let bytes = req
                .messages
                .iter()
                .map(|turn| {
                    turn.content.len()
                        + 16
                        + turn
                            .attachments
                            .iter()
                            .map(|item| match item {
                                ChatAttachment::Text { name, text, .. }
                                | ChatAttachment::Pdf { name, text, .. } => {
                                    name.len() + text.len() + 12
                                }
                                ChatAttachment::Image { .. } => 0,
                            })
                            .sum::<usize>()
                })
                .sum::<usize>();
            if bytes > budget {
                return Err(AppError::new(
                    "pdf_context_limit",
                    "The document and chat history exceed the local model context",
                    false,
                ));
            }
        }
        Ok(())
    }

    /// Produces the exact JSON that goes on the wire. OpenAI-compatible
    /// gateways are strict about empty tool arrays and orphaned tool choices.
    pub(super) fn wire_body(&self, body: &Value) -> AppResult<Value> {
        let mut body = body.clone();
        if self.provider_id.is_none() {
            trim_local_context(&mut body);
        }
        if self.protocol == ProviderProtocol::Openai {
            sanitize_openai_body(&mut body)?;
        }
        Ok(body)
    }

    fn request(&self, body: &Value) -> AppResult<reqwest::RequestBuilder> {
        let path = match self.protocol {
            ProviderProtocol::Openai => "chat/completions",
            ProviderProtocol::Anthropic => "messages",
        };
        let url = format!("{}/{path}", self.base_url.trim_end_matches('/'));
        providers::authenticated(
            providers::http_client()?
                .post(url)
                .header("accept", "text/event-stream")
                .json(body),
            &self.preset,
            self.protocol,
            self.key.as_deref(),
        )
    }
}

const OPENAI_MESSAGE_FIELDS: &[&str] = &["role", "content", "name", "tool_calls", "tool_call_id"];

fn payload_invalid() -> AppError {
    AppError::internal("Cannot encode the chat request")
}

fn valid_tool_calls(value: &Value) -> bool {
    value.as_array().is_some_and(|calls| {
        calls.iter().all(|call| {
            call["id"].as_str().is_some_and(|id| !id.is_empty())
                && call["type"] == "function"
                && call["function"]["name"]
                    .as_str()
                    .is_some_and(|name| !name.is_empty())
                && call["function"]["arguments"].is_string()
        })
    })
}

fn sanitize_openai_body(body: &mut Value) -> AppResult<()> {
    let object = body.as_object_mut().ok_or_else(payload_invalid)?;
    let has_tools = object
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(|tools| !tools.is_empty());
    if !has_tools {
        object.remove("tools");
        object.remove("tool_choice");
    } else if object.get("tool_choice").is_some_and(Value::is_null) {
        object.remove("tool_choice");
    }
    let messages = object
        .get_mut("messages")
        .and_then(Value::as_array_mut)
        .ok_or_else(payload_invalid)?;
    for message in messages {
        let map = message.as_object_mut().ok_or_else(payload_invalid)?;
        map.retain(|key, _| OPENAI_MESSAGE_FIELDS.contains(&key.as_str()));
        let role = map
            .get("role")
            .and_then(Value::as_str)
            .ok_or_else(payload_invalid)?;
        let content = map.get("content");
        match role {
            "system" | "user" => {
                if !content.is_some_and(|content| content.is_string() || content.is_array()) {
                    return Err(payload_invalid());
                }
            }
            "assistant" => {
                if !content.is_some_and(|content| {
                    content.is_string() || content.is_array() || content.is_null()
                }) {
                    return Err(payload_invalid());
                }
            }
            "tool" => {
                let valid = content.is_some_and(Value::is_string)
                    && map
                        .get("tool_call_id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| !id.is_empty());
                if !valid {
                    return Err(payload_invalid());
                }
            }
            _ => return Err(payload_invalid()),
        }
        if let Some(calls) = map.get("tool_calls") {
            if role != "assistant" || !valid_tool_calls(calls) {
                return Err(payload_invalid());
            }
        }
        if role != "tool" && map.contains_key("tool_call_id") {
            return Err(payload_invalid());
        }
    }
    Ok(())
}

fn message_content(turn: &ChatTurn, anthropic: bool) -> Value {
    let mut merged = turn.content.clone();
    let mut images = Vec::new();
    for attachment in &turn.attachments {
        match attachment {
            ChatAttachment::Image {
                mime, data_base64, ..
            } => images.push((mime, data_base64)),
            ChatAttachment::Text { name, text, .. } | ChatAttachment::Pdf { name, text, .. } => {
                if !merged.is_empty() {
                    merged.push_str("\n\n");
                }
                merged.push_str(&format!("--- {name} ---\n{text}"));
            }
        }
    }
    if images.is_empty() && (!anthropic || turn.role != ChatRole::User) {
        return json!(merged);
    }
    let mut blocks = Vec::new();
    if !merged.is_empty() || images.is_empty() {
        blocks.push(json!({ "type": "text", "text": merged }));
    }
    for (mime, data_base64) in images {
        blocks.push(if anthropic {
            json!({ "type": "image", "source": { "type": "base64", "media_type": mime, "data": data_base64 } })
        } else {
            json!({ "type": "image_url", "image_url": { "url": format!("data:{mime};base64,{data_base64}") } })
        });
    }
    json!(blocks)
}

fn validate_attachment(attachment: &ChatAttachment, supports_vision: bool) -> AppResult<()> {
    match attachment {
        ChatAttachment::Image {
            mime, data_base64, ..
        } => {
            if !supports_vision {
                return Err(AppError::new(
                    "vision_unsupported",
                    "The selected model does not accept images",
                    false,
                ));
            }
            let invalid = || {
                AppError::new(
                    "attachment_invalid",
                    "Attach a valid base64-encoded PNG, JPEG, or WebP image",
                    false,
                )
            };
            let too_large = || {
                AppError::new(
                    "attachment_too_large",
                    "Each image must be at most 20 MiB decoded",
                    false,
                )
            };
            if !matches!(mime.as_str(), "image/png" | "image/jpeg" | "image/webp")
                || data_base64.is_empty()
            {
                return Err(invalid());
            }
            // Reject oversized IPC inputs before allocating a decoded copy.
            if data_base64.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4 {
                return Err(too_large());
            }
            if STANDARD.decode(data_base64).map_err(|_| invalid())?.len() > MAX_IMAGE_BYTES {
                return Err(too_large());
            }
            Ok(())
        }
        ChatAttachment::Pdf {
            name,
            text,
            page_count,
            ..
        } => {
            if name.trim().is_empty()
                || name.len() > 1024
                || name.chars().any(char::is_control)
                || text.trim().is_empty()
                || text.contains('\0')
                || text.len() > crate::pdf::MAX_TEXT_BYTES
                || !(1..=crate::pdf::MAX_PAGES).contains(page_count)
            {
                return Err(AppError::new(
                    "pdf_invalid",
                    "The PDF attachment is invalid",
                    false,
                ));
            }
            Ok(())
        }
        ChatAttachment::Text { text, .. } => {
            if text.trim().is_empty() || text.contains('\0') {
                return Err(AppError::new(
                    "attachment_invalid",
                    "Attached text is empty or contains unsupported characters",
                    false,
                ));
            }
            if text.len() > 256 * 1024 {
                return Err(AppError::new(
                    "attachment_too_large",
                    "Each text attachment must be at most 256 KiB",
                    false,
                ));
            }
            Ok(())
        }
    }
}

#[derive(Default)]
pub(crate) struct Sse {
    line: Vec<u8>,
    data: Vec<u8>,
}

impl Sse {
    pub(crate) fn feed(
        &mut self,
        bytes: &[u8],
        mut event: impl FnMut(&[u8]) -> AppResult<bool>,
    ) -> AppResult<bool> {
        for line in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.line.len() + self.data.len() + line.len() > MAX_SSE_EVENT_BYTES {
                return Err(invalid_stream());
            }
            self.line.extend_from_slice(line);
            if line.ends_with(b"\n") && self.finish_line(&mut event)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn finish_line(&mut self, event: &mut impl FnMut(&[u8]) -> AppResult<bool>) -> AppResult<bool> {
        let line = self.line.strip_suffix(b"\n").unwrap_or(&self.line);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let mut terminal = false;
        if line.is_empty() {
            if !self.data.is_empty() {
                terminal = event(&self.data[..self.data.len() - 1])?;
                self.data.clear();
            }
        } else if let Some(data) = line.strip_prefix(b"data:") {
            self.data
                .extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
            self.data.push(b'\n');
        }
        self.line.clear();
        Ok(terminal)
    }

    pub(crate) fn finish(
        mut self,
        mut event: impl FnMut(&[u8]) -> AppResult<bool>,
    ) -> AppResult<bool> {
        if self.finish_line(&mut event)? {
            return Ok(true);
        }
        self.finish_line(&mut event)
    }
}

pub(super) enum Part<'a> {
    Text(&'a str),
    Reasoning(&'a str),
    Usage {
        prompt: Option<i64>,
        completion: Option<i64>,
    },
}

fn count(value: &Value) -> Option<i64> {
    value.as_i64().filter(|count| *count >= 0)
}

fn invalid_stream() -> AppError {
    AppError::new(
        "chat_response",
        "The model endpoint returned an invalid streaming response",
        true,
    )
}

fn handle_event(
    bytes: &[u8],
    protocol: ProviderProtocol,
    mut emit: impl FnMut(Part<'_>),
    finished_choice: &mut bool,
    round: Option<&mut Round>,
) -> AppResult<bool> {
    if bytes == b"[DONE]" && protocol == ProviderProtocol::Openai {
        return Ok(true);
    }
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(false);
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| invalid_stream())?;
    let kind = value["type"].as_str().unwrap_or_default();
    if kind == "error" || value.get("error").is_some_and(|error| !error.is_null()) {
        return Err(AppError::new(
            "chat_response",
            "The model endpoint reported a streaming error",
            true,
        ));
    }
    if let Some(round) = round {
        round.observe(protocol, &value)?;
    }
    match protocol {
        ProviderProtocol::Openai => {
            let choice = &value["choices"][0];
            let delta = &choice["delta"];
            if let Some(reasoning) = delta["reasoning_content"]
                .as_str()
                .or_else(|| delta["reasoning"].as_str())
            {
                emit(Part::Reasoning(reasoning));
            }
            if let Some(text) = delta["content"].as_str() {
                emit(Part::Text(text));
            }
            *finished_choice |= choice["finish_reason"].is_string();
            if let Some(usage) = value.get("usage").filter(|usage| usage.is_object()) {
                emit(Part::Usage {
                    prompt: count(&usage["prompt_tokens"]),
                    completion: count(&usage["completion_tokens"]),
                });
            }
        }
        ProviderProtocol::Anthropic => match kind {
            "content_block_start" => {
                let block = &value["content_block"];
                match block["type"].as_str() {
                    Some("text") => emit(Part::Text(block["text"].as_str().unwrap_or_default())),
                    Some("thinking") => emit(Part::Reasoning(
                        block["thinking"].as_str().unwrap_or_default(),
                    )),
                    _ => {}
                }
            }
            "content_block_delta" => {
                let delta = &value["delta"];
                match delta["type"].as_str() {
                    Some("text_delta") => {
                        emit(Part::Text(delta["text"].as_str().unwrap_or_default()))
                    }
                    Some("thinking_delta") => emit(Part::Reasoning(
                        delta["thinking"].as_str().unwrap_or_default(),
                    )),
                    _ => {}
                }
            }
            "message_start" | "message_delta" => {
                let usage = if kind == "message_start" {
                    &value["message"]["usage"]
                } else {
                    &value["usage"]
                };
                emit(Part::Usage {
                    prompt: count(&usage["input_tokens"]),
                    completion: count(&usage["output_tokens"]),
                });
            }
            "message_stop" => return Ok(true),
            _ => {}
        },
    }
    Ok(false)
}

pub(super) async fn receive(
    endpoint: &TargetEndpoint,
    body: &Value,
    token: &CancellationToken,
    mut emit: impl FnMut(Part<'_>),
) -> AppResult<Round> {
    let body = endpoint.wire_body(body)?;
    let response = endpoint
        .request(&body)?
        .send()
        .await
        .map_err(|_| providers::unreachable())?;
    let status = response.status();
    if !status.is_success() {
        let detail = tokio::time::timeout(Duration::from_secs(10), response.text())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        return Err(providers::response_error(status, &detail));
    }
    let mut stream = response.bytes_stream();
    let mut sse = Sse::default();
    let mut finished_choice = false;
    let mut round = Round::default();
    let track_tools = body
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(|tools| !tools.is_empty());
    let mut event = |data: &[u8]| {
        if token.is_cancelled() {
            return Ok(true);
        }
        handle_event(
            data,
            endpoint.protocol,
            &mut emit,
            &mut finished_choice,
            track_tools.then_some(&mut round),
        )
    };
    while let Some(bytes) = stream.next().await {
        if sse.feed(&bytes.map_err(|_| providers::unreachable())?, &mut event)? {
            return Ok(round);
        }
    }
    if sse.finish(event)? || finished_choice {
        return Ok(round);
    }
    Err(AppError::new(
        "chat_response",
        "The model stream ended before completion",
        true,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload_request(max_tokens: Option<u32>) -> ChatStreamReq {
        ChatStreamReq {
            stream_id: "test-stream".into(),
            conversation_id: None,
            target: crate::chat::ModelTarget::Local {
                model_id: "model".into(),
                _model_name: "Model".into(),
                _supports_vision: false,
            },
            messages: vec![
                ChatTurn {
                    role: ChatRole::System,
                    content: "System prompt".into(),
                    reasoning: None,
                    attachments: Vec::new(),
                },
                ChatTurn {
                    role: ChatRole::User,
                    content: "Hello".into(),
                    reasoning: None,
                    attachments: Vec::new(),
                },
            ],
            confirm_pdf_provider_id: None,
            temperature: Some(0.2),
            max_tokens,
            tools: None,
            skills: Vec::new(),
        }
    }

    fn payload_endpoint(preset: &str) -> TargetEndpoint {
        TargetEndpoint {
            base_url: String::new(),
            protocol: ProviderProtocol::Openai,
            preset: preset.into(),
            key: Some("example-key".into()),
            model: "model".into(),
            model_label: "Model".into(),
            provider_id: Some("provider".into()),
            local_context: None,
            supports_vision: false,
        }
    }

    fn turn(role: ChatRole, content: &str) -> ChatTurn {
        ChatTurn {
            role,
            content: content.into(),
            reasoning: None,
            attachments: Vec::new(),
        }
    }

    fn conversation(messages: Vec<ChatTurn>) -> ChatStreamReq {
        ChatStreamReq {
            messages,
            ..payload_request(None)
        }
    }

    #[test]
    fn openai_payload_merges_consecutive_user_turns() {
        let body = payload_endpoint("custom")
            .payload(&conversation(vec![
                turn(ChatRole::System, "System prompt"),
                turn(ChatRole::User, "a"),
                turn(ChatRole::User, "b"),
                turn(ChatRole::Assistant, "c"),
                turn(ChatRole::User, "d"),
                turn(ChatRole::User, "e"),
            ]))
            .unwrap();
        let messages = body["messages"].as_array().unwrap();
        let roles = messages
            .iter()
            .map(|message| message["role"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(roles, ["system", "user", "assistant", "user"]);
        assert_eq!(messages[1]["content"], json!("a\n\nb"));
        assert_eq!(messages[2]["content"], json!("c"));
        assert_eq!(messages[3]["content"], json!("d\n\ne"));
    }

    #[test]
    fn openai_payload_keeps_a_leading_assistant_turn() {
        let body = payload_endpoint("custom")
            .payload(&conversation(vec![
                turn(ChatRole::Assistant, "earlier answer"),
                turn(ChatRole::User, "a"),
                turn(ChatRole::User, "b"),
            ]))
            .unwrap();
        let messages = body["messages"].as_array().unwrap();
        let roles = messages
            .iter()
            .map(|message| message["role"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(roles, ["assistant", "user"]);
    }

    #[test]
    fn anthropic_payload_alternates_users_and_extracts_system() {
        let mut endpoint = payload_endpoint("anthropic");
        endpoint.protocol = ProviderProtocol::Anthropic;
        let body = endpoint
            .payload(&conversation(vec![
                turn(ChatRole::System, "System prompt"),
                turn(ChatRole::User, "a"),
                turn(ChatRole::User, "b"),
                turn(ChatRole::Assistant, "c"),
                turn(ChatRole::User, "d"),
                turn(ChatRole::User, "e"),
            ]))
            .unwrap();
        assert_eq!(body["system"], json!("System prompt"));
        let messages = body["messages"].as_array().unwrap();
        let roles = messages
            .iter()
            .map(|message| message["role"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(roles, ["user", "assistant", "user"]);
        assert_eq!(messages[0]["content"][0]["text"], json!("a\n\nb"));
        assert_eq!(messages[1]["content"], json!("c"));
        assert_eq!(messages[2]["content"][0]["text"], json!("d\n\ne"));
    }

    #[test]
    fn anthropic_payload_merges_users_split_only_by_extracted_systems() {
        let mut endpoint = payload_endpoint("anthropic");
        endpoint.protocol = ProviderProtocol::Anthropic;
        let body = endpoint
            .payload(&conversation(vec![
                turn(ChatRole::User, "a"),
                turn(ChatRole::System, "middle instruction"),
                turn(ChatRole::User, "b"),
            ]))
            .unwrap();
        assert_eq!(body["system"], json!("middle instruction"));
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["role"], json!("user"));
        assert_eq!(messages[0]["content"][0]["text"], json!("a\n\nb"));
    }

    #[test]
    fn trims_old_tool_outputs_to_fit_the_local_context() {
        let big = "x".repeat(60_000);
        let mut body = json!({
            "messages": [
                {"role": "user", "content": "hello"},
                {"role": "assistant", "content": null, "tool_calls": [{"id": "1", "type": "function", "function": {"name": "web_search", "arguments": "{}"}}]},
                {"role": "tool", "tool_call_id": "1", "content": big},
                {"role": "assistant", "content": "done"},
            ]
        });
        trim_local_context(&mut body);
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 4);
        assert!(messages[2]["content"].as_str().unwrap().len() < 100);
        assert_eq!(messages[2]["tool_call_id"], "1");
        assert_eq!(messages[0]["content"], "hello");
    }

    #[test]
    fn opencode_go_payload_drops_stream_options_and_uses_max_tokens() {
        let body = payload_endpoint("opencode-go")
            .payload(&payload_request(Some(512)))
            .unwrap();
        assert!(body.get("stream_options").is_none());
        assert_eq!(body["max_tokens"], json!(512));
        assert!(body.get("max_completion_tokens").is_none());
        assert_eq!(body["stream"], json!(true));
    }

    #[test]
    fn custom_openai_payload_keeps_stream_usage() {
        let body = payload_endpoint("custom")
            .payload(&payload_request(Some(512)))
            .unwrap();
        assert_eq!(body["stream_options"], json!({"include_usage": true}));
        assert_eq!(body["max_tokens"], json!(512));
    }

    #[test]
    fn openai_wire_body_omits_empty_tools_and_orphan_tool_choice() {
        let endpoint = payload_endpoint("opencode-go");
        let mut body = endpoint.payload(&payload_request(Some(512))).unwrap();
        body["tools"] = json!([]);
        body["tool_choice"] = json!("auto");
        body["messages"][0]["provider_extra"] = json!(true);
        let wire = endpoint.wire_body(&body).unwrap();
        assert!(wire.get("tools").is_none());
        assert!(wire.get("tool_choice").is_none());
        let keys = wire["messages"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>();
        assert_eq!(keys, ["content", "role"]);
    }

    #[test]
    fn openai_wire_body_keeps_standard_tool_shapes_and_removes_extras() {
        let endpoint = payload_endpoint("custom");
        let mut body = endpoint.payload(&payload_request(None)).unwrap();
        body["tools"] = json!([{
            "type": "function",
            "function": {"name": "web_search", "description": "Search", "parameters": {"type": "object"}}
        }]);
        body["tool_choice"] = json!({"type": "function", "function": {"name": "web_search"}});
        body["messages"] = json!([
            {"role": "system", "content": "System prompt", "system_extra": true},
            {"role": "user", "content": "hi"},
            {"role": "assistant", "content": null, "assistant_extra": true, "tool_calls": [
                {"id": "call-1", "type": "function", "function": {
                    "name": "web_search", "arguments": "{\"query\":\"x\"}"
                }}
            ]},
            {"role": "tool", "tool_call_id": "call-1", "content": "{\"status\":\"success\"}", "tool_extra": true}
        ]);
        let wire = endpoint.wire_body(&body).unwrap();
        assert_eq!(wire["tools"].as_array().unwrap().len(), 1);
        assert_eq!(wire["tool_choice"]["function"]["name"], "web_search");
        let keys = |index: usize| {
            wire["messages"][index]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(0), ["content", "role"]);
        assert_eq!(keys(2), ["content", "role", "tool_calls"]);
        assert_eq!(keys(3), ["content", "role", "tool_call_id"]);
        assert!(!wire.to_string().contains("_extra"));
    }

    #[test]
    fn anthropic_payload_is_left_untouched() {
        let mut endpoint = payload_endpoint("anthropic");
        endpoint.protocol = ProviderProtocol::Anthropic;
        let body = endpoint.payload(&payload_request(None)).unwrap();
        assert_eq!(body["max_tokens"], json!(4096));
        assert_eq!(body["system"], json!("System prompt"));
        assert!(body.get("stream_options").is_none());
        assert_eq!(endpoint.wire_body(&body).unwrap(), body);
    }

    #[test]
    fn openai_reasoning_is_a_fallback_without_duplicates() {
        let mut parts = Vec::new();
        let mut finished = false;
        for event in [
            br#"{"choices":[{"delta":{"reasoning":"fallback","content":"answer"}}]}"#.as_slice(),
            br#"{"choices":[{"delta":{"reasoning_content":"primary","reasoning":"duplicate"}}]}"#,
        ] {
            handle_event(
                event,
                ProviderProtocol::Openai,
                |part| match part {
                    Part::Reasoning(text) => parts.push(("reasoning", text.to_owned())),
                    Part::Text(text) => parts.push(("text", text.to_owned())),
                    Part::Usage { .. } => panic!("unexpected usage"),
                },
                &mut finished,
                None,
            )
            .unwrap();
        }
        assert_eq!(
            parts,
            [
                ("reasoning", "fallback".into()),
                ("text", "answer".into()),
                ("reasoning", "primary".into()),
            ]
        );
    }
}
