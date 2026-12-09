use tauri::{ipc::Channel, AppHandle, Emitter, State};

use crate::engine::{
    capabilities::probe_engine, install::install_engine, manifest, select_specs,
    EngineCapabilities, EngineInstall, EngineLaunchReq, EngineSpecView, EngineState, EngineStatus,
    InstallProgress,
};
use crate::error::{AppError, AppResult};
use crate::hardware::{detect_hardware, SystemProbes};
use crate::state::AppState;

const STATUS_EVENT: &str = "engine://status";

#[tauri::command]
pub async fn engine_specs(
    state: State<'_, AppState>,
    _app: AppHandle,
) -> AppResult<Vec<EngineSpecView>> {
    let manifest = manifest()?;
    let mut specs = select_specs(&manifest, &detect_hardware(&SystemProbes));
    for view in &mut specs {
        if let Some(spec) = manifest.find(&view.id) {
            view.installed = state.engine_store.installed(&manifest, spec)?.is_some();
        }
    }
    Ok(specs)
}

#[tauri::command]
pub async fn engine_status(state: State<'_, AppState>) -> AppResult<EngineStatus> {
    current_status(&state).await
}

#[tauri::command]
pub async fn engine_install(
    spec_id: String,
    on_event: Channel<InstallProgress>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<EngineInstall> {
    let manifest = manifest()?;
    let spec = manifest
        .find(&spec_id)
        .filter(|spec| spec.platform == std::env::consts::OS && spec.arch == std::env::consts::ARCH)
        .ok_or_else(|| AppError {
            code: "engine_install",
            message: format!("Engine spec {spec_id} is unavailable on this platform"),
            retryable: false,
        })?;
    let _gate = state.engine.install_gate.lock().await;
    let status = current_status(&state).await?;
    if matches!(
        status.state,
        EngineState::Starting | EngineState::Ready | EngineState::Stopping
    ) {
        return Err(AppError {
            code: "engine_install",
            message: "Stop the active engine before installing a build".into(),
            retryable: true,
        });
    }
    emit_status(&app, status);
    let result = install_engine(spec, &state.engine_store, |progress| {
        let _ = on_event.send(progress);
    })
    .await;
    let status = match &result {
        Ok(install) => state.engine.record_install(install).await,
        Err(_) => state.engine.status().await,
    };
    emit_status(&app, status);
    result
}

#[tauri::command]
pub async fn engine_capabilities(state: State<'_, AppState>) -> AppResult<EngineCapabilities> {
    let install = current_install(&state).await?;
    let hardware = detect_hardware(&SystemProbes);
    let driver = hardware
        .gpus
        .iter()
        .filter(|gpu| {
            gpu.backends
                .iter()
                .any(|backend| backend == install.backend.as_str())
        })
        .find_map(|gpu| gpu.driver_version.as_deref());
    probe_engine(&install, driver).await
}

#[tauri::command]
pub async fn engine_launch(
    req: EngineLaunchReq,
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<EngineStatus> {
    let gate = state.engine.install_gate.lock().await;
    let install = current_install(&state).await?;
    let launch = state
        .engine
        .begin_legacy_launch(&install, &req, move |status| emit_status(&app, status))
        .await?;
    drop(gate);
    launch.finish().await
}

#[tauri::command]
pub async fn engine_stop(app: AppHandle, state: State<'_, AppState>) -> AppResult<EngineStatus> {
    let _gate = state.engine.install_gate.lock().await;
    stop_current_engine(&app, &state).await
}

pub(super) async fn stop_current_engine(
    app: &AppHandle,
    state: &AppState,
) -> AppResult<EngineStatus> {
    let run_id = state.engine.status().await.run_id.ok_or_else(|| AppError {
        code: "engine_stop",
        message: "Engine is not running".into(),
        retryable: false,
    })?;
    state
        .engine
        .stop_with_status(&run_id, |status| emit_status(app, status))
        .await
}

pub(super) fn emit_status(app: &AppHandle, status: EngineStatus) {
    let _ = app.emit(STATUS_EVENT, status);
}

async fn current_status(state: &AppState) -> AppResult<EngineStatus> {
    let status = state.engine.status().await;
    if status.state != EngineState::NotInstalled {
        return Ok(status);
    }
    let manifest = manifest()?;
    let mut specs = select_specs(&manifest, &detect_hardware(&SystemProbes));
    specs.sort_by_key(|spec| !spec.recommended);
    for view in specs {
        if let Some(spec) = manifest.find(&view.id) {
            if let Some(install) = state.engine_store.installed(&manifest, spec)? {
                return Ok(state.engine.restore_install(&install).await);
            }
        }
    }
    Ok(state.engine.status().await)
}

pub(super) async fn current_install(state: &AppState) -> AppResult<EngineInstall> {
    let status = current_status(state).await?;
    let manifest = manifest()?;
    if let Some(spec) = status.spec_id.as_deref().and_then(|id| manifest.find(id)) {
        if let Some(install) = state.engine_store.installed(&manifest, spec)? {
            return Ok(install);
        }
    }
    Err(AppError {
        code: "engine_not_installed",
        message: "No engine build is installed".into(),
        retryable: false,
    })
}
