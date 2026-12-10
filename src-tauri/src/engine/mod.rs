//! Engine manager: pinned `llama-server` builds, verified installs and the
//! process supervisor.
//!
//! The manifest is pinned in `engine-manifest.json`; nothing is fetched from
//! GitHub at runtime except the pinned asset URLs.

use serde::{Deserialize, Serialize};

pub mod capabilities;
pub mod install;
pub mod process;
pub use process::EngineRuntime;

use crate::error::{AppError, AppResult};
use crate::hardware::HardwareReport;

pub fn manifest() -> AppResult<Manifest> {
    serde_json::from_str(include_str!("../../engine-manifest.json"))
        .map_err(|error| AppError::internal(format!("Invalid engine manifest: {error}")))
}

fn engine_error(code: &'static str, message: impl ToString, retryable: bool) -> AppError {
    AppError {
        code,
        message: message.to_string(),
        retryable,
    }
}

fn now_ms() -> u64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .map_or(0, |time| time.as_millis() as u64)
}

pub fn select_specs(manifest: &Manifest, hw: &HardwareReport) -> Vec<EngineSpecView> {
    let mut specs: Vec<_> = manifest
        .engines
        .iter()
        .filter(|spec| spec.platform == hw.os && spec.arch == hw.arch)
        .collect();
    specs.sort_by_key(|spec| spec.priority);
    let recommended = [Backend::Metal, Backend::Cuda, Backend::Vulkan, Backend::Cpu]
        .into_iter()
        .find_map(|backend| {
            specs.iter().position(|spec| {
                spec.backend == backend
                    && match backend {
                        Backend::Metal => hw.os == "macos",
                        Backend::Cuda | Backend::Vulkan => hw.gpus.iter().any(|gpu| {
                            gpu.backends
                                .iter()
                                .any(|candidate| candidate == backend.as_str())
                                && (backend != Backend::Cuda
                                    || match (&gpu.driver_version, &spec.min_driver) {
                                        (Some(actual), Some(minimum)) => {
                                            driver_meets_minimum(actual, minimum)
                                        }
                                        _ => true,
                                    })
                        }),
                        Backend::Cpu => true,
                        _ => false,
                    }
            })
        });
    specs
        .into_iter()
        .enumerate()
        .map(|(index, spec)| EngineSpecView {
            id: spec.id.clone(),
            backend: spec.backend,
            priority: spec.priority,
            min_driver: spec.min_driver.clone(),
            size_bytes: spec.assets.iter().map(|asset| asset.size).sum(),
            installed: false,
            recommended: recommended == Some(index),
            executable: spec.executable.clone(),
        })
        .collect()
}

fn driver_meets_minimum(actual: &str, minimum: &str) -> bool {
    fn parts(version: &str) -> Option<Vec<u32>> {
        let mut parts: Vec<u32> = version
            .trim()
            .split('.')
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?;
        while parts.last() == Some(&0) {
            parts.pop();
        }
        Some(parts)
    }

    match (parts(actual), parts(minimum)) {
        (Some(actual), Some(minimum)) => actual >= minimum,
        _ => false,
    }
}

/// Inference backend a build was compiled for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    Cuda,
    Vulkan,
    Cpu,
    Metal,
    Rocm,
    Sycl,
}

