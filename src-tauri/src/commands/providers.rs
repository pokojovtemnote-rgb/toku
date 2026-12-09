use tauri::{AppHandle, Manager};

use crate::error::{AppError, AppResult};
use crate::providers::{
    self, ProviderPreset, ProviderProfile, ProviderSaveReq, ProviderTestReq, ProviderTestResult,
};
use crate::state::AppState;

#[tauri::command]
pub fn provider_presets() -> Vec<ProviderPreset> {
    providers::PRESETS.to_vec()
}

#[tauri::command]
pub async fn providers_list(app: AppHandle) -> AppResult<Vec<ProviderProfile>> {
    with_state(app, |state| state.db.providers(state.secrets.as_ref())).await
}

#[tauri::command]
pub async fn provider_save(req: ProviderSaveReq, app: AppHandle) -> AppResult<ProviderProfile> {
    with_state(app, move |state| {
        state.db.save_provider(state.secrets.as_ref(), req)
    })
    .await
}

#[tauri::command]
pub async fn provider_delete(id: String, app: AppHandle) -> AppResult<()> {
    with_state(app, move |state| {
        state.db.delete_provider(state.secrets.as_ref(), &id)
    })
    .await
}

#[tauri::command]
pub async fn provider_test(req: ProviderTestReq, app: AppHandle) -> AppResult<ProviderTestResult> {
    providers::preset(&req.preset)?;
    let key = match (&req.api_key, &req.provider_id) {
        (Some(key), _) => Some(key.clone()),
        (None, Some(id)) => {
            let id = id.clone();
            with_state(app, move |state| {
                state
                    .db
                    .provider_credentials(state.secrets.as_ref(), &id)
                    .map(|(_, key)| key)
            })
            .await?
        }
        (None, None) => None,
    };
    providers::test(req, key).await
}

#[tauri::command]
pub async fn hf_token_status(app: AppHandle) -> AppResult<bool> {
    with_state(app, |state| state.secrets.has_hf_token()).await
}

#[tauri::command]
pub async fn hf_token_set(token: Option<String>, app: AppHandle) -> AppResult<bool> {
    with_state(app, move |state| {
        state
            .db
            .set_hf_token(state.secrets.as_ref(), token.as_deref())
    })
    .await
}

pub(super) fn background_error() -> AppError {
    AppError::internal("The background operation did not complete")
}

pub(super) async fn with_state<T: Send + 'static>(
    app: AppHandle,
    action: impl FnOnce(&AppState) -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    tokio::task::spawn_blocking(move || action(&app.state::<AppState>()))
        .await
        .map_err(|_| background_error())?
}
