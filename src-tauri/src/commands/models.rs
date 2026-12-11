use std::path::PathBuf;

use tauri::{ipc::Channel, AppHandle, Manager, State};

use super::engine::{current_install, emit_status};
use crate::db::{not_found, Settings};
use crate::download::{self, DownloadProgress, DownloadReq};
use crate::engine::{
    capabilities::probe_engine, manifest, process::LaunchConfig, select_specs, EngineCapabilities,
    EngineInstall, EngineState, EngineStatus,
};
use crate::error::{AppError, AppResult};
use crate::gguf::{self, GgufMetadata};
use crate::hardware::{detect_hardware, HardwareReport, SystemProbes};
use crate::hf::{HfClient, HfSearchResult, ModelFile, RecommendedModel, RepoAssessment};
use crate::models::{import_paths, DeleteReport, LocalModel};
use crate::state::AppState;
use crate::tuner::{plan_launch_params, EngineCaps, LaunchPlan, PlanInput};

#[tauri::command]
pub async fn gguf_inspect(path: PathBuf) -> AppResult<GgufMetadata> {
    tokio::task::spawn_blocking(move || gguf::inspect(&path))
        .await
        .map_err(|error| AppError::internal(error.to_string()))?
}

#[tauri::command]
pub async fn models_import(
    paths: Vec<PathBuf>,
    mmproj_path: Option<PathBuf>,
    state: State<'_, AppState>,
) -> AppResult<Vec<LocalModel>> {
    let _gate = state.engine.install_gate.lock().await;
    let models = tokio::task::spawn_blocking(move || import_paths(&paths, mmproj_path.as_deref()))
        .await
        .map_err(|error| AppError::internal(error.to_string()))??;
    state.db.save_models(models)
}

#[tauri::command]
pub async fn models_scan(
    folder: Option<PathBuf>,
    state: State<'_, AppState>,
) -> AppResult<Vec<LocalModel>> {
    let registered = state.db.models()?;
    tokio::task::spawn_blocking(move || crate::models::scan::scan(folder, registered))
        .await
        .map_err(|error| AppError::internal(error.to_string()))
}

#[tauri::command]
pub async fn models_link(
    paths: Vec<PathBuf>,
    folder: Option<PathBuf>,
    state: State<'_, AppState>,
) -> AppResult<Vec<LocalModel>> {
    let registered = state.db.models()?;
    let found = tokio::task::spawn_blocking(move || crate::models::scan::scan(folder, registered))
        .await
        .map_err(|error| AppError::internal(error.to_string()))?;
    let selected: std::collections::HashSet<_> = paths.into_iter().collect();
    state.db.save_models(
        found
            .into_iter()
            .filter(|model| selected.contains(&model.path))
            .collect(),
    )
}
#[tauri::command]
pub fn models_list(state: State<'_, AppState>) -> AppResult<Vec<LocalModel>> {
    state.db.models()
}

