use tauri::{ipc::Channel, AppHandle, Manager, State, WebviewWindow};

use super::providers::{background_error, with_state};
use crate::chat::{
    self, ChatEvent, ChatStreamReq, ChatStreamResult, ConversationDetail, ConversationSummary,
    ModelTarget, TargetEndpoint,
};
use crate::error::{AppError, AppResult};
use crate::providers::{self, ProviderProtocol};
use crate::state::AppState;

#[tauri::command]
pub fn chats_list(state: State<'_, AppState>) -> AppResult<Vec<ConversationSummary>> {
    state.db.chats()
}

#[tauri::command]
pub fn chat_get(id: String, state: State<'_, AppState>) -> AppResult<ConversationDetail> {
    state.db.chat(&id)
}

#[tauri::command]
pub fn chat_rename(id: String, title: String, state: State<'_, AppState>) -> AppResult<()> {
    state.db.rename_chat(&id, &title)
}

#[tauri::command]
pub fn chat_delete(id: String, state: State<'_, AppState>) -> AppResult<()> {
    state.db.delete_chat(&id)
}

#[tauri::command]
pub fn chat_edit_message(
    conversation_id: String,
    message_id: String,
    content: String,
    state: State<'_, AppState>,
) -> AppResult<ConversationDetail> {
    state
        .db
        .edit_message(&conversation_id, &message_id, &content)
}

#[tauri::command]
pub fn chat_abort(stream_id: String, window: WebviewWindow, state: State<'_, AppState>) {
    state.chat.abort(&stream_id, window.label());
}

#[tauri::command]
pub async fn chat_stream(
    req: ChatStreamReq,
    on_event: Channel<ChatEvent>,
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> AppResult<ChatStreamResult> {
    let job = state.chat.start(&req.stream_id, window.label())?;
    let disconnect = job.token.clone().drop_guard();
    let endpoint = resolve_target(app.clone(), &state, &req.target).await?;
    let result = tokio::spawn(async move {
        let state = app.state::<AppState>();
        chat::run_stream_with_tools(
            &state.db,
            req,
            endpoint,
            job,
            &state.tools,
            state.secrets.as_ref(),
            |event| on_event.send(event).is_ok(),
        )
        .await
    })
    .await
    .map_err(|_| background_error())?;
    disconnect.disarm();
    result
}

async fn resolve_target(
    app: AppHandle,
    state: &AppState,
    target: &ModelTarget,
) -> AppResult<TargetEndpoint> {
    match target {
        ModelTarget::Local { model_id, .. } => {
            let (port, api_token, context) = state
                .engine
                .local_endpoint_for(model_id)
                .await
                .ok_or_else(|| {
                    AppError::new(
                        "engine_not_ready",
                        "Start the requested local model before sending a message",
                        true,
                    )
                })?;
            let model = state.db.model(model_id)?;
            Ok(TargetEndpoint {
                base_url: format!("http://127.0.0.1:{port}/v1"),
                protocol: ProviderProtocol::Openai,
                preset: String::new(),
                key: Some(api_token),
                model: model_id.clone(),
                model_label: model.name,
                provider_id: None,
                local_context: Some(context),
                supports_vision: model.mmproj_path.is_some(),
            })
        }
        ModelTarget::Provider {
            provider_id,
            model_id,
            model_name,
            ..
        } => {
            let id = provider_id.clone();
            let (profile, key) = with_state(app, move |state| {
                state.db.provider_credentials(state.secrets.as_ref(), &id)
            })
            .await?;
            if key.is_none() && !providers::key_optional(&profile.preset) {
                return Err(providers::auth_error());
            }
            let base_url = providers::api_base_url(&profile.base_url, profile.protocol);
            Ok(TargetEndpoint {
                base_url,
                protocol: profile.protocol,
                preset: profile.preset,
                key,
                model: model_id.clone(),
                model_label: if model_name.is_empty() {
                    model_id.clone()
                } else {
                    model_name.clone()
                },
                provider_id: Some(profile.id),
                local_context: None,
                supports_vision: profile.supports_vision,
            })
        }
    }
}