impl Backend {
    pub fn as_str(self) -> &'static str {
        match self {
            Backend::Cuda => "cuda",
            Backend::Vulkan => "vulkan",
            Backend::Cpu => "cpu",
            Backend::Metal => "metal",
            Backend::Rocm => "rocm",
            Backend::Sycl => "sycl",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind {
    /// The llama-server build itself.
    Engine,
    /// A dependency archive (CUDA runtime) extracted next to the build.
    Runtime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetSpec {
    pub name: String,
    pub kind: AssetKind,
    pub size: u64,
    /// Lowercase hex SHA256 of the GitHub release asset.
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSpec {
    pub id: String,
    pub platform: String,
    pub arch: String,
    pub backend: Backend,
    pub min_driver: Option<String>,
    pub priority: u8,
    pub assets: Vec<AssetSpec>,
    pub executable: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub tag: String,
    pub version: String,
    pub release_url: String,
    pub published_at: String,
    pub executable: String,
    pub engines: Vec<EngineSpec>,
}

impl Manifest {
    pub fn find(&self, spec_id: &str) -> Option<&EngineSpec> {
        self.engines.iter().find(|spec| spec.id == spec_id)
    }
}

/// A spec as offered to the frontend.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSpecView {
    pub id: String,
    pub backend: Backend,
    pub priority: u8,
    pub min_driver: Option<String>,
    pub size_bytes: u64,
    pub installed: bool,
    pub recommended: bool,
    pub executable: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInstall {
    pub spec_id: String,
    pub backend: Backend,
    pub path: String,
    pub executable: String,
    pub version: String,
    pub installed_at_ms: u64,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EngineState {
    NotInstalled,
    Installed,
    Starting,
    Ready,
    Stopping,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineMemoryPlan {
    pub device_id: Option<String>,
    pub required_vram_bytes: u64,
    pub required_ram_bytes: u64,
    pub ctx: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    pub state: EngineState,
    pub backend: Option<Backend>,
    pub spec_id: Option<String>,
    pub install_path: Option<String>,
    pub version: Option<String>,
    pub port: Option<u16>,
    pub model_id: Option<String>,
    pub run_id: Option<String>,
    pub error: Option<String>,
    pub started_at_ms: Option<u64>,
    pub memory_plan: Option<EngineMemoryPlan>,
}

impl Default for EngineStatus {
    fn default() -> Self {
        Self {
            state: EngineState::NotInstalled,
            backend: None,
            spec_id: None,
            install_path: None,
            version: None,
            port: None,
            model_id: None,
            run_id: None,
            error: None,
            started_at_ms: None,
            memory_plan: None,
        }
    }
}

impl EngineStatus {
    pub fn installed(install: &EngineInstall) -> Self {
        Self {
            state: EngineState::Installed,
            backend: Some(install.backend),
            spec_id: Some(install.spec_id.clone()),
            install_path: Some(install.path.clone()),
            version: Some(install.version.clone()),
            ..Self::default()
        }
    }
}

/// Capabilities parsed from `--help` / `--version` of an installed build.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineCapabilities {
    pub version: String,
    pub n_cpu_moe: bool,
    pub flash_attn: bool,
    pub kv_q8_0: bool,
    pub kv_q4_0: bool,
    pub fit: bool,
    pub jinja: bool,
    #[serde(default)]
    pub reasoning_format: bool,
    pub list_devices: bool,
    pub devices: Vec<String>,
    pub help_len: usize,
}

impl EngineCapabilities {
    /// Map to the tuner's capability switches.
    pub fn to_tuner(&self) -> crate::tuner::EngineCaps {
        crate::tuner::EngineCaps {
            n_cpu_moe: self.n_cpu_moe,
            flash_attn: self.flash_attn,
            kv_q8_0: self.kv_q8_0,
            kv_q4_0: self.kv_q4_0,
            fit: self.fit,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InstallPhase {
    Resolve,
    Download,
    Verify,
    Extract,
    Activate,
    Done,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProgress {
    pub phase: InstallPhase,
    pub asset: Option<String>,
    pub received: u64,
    pub total: u64,
    pub percent: f32,
    pub message: Option<String>,
}

/// Request for the Phase 3 smoke launch. The Phase 5 orchestrator will build
/// the argument list from the tuner instead of these fields.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineLaunchReq {
    pub model_path: String,
    pub ctx: Option<u32>,
    pub n_gpu_layers: Option<i32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::{detect_hardware, CpuProbe, GpuProbe, HardwareProbes, RamProbe};

    struct Nvidia(Option<&'static str>);

    impl HardwareProbes for Nvidia {
        fn os(&self) -> String {
            "windows".into()
        }
        fn arch(&self) -> String {
            "x86_64".into()
        }
        fn cpu(&self) -> CpuProbe {
            CpuProbe::default()
        }
        fn ram(&self) -> RamProbe {
            RamProbe::default()
        }
        fn gpus(&self) -> Vec<GpuProbe> {
            vec![GpuProbe {
                name: "NVIDIA".into(),
                vendor_id: 0x10de,
                driver_version: self.0.map(str::to_owned),
                ..GpuProbe::default()
            }]
        }
    }

    #[test]
    fn cuda_recommendation_respects_the_driver() {
        let manifest = manifest().unwrap();
        for (driver, expected) in [
            (None, "win-x64-cuda-13.5"),
            (Some("560.10"), "win-x64-cuda-12.4"),
            (Some("550.9"), "win-x64-vulkan"),
        ] {
            let specs = select_specs(&manifest, &detect_hardware(&Nvidia(driver)));
            assert_eq!(specs.len(), 4);
            assert_eq!(
                specs
                    .iter()
                    .filter(|spec| spec.recommended)
                    .map(|spec| spec.id.as_str())
                    .collect::<Vec<_>>(),
                [expected]
            );
        }
    }
}
