use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    name: &'static str,
    version: &'static str,
    tauri_version: String,
    platform: &'static str,
}

#[tauri::command]
pub fn app_info() -> AppInfo {
    AppInfo {
        name: "Toku",
        version: env!("CARGO_PKG_VERSION"),
        tauri_version: tauri::VERSION.to_string(),
        platform: std::env::consts::OS,
    }
}
