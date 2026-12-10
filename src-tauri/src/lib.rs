mod chat;
mod commands;
mod db;
mod download;
pub mod engine;
pub mod error;
pub mod gguf;
pub mod hardware;
mod hf;
pub mod models;
mod providers;
mod secrets;
mod skills;
mod state;
#[cfg(test)]
mod tool_tests;
mod tools;
pub mod tuner;

use tauri::Manager;

use state::AppState;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir_override = std::env::var_os("TOKU_DATA_DIR").map(std::path::PathBuf::from);
            let data_dir = match &data_dir_override {
                Some(value) => value.clone(),
                None => app
                    .path()
                    .app_data_dir()
                    .map_err(|error| format!("app data dir is unavailable: {error}"))?,
            };
            std::fs::create_dir_all(&data_dir)?;
            skills::set_data_dir(data_dir.clone());
            skills::sync_builtins(&data_dir)?;

            let db = db::Db::open(&data_dir.join("toku.db"))?;
            let isolated_path = data_dir_override.map(std::fs::canonicalize).transpose()?;
            let secrets = std::sync::Arc::new(secrets::Keyring::new(isolated_path.as_deref()));
            if let Err(error) = db.migrate_hf_token(secrets.as_ref()) {
                // The legacy value is retained for another startup if the vault is locked.
                if error.code != "keyring_unavailable" {
                    return Err(error.into());
                }
            }
            app.manage(AppState {
                db,
                engine: engine::EngineRuntime::default(),
                models_dir: data_dir.join("models"),
                downloads: download::Downloads::default(),
                engine_store: engine::install::EngineStore::new(data_dir),
                secrets,
                chat: chat::ChatRuntime::default(),
                tools: tools::ToolState::default(),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app::app_info,
            commands::engine::engine_specs,
            commands::engine::engine_status,
            commands::engine::engine_install,
            commands::engine::engine_capabilities,
            commands::engine::engine_launch,
            commands::engine::engine_stop,
            commands::hardware::detect_hardware,
            commands::hardware::resource_snapshot,
            commands::models::gguf_inspect,
            commands::models::models_import,
            commands::models::models_list,
            commands::models::models_delete,
            commands::models::hf_search,
            commands::models::hf_repo_files,
            commands::models::hf_assess,
            commands::models::hf_recommended,
            commands::models::download_model,
            commands::models::download_pause,
            commands::models::download_cancel,
            commands::models::model_plan,
            commands::models::engine_start,
            commands::settings::settings_get,
            commands::settings::settings_set,
            commands::providers::hf_token_status,
            commands::providers::hf_token_set,
            commands::providers::provider_presets,
            commands::providers::providers_list,
            commands::providers::provider_save,
            commands::providers::provider_delete,
            commands::providers::provider_test,
            commands::chat::chats_list,
            commands::chat::chat_get,
            commands::chat::chat_rename,
            commands::chat::chat_delete,
            commands::chat::chat_edit_message,
            commands::chat::chat_stream,
            commands::chat::chat_abort,
            commands::tools::workspace_get,
            commands::tools::workspace_set,
            commands::tools::fs_rollback_edit,
            commands::tools::chat_tool_respond,
            commands::tools::web_search_settings_get,
            commands::tools::web_search_settings_set,
            commands::tools::mcp_list,
            commands::tools::mcp_save,
            commands::tools::mcp_delete,
            commands::skills::skills_list,
            commands::skills::skills_save,
            commands::skills::skills_delete,
            commands::skills::skills_set_enabled,
            commands::skills::skills_import,
        ])
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                if let Some(state) = window.try_state::<AppState>() {
                    state.chat.close_window(window.label());
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building Toku")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(state) = app.try_state::<AppState>() {
                    tauri::async_runtime::block_on(async {
                        tokio::join!(state.engine.shutdown(), state.chat.shutdown());
                    });
                }
            }
        });
}