#[tauri::command]
pub async fn models_delete(
    model_id: String,
    delete_files: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<DeleteReport> {
    let gate = state.engine.install_gate.clone().lock_owned().await;
    let model = state.db.model(&model_id)?;
    let status = state.engine.status().await;
    let stopped_engine = status.model_id.as_deref() == Some(&model_id)
        && matches!(status.state, EngineState::Starting | EngineState::Ready);
    if stopped_engine {
        super::engine::stop_current_engine(&app, &state).await?;
    } else if status.model_id.as_deref() == Some(&model_id) && status.state == EngineState::Stopping
    {
        return Err(AppError {
            code: "engine_stop",
            message: "The inference engine is still stopping".into(),
            retryable: true,
        });
    }
    tokio::task::spawn_blocking(move || {
        let _gate = gate;
        let state = app.state::<AppState>();
        let delete = || state.db.delete_model(&model_id, delete_files);
        let mut report = match model.source_repo {
            Some(repo) => state.downloads.without_active(&repo, delete),
            None => delete(),
        }?;
        report.stopped_engine = stopped_engine;
        Ok(report)
    })
    .await
    .map_err(|error| AppError::internal(error.to_string()))?
}

#[tauri::command]
pub async fn hf_search(
    query: String,
    limit: u32,
    state: State<'_, AppState>,
) -> AppResult<Vec<HfSearchResult>> {
    HfClient::from_secrets(&state.secrets)
        .await?
        .search(&query, limit)
        .await
}

#[tauri::command]
pub async fn hf_repo_files(repo: String, state: State<'_, AppState>) -> AppResult<Vec<ModelFile>> {
    HfClient::from_secrets(&state.secrets)
        .await?
        .repo_files(&repo)
        .await
}

#[tauri::command]
pub async fn hf_assess(repo: String, state: State<'_, AppState>) -> AppResult<RepoAssessment> {
    let settings = state.db.load_settings()?;
    let hardware = detect_hardware(&SystemProbes);
    HfClient::from_secrets(&state.secrets)
        .await?
        .assess(&repo, &hardware, &settings)
        .await
}

#[tauri::command]
pub async fn hf_recommended(state: State<'_, AppState>) -> AppResult<Vec<RecommendedModel>> {
    let settings = state.db.load_settings()?;
    let hardware = detect_hardware(&SystemProbes);
    HfClient::from_secrets(&state.secrets)
        .await?
        .recommended(&hardware, &settings)
        .await
}

#[tauri::command]
pub async fn download_model(
    req: DownloadReq,
    on_event: Channel<DownloadProgress>,
    state: State<'_, AppState>,
) -> AppResult<LocalModel> {
    download::download_model(&state, req, |progress| {
        let _ = on_event.send(progress);
    })
    .await
}

#[tauri::command]
pub fn download_pause(download_id: String, state: State<'_, AppState>) -> AppResult<bool> {
    state.downloads.pause(&download_id)
}

#[tauri::command]
pub fn download_cancel(download_id: String, state: State<'_, AppState>) -> AppResult<bool> {
    state.downloads.cancel(&download_id, &state.models_dir)
}

#[tauri::command]
pub async fn model_plan(
    model_id: String,
    requested_ctx: Option<u32>,
    preferred_backend: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<LaunchPlan> {
    let model = state.db.model(&model_id)?;
    let settings = state.db.load_settings()?;
    let planned = prepare_plan(
        &state,
        &model,
        requested_ctx,
        preferred_backend.as_deref(),
        &settings,
    )
    .await?;
    Ok(planned.plan)
}

#[tauri::command]
pub async fn engine_start(
    model_id: String,
    confirm_force: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<EngineStatus> {
    state.engine.ensure_idle().await?;
    let gate = state.engine.install_gate.lock().await;
    state.engine.ensure_idle().await?;
    let model = state.db.model(&model_id)?;
    ensure_model_files(&model)?;
    let settings = state.db.load_settings()?;
    let planned = prepare_plan(&state, &model, None, None, &settings).await?;
    ensure_force_confirmed(planned.plan.force, confirm_force)?;
    let memory_plan = crate::engine::EngineMemoryPlan {
        device_id: planned.plan.device_id.clone(),
        required_vram_bytes: planned.plan.required_vram_bytes,
        required_ram_bytes: planned.plan.required_ram_bytes,
        ctx: planned.plan.ctx,
    };
    let req = LaunchConfig {
        model: model.path,
        memory_plan: Some(memory_plan),
        model_id: Some(model_id),
        args: launch_args(&planned.plan, &planned.caps, planned.device.as_deref()),
        mmproj: model.mmproj_path,
    };
    let launch = state
        .engine
        .begin_launch(&planned.install, req, move |status| {
            emit_status(&app, status)
        })
        .await?;
    drop(gate);
    launch.finish().await
}

fn ensure_force_confirmed(force: bool, confirmation: Option<bool>) -> AppResult<()> {
    if force && confirmation != Some(true) {
        return Err(AppError::new(
            "engine_force_confirmation",
            "The launch exceeds available memory and requires confirmation",
            true,
        ));
    }
    Ok(())
}

fn ensure_model_files(model: &LocalModel) -> AppResult<()> {
    if !model.path.is_file() {
        return Err(not_found("Model file not found".into()));
    }
    if model.split_paths.iter().any(|path| !path.is_file()) {
        return Err(AppError::new(
            "gguf_incomplete",
            "A model shard is missing",
            true,
        ));
    }
    if model
        .mmproj_path
        .as_ref()
        .is_some_and(|path| !path.is_file())
    {
        return Err(AppError::new(
            "model_projector_missing",
            "The model projector file is missing",
            true,
        ));
    }
    Ok(())
}

struct PlannedLaunch {
    install: EngineInstall,
    plan: LaunchPlan,
    caps: EngineCapabilities,
    device: Option<String>,
}

async fn prepare_plan(
    state: &AppState,
    model: &LocalModel,
    requested_ctx: Option<u32>,
    preferred_backend: Option<&str>,
    settings: &Settings,
) -> AppResult<PlannedLaunch> {
    let preferred = preferred_backend
        .or(settings.preferred_backend.as_deref())
        .map(str::to_ascii_lowercase);
    let mut hardware = detect_hardware(&SystemProbes);
    let install = choose_install(state, &hardware, preferred.as_deref()).await?;
    let backend = install.backend.as_str();
    hardware.gpus.retain(|gpu| {
        backend != "cpu" && gpu.backends.iter().any(|candidate| candidate == backend)
    });
    if preferred.as_deref() == Some("cpu") {
        hardware.gpus.clear();
    }
    let driver = hardware
        .gpus
        .iter()
        .find_map(|gpu| gpu.driver_version.as_deref());
    let capabilities = probe_engine(&install, driver).await?;
    let metadata = &model.metadata;
    let caps = tuner_caps(&capabilities, metadata.head_dim);
    let input = PlanInput {
        model_id: model.id.clone(),
        architecture: metadata.architecture.clone(),
        block_count: metadata.block_count,
        head_count: metadata.head_count,
        head_count_kv: metadata.head_count_kv,
        embedding_length: metadata.embedding_length,
        head_dim: metadata.head_dim,
        context_length: metadata.context_length.unwrap_or(4096),
        expert_count: metadata.expert_count,
        expert_used_count: metadata.expert_used_count,
        weight_bytes: model.size_bytes,
        requested_ctx: requested_ctx.or(settings.ctx_limit),
        preferred_backend: Some(backend.into()),
    };
    let plan = plan_launch_params(&input, &hardware, &caps)?;
    let device = engine_device(&capabilities, &hardware, &plan);
    Ok(PlannedLaunch {
        install,
        plan,
        caps: capabilities,
        device,
    })
}

fn tuner_caps(capabilities: &EngineCapabilities, head_dim: Option<u32>) -> EngineCaps {
    let mut caps = capabilities.to_tuner();
    // Both quantized cache types use 32-element blocks. The CLI can expose
    // these types even when a particular model's attention heads cannot use them.
    let quantized_cache = caps.flash_attn && head_dim.is_some_and(|dim| dim != 0 && dim % 32 == 0);
    caps.kv_q8_0 &= quantized_cache;
    caps.kv_q4_0 &= quantized_cache;
    caps
}

async fn choose_install(
    state: &AppState,
    hardware: &HardwareReport,
    preferred: Option<&str>,
) -> AppResult<EngineInstall> {
    let current = current_install(state).await;
    if let Some(preferred) = preferred {
        if current
            .as_ref()
            .is_ok_and(|install| install.backend.as_str() == preferred)
        {
            return current;
        }
        let manifest = manifest()?;
        let mut specs = select_specs(&manifest, hardware);
        specs.sort_by_key(|spec| !spec.recommended);
        for view in specs
            .iter()
            .filter(|spec| spec.backend.as_str() == preferred)
        {
            if let Some(spec) = manifest.find(&view.id) {
                if let Some(install) = state.engine_store.installed(&manifest, spec)? {
                    return Ok(install);
                }
            }
        }
    }
    current
}

fn engine_device(
    caps: &EngineCapabilities,
    hardware: &HardwareReport,
    plan: &LaunchPlan,
) -> Option<String> {
    let selected = hardware
        .gpus
        .iter()
        .find(|gpu| Some(&gpu.id) == plan.device_id.as_ref())?;
    let devices = caps
        .devices
        .iter()
        .filter_map(|line| {
            let (id, description) = line.split_once(": ")?;
            // The probe includes diagnostic lines as well as `NAME: GPU (memory)`.
            if id.contains(char::is_whitespace) || !description.contains(" MiB") {
                return None;
            }
            Some((
                id,
                description
                    .rsplit_once(" (")
                    .map_or(description, |(name, _)| name),
            ))
        })
        .collect::<Vec<_>>();
    if let [(id, _)] = devices.as_slice() {
        return Some((*id).into());
    }
    let mut matches = devices
        .into_iter()
        .filter(|(_, description)| description.eq_ignore_ascii_case(&selected.name));
    let (id, _) = matches.next()?;
    matches.next().is_none().then(|| id.into())
}

fn launch_args(plan: &LaunchPlan, caps: &EngineCapabilities, device: Option<&str>) -> Vec<String> {
    let mut cli = plan.clone();
    cli.device_id = device.map(str::to_owned);
    let mut args = cli.to_args(&caps.to_tuner());
    if let Some(index) = args.iter().position(|arg| arg == "-fa") {
        args.insert(index + 1, "on".into());
    }
    if plan.n_gpu_layers == 0 && caps.fit {
        args.extend(["-fit".into(), "off".into()]);
    }
    if caps.jinja {
        args.push("--jinja".into());
    }
    if caps.reasoning_format {
        args.extend(["--reasoning-format".into(), "deepseek".into()]);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capabilities() -> EngineCapabilities {
        EngineCapabilities {
            version: "b13077".into(),
            n_cpu_moe: true,
            flash_attn: true,
            kv_q8_0: true,
            kv_q4_0: true,
            fit: true,
            jinja: true,
            reasoning_format: true,
            list_devices: true,
            devices: Vec::new(),
            help_len: 0,
        }
    }

    #[test]
    fn disables_quantized_cache_when_attention_head_is_smaller_than_a_block() {
        let capabilities = capabilities();
        let incompatible = tuner_caps(&capabilities, Some(8));
        assert!(!incompatible.kv_q8_0 && !incompatible.kv_q4_0);
        let compatible = tuner_caps(&capabilities, Some(128));
        assert!(compatible.kv_q8_0 && compatible.kv_q4_0);
    }

    #[test]
    fn planned_arguments_use_engine_device_and_flash_attention_value() {
        let mut caps = capabilities();
        let plan = LaunchPlan {
            plan_id: "test".into(),
            model_id: "model".into(),
            backend: "cuda".into(),
            device_id: Some("gpu:10de:1234".into()),
            n_gpu_layers: 16,
            n_cpu_moe: Some(3),
            flash_attn: true,
            kv_type_k: "q8_0".into(),
            kv_type_v: "q8_0".into(),
            ctx: 8192,
            batch: 256,
            u_batch: 128,
            parallel: 1,
            threads: 8,
            weight_bytes: 4096,
            kv_bytes: 256,
            required_ram_bytes: 256,
            required_vram_bytes: 4096,
            provisional: false,
            force: false,
            warning: None,
            reasons: Vec::new(),
            speed_range: None,
        };
        let args = launch_args(&plan, &caps, Some("CUDA0"));
        assert!(args.windows(2).any(|pair| pair == ["-dev", "CUDA0"]));
        assert!(args.windows(2).any(|pair| pair == ["-fa", "on"]));
        assert!(args.windows(2).any(|pair| pair == ["-ncmoe", "3"]));
        assert!(args.windows(2).any(|pair| pair == ["-c", "8192"]));
        assert!(!args.iter().any(|arg| arg == "gpu:10de:1234"));
        assert!(args.iter().any(|arg| arg == "--jinja"));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["--reasoning-format", "deepseek"]));

        caps.jinja = false;
        caps.reasoning_format = false;
        let args = launch_args(&plan, &caps, None);
        assert!(!args
            .iter()
            .any(|arg| arg == "--jinja" || arg == "--reasoning-format"));
    }
}

#[cfg(test)]
mod force_tests {
    use super::*;

    #[test]
    fn only_explicit_confirmation_can_launch_a_force_plan() {
        assert!(ensure_force_confirmed(false, None).is_ok());
        for confirmation in [None, Some(false)] {
            assert_eq!(
                ensure_force_confirmed(true, confirmation).unwrap_err().code,
                "engine_force_confirmation"
            );
        }
        assert!(ensure_force_confirmed(true, Some(true)).is_ok());
    }
}
