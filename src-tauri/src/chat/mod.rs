mod history;
mod protocol;
mod runtime;
#[cfg(test)]
mod tests;
mod tool_protocol;

pub(crate) use protocol::Sse;
pub(crate) use protocol::TargetEndpoint;
#[cfg(test)]
use runtime::run_stream;
pub(crate) use runtime::{run_stream_with_tools, ActiveStream, ChatRuntime, Decision};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ChatRole {
    System,
    User,
    Assistant,
}

impl ChatRole {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum ModelTarget {
    Local {
        model_id: String,
        #[serde(rename = "modelName")]
        _model_name: String,
        #[serde(rename = "supportsVision")]
        _supports_vision: bool,
    },
    Provider {
        provider_id: String,
        #[serde(rename = "providerName")]
        _provider_name: String,
        #[serde(rename = "preset")]
        _preset: String,
        model_id: String,
        model_name: String,
        #[serde(rename = "supportsVision")]
        _supports_vision: bool,
    },
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum ChatAttachment {
    Image {
        id: String,
        mime: String,
        name: String,
        data_base64: String,
    },
    Text {
        id: String,
        mime: String,
        name: String,
        text: String,
    },
    Pdf {
        id: String,
        name: String,
        text: String,
        page_count: u32,
        truncated: bool,
    },
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChatTurn {
    pub role: ChatRole,
    pub content: String,
    pub reasoning: Option<String>,
    #[serde(default)]
    pub attachments: Vec<ChatAttachment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChatStreamReq {
    pub stream_id: String,
    pub conversation_id: Option<String>,
    pub target: ModelTarget,
    pub confirm_pdf_provider_id: Option<String>,
    pub messages: Vec<ChatTurn>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub tools: Option<crate::tools::Toggles>,
    #[serde(default)]
    pub skills: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChatMessage {
    pub id: String,
    pub conversation_id: String,
    pub role: ChatRole,
    pub content: String,
    pub reasoning: Option<String>,
    pub model_label: Option<String>,
    pub provider_id: Option<String>,
    pub ttft_ms: Option<i64>,
    pub tok_per_sec: Option<f64>,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub attachments: Vec<ChatAttachment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_steps: Option<serde_json::Value>,
    pub created_at_ms: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConversationSummary {
    pub id: String,
    pub title: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub message_count: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConversationDetail {
    #[serde(flatten)]
    pub summary: ConversationSummary,
    pub messages: Vec<ChatMessage>,
}

#[derive(Serialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum ChatEvent {
    Start {
        conversation_id: String,
        user_message_id: String,
        assistant_message_id: String,
    },
    Reasoning {
        delta: String,
    },
    Delta {
        delta: String,
    },
    Usage {
        prompt_tokens: i64,
        completion_tokens: i64,
    },
    Done {
        message: ChatMessage,
        conversation: ConversationSummary,
        ttft_ms: i64,
        tok_per_sec: f64,
    },
    Aborted {
        message: ChatMessage,
        conversation: ConversationSummary,
        ttft_ms: Option<i64>,
        tok_per_sec: Option<f64>,
    },
    Error {
        code: &'static str,
        message: String,
        retryable: bool,
    },
    #[serde(rename = "toolCall")]
    ToolCall {
        stream_id: String,
        call_id: String,
        name: String,
        arguments: serde_json::Value,
    },
    #[serde(rename = "toolApprovalRequired")]
    ToolApprovalRequired {
        stream_id: String,
        call_id: String,
        name: String,
        approval: crate::tools::Approval,
    },
    #[serde(rename = "toolResult")]
    ToolResult {
        stream_id: String,
        call_id: String,
        name: String,
        result: serde_json::Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        display: Option<serde_json::Value>,
        status: &'static str,
        duration_ms: u64,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChatStreamResult {
    pub conversation_id: String,
    pub assistant_message_id: String,
}
