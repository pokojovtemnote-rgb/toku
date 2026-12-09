use tauri::{AppHandle, State};

use super::providers::with_state;
use crate::db::Settings;
use crate::error::AppError;
use crate::state::AppState;

#[tauri::command]
pub fn settings_get(state: State<'_, AppState>) -> Result<Settings, AppError> {
    state.db.load_settings()
}

#[tauri::command]
pub async fn settings_set(app: AppHandle, settings: Settings) -> Result<Settings, AppError> {
    with_state(app, move |state| {
        state.db.migrate_hf_token(state.secrets.as_ref())?;
        state.db.save_settings(settings)
    })
    .await
}
