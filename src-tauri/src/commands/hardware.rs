use crate::error::AppError;
use crate::hardware::{HardwareReport, SystemProbes};

#[tauri::command]
pub async fn detect_hardware() -> Result<HardwareReport, AppError> {
    Ok(crate::hardware::detect_hardware(&SystemProbes))
}

#[tauri::command]
pub async fn resource_snapshot() -> Result<crate::hardware::ResourceSnapshot, AppError> {
    tokio::task::spawn_blocking(crate::hardware::resource_snapshot)
        .await
        .map_err(|error| AppError::internal(error.to_string()))
}
