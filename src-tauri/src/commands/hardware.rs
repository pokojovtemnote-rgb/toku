use crate::error::AppError;
use crate::hardware::{HardwareReport, SystemProbes};

#[tauri::command]
pub async fn detect_hardware() -> Result<HardwareReport, AppError> {
    Ok(crate::hardware::detect_hardware(&SystemProbes))
}
