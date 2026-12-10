//! Hardware capability detection.
//!
//! Detection is split into raw platform probes ([`HardwareProbes`]) and the
//! deterministic report builder ([`detect_hardware`]). Tests feed fixed probe
//! snapshots; the runtime uses [`SystemProbes`].

use serde::Serialize;

pub mod cpu;
pub mod gpu;

/// Raw CPU snapshot.
#[derive(Debug, Clone, Default)]
pub struct CpuProbe {
    pub name: String,
    pub physical_cores: u32,
    pub logical_cores: u32,
    pub flags: Vec<String>,
}

/// Raw RAM snapshot.
#[derive(Debug, Clone, Copy, Default)]
pub struct RamProbe {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

/// Raw GPU snapshot as reported by a platform API.
#[derive(Debug, Clone, Default)]
pub struct GpuProbe {
    pub name: String,
    pub vendor_id: u16,
    pub device_id: u16,
    pub dedicated_bytes: Option<u64>,
    pub shared_bytes: Option<u64>,
    /// Conservative headroom available to the planner, independent of telemetry.
    pub free_bytes: Option<u64>,
    pub dedicated_used_bytes: Option<u64>,
    pub shared_used_bytes: Option<u64>,
    pub driver_version: Option<String>,
    pub unified: bool,
    pub software: bool,
    pub hardware_id: Option<String>,
}

/// Platform probes. The runtime implementation lives in [`SystemProbes`].
pub trait HardwareProbes {
    fn os(&self) -> String;
    fn arch(&self) -> String;
    fn cpu(&self) -> CpuProbe;
    fn ram(&self) -> RamProbe;
    fn gpus(&self) -> Vec<GpuProbe>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryKind {
    Dedicated,
    Unified,
    Shared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProbeState {
    Verified,
    Partial,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuReport {
    pub id: String,
    pub name: String,
    pub backends: Vec<String>,
    pub memory_kind: MemoryKind,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    pub driver_version: Option<String>,
    pub probe_state: ProbeState,
    pub discrete: bool,
    pub hardware_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareReport {
    pub os: String,
    pub arch: String,
    pub cpu_name: String,
    pub cpu_physical_cores: u32,
    pub cpu_logical_cores: u32,
    pub cpu_flags: Vec<String>,
    pub ram_total_bytes: u64,
    pub ram_available_bytes: u64,
    pub gpus: Vec<GpuReport>,
    pub probed_at_ms: u64,
    pub confidence: Confidence,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceSnapshot {
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub adapters: Vec<AdapterMemory>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterMemory {
    pub id: String,
    pub dedicated_used_bytes: Option<u64>,
    pub dedicated_total_bytes: Option<u64>,
    pub shared_used_bytes: Option<u64>,
    pub shared_total_bytes: Option<u64>,
}

pub fn resource_snapshot() -> ResourceSnapshot {
    let ram = cpu::ram();
    // macOS platform discovery does not expose live adapter memory.
    #[cfg(target_os = "macos")]
    let adapters = Vec::new();
    #[cfg(not(target_os = "macos"))]
    let adapters = gpu::probe_all()
        .into_iter()
        .filter(|gpu| !gpu.software && !gpu.name.trim().is_empty())
        .map(|gpu| AdapterMemory {
            id: adapter_id(&gpu),
            dedicated_used_bytes: gpu.dedicated_used_bytes,
            dedicated_total_bytes: gpu.dedicated_bytes.filter(|bytes| *bytes > 0),
            shared_used_bytes: gpu.shared_used_bytes,
            shared_total_bytes: gpu.shared_bytes.filter(|bytes| *bytes > 0),
        })
        .collect();
    ResourceSnapshot {
        ram_used_bytes: ram.total_bytes.saturating_sub(ram.available_bytes),
        ram_total_bytes: ram.total_bytes,
        adapters,
    }
}

fn adapter_id(gpu: &GpuProbe) -> String {
    gpu.hardware_id
        .clone()
        .unwrap_or_else(|| format!("gpu:{:04x}:{:04x}", gpu.vendor_id, gpu.device_id))
}

/// Builds the report from raw probes. Pure and deterministic.
pub fn detect_hardware(probes: &dyn HardwareProbes) -> HardwareReport {
    let cpu = probes.cpu();
    let ram = probes.ram();

    let mut gpus: Vec<GpuReport> = probes
        .gpus()
        .into_iter()
        .filter(|gpu| !gpu.software && !gpu.name.trim().is_empty())
        .map(|gpu| {
            let memory_kind = if gpu.unified {
                MemoryKind::Unified
            } else if gpu.dedicated_bytes.unwrap_or(0) >= DISCRETE_VRAM_FLOOR {
                MemoryKind::Dedicated
            } else {
                MemoryKind::Shared
            };

            let backends = backends_for(gpu.vendor_id);
            let discrete = memory_kind == MemoryKind::Dedicated;
            let total_bytes = match memory_kind {
                // Unified memory has no separate VRAM bank; the tuner uses RAM.
                MemoryKind::Unified => None,
                MemoryKind::Dedicated => gpu.dedicated_bytes,
                MemoryKind::Shared => gpu.shared_bytes.or(gpu.dedicated_bytes),
            };
            let probe_state = match (memory_kind, total_bytes, gpu.free_bytes) {
                (MemoryKind::Unified, _, _) => ProbeState::Verified,
                (_, Some(_), Some(_)) => ProbeState::Verified,
                (_, Some(_), None) => ProbeState::Partial,
                _ => ProbeState::Unknown,
            };

            GpuReport {
                id: adapter_id(&gpu),
                name: gpu.name,
                backends,
                memory_kind,
                total_bytes,
                free_bytes: gpu.free_bytes,
                driver_version: gpu.driver_version,
                probe_state,
                discrete,
                hardware_id: gpu.hardware_id,
            }
        })
        .collect();

    gpus.sort_by(|a, b| {
        b.discrete
            .cmp(&a.discrete)
            .then_with(|| b.free_bytes.unwrap_or(0).cmp(&a.free_bytes.unwrap_or(0)))
            .then_with(|| b.total_bytes.unwrap_or(0).cmp(&a.total_bytes.unwrap_or(0)))
            .then_with(|| a.name.cmp(&b.name))
    });

    let cpu_known = cpu.physical_cores > 0 && !cpu.flags.is_empty();
    let ram_known = ram.total_bytes > 0;
    let gpu_verified = !gpus.is_empty()
        && gpus
            .iter()
            .any(|gpu| gpu.probe_state == ProbeState::Verified);

    let confidence = if !cpu_known || !ram_known {
        Confidence::Low
    } else if gpu_verified {
        Confidence::High
    } else {
        Confidence::Medium
    };

    HardwareReport {
        os: probes.os(),
        arch: probes.arch(),
        cpu_name: cpu.name,
        cpu_physical_cores: cpu.physical_cores,
        cpu_logical_cores: cpu.logical_cores,
        cpu_flags: cpu.flags,
        ram_total_bytes: ram.total_bytes,
        ram_available_bytes: ram.available_bytes,
        gpus,
        probed_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or(0),
        confidence,
    }
}

/// A GPU needs at least this much dedicated memory to count as discrete.
const DISCRETE_VRAM_FLOOR: u64 = 1 << 30;

fn backends_for(vendor_id: u16) -> Vec<String> {
    match vendor_id {
        0x10de => vec!["cuda".into(), "vulkan".into()],
        0x1002 => vec!["vulkan".into(), "rocm".into()],
        0x8086 => vec!["vulkan".into()],
        0x106b => vec!["metal".into()],
        _ => vec!["vulkan".into()],
    }
}

/// Best usable GPU for a launch plan.
///
/// Discrete devices always win over integrated ones. A preferred backend that
/// no device confirms is ignored rather than guessed.
pub fn select_gpu<'a>(
    report: &'a HardwareReport,
    preferred_backend: Option<&str>,
) -> Option<&'a GpuReport> {
    let preference = preferred_backend
        .map(str::to_ascii_lowercase)
        .filter(|backend| {
            report
                .gpus
                .iter()
                .any(|gpu| gpu.backends.iter().any(|candidate| candidate == backend))
        });

    report.gpus.iter().max_by(|a, b| {
        let rank = |gpu: &GpuReport| {
            let backend = preference
                .as_ref()
                .map(|backend| gpu.backends.iter().any(|candidate| candidate == backend))
                .unwrap_or(true);
            (gpu.discrete, backend, gpu.free_bytes.unwrap_or(0))
        };
        rank(a).cmp(&rank(b))
    })
}

/// Runtime probes backed by OS APIs.
pub struct SystemProbes;

impl HardwareProbes for SystemProbes {
    fn os(&self) -> String {
        std::env::consts::OS.to_string()
    }

    fn arch(&self) -> String {
        std::env::consts::ARCH.to_string()
    }

    fn cpu(&self) -> CpuProbe {
        cpu::probe()
    }

    fn ram(&self) -> RamProbe {
        cpu::ram()
    }

    fn gpus(&self) -> Vec<GpuProbe> {
        gpu::probe_all()
    }
}
