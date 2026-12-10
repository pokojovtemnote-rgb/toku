//! Launch-profile planner. Pure functions over detected hardware and model
//! metadata, so the same inputs always produce the same plan.

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::hardware::{HardwareReport, MemoryKind};
use crate::tuner::memory::ram_budget;

pub mod forecast;
pub mod memory;

pub use forecast::{forecast, ForecastInput, SpeedRange};
pub use memory::KvType;

#[derive(Debug, Clone)]
pub struct PlanInput {
    pub model_id: String,
    pub architecture: String,
    pub block_count: u32,
    pub head_count: u32,
    pub head_count_kv: u32,
    pub embedding_length: u32,
    pub head_dim: Option<u32>,
    pub context_length: u32,
    pub expert_count: u32,
    pub expert_used_count: u32,
    pub weight_bytes: u64,
    pub requested_ctx: Option<u32>,
    pub preferred_backend: Option<String>,
}

impl PlanInput {
    pub fn is_moe(&self) -> bool {
        self.expert_count > 1 && self.expert_used_count > 0
    }
}

#[derive(Debug, Clone)]
pub struct EngineCaps {
    pub n_cpu_moe: bool,
    pub flash_attn: bool,
    pub kv_q8_0: bool,
    pub kv_q4_0: bool,
    pub fit: bool,
}

impl Default for EngineCaps {
    fn default() -> Self {
        Self {
            n_cpu_moe: true,
            flash_attn: true,
            kv_q8_0: true,
            kv_q4_0: true,
            fit: true,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "code",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PlanReason {
    ContextReduced { requested: u32, actual: u32 },
    MemoryTight,
    MoeUnsupported,
    GpuUnavailable,
    LayersOffloaded { gpu_layers: u32, total_layers: u32 },
    MoeOffloaded { cpu_layers: u32 },
    CpuProfile,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchPlan {
    pub plan_id: String,
    pub model_id: String,
    pub backend: String,
    pub device_id: Option<String>,
    pub n_gpu_layers: u32,
    pub n_cpu_moe: Option<u32>,
    pub flash_attn: bool,
    pub kv_type_k: String,
    pub kv_type_v: String,
    pub ctx: u32,
    pub batch: u32,
    pub u_batch: u32,
    pub parallel: u32,
    pub threads: u32,
    pub weight_bytes: u64,
    pub kv_bytes: u64,
    pub required_ram_bytes: u64,
    pub required_vram_bytes: u64,
    pub provisional: bool,
    /// True when the plan only fits the machine's total memory, not the free
    /// snapshot. The UI should ask before launching.
    pub force: bool,
    /// Machine-readable warning code (currently `memory_tight`).
    pub warning: Option<String>,
    pub reasons: Vec<PlanReason>,
    pub speed_range: Option<SpeedRange>,
}

impl LaunchPlan {
    /// llama-server arguments for this plan. Only flags the engine confirms.
    pub fn to_args(&self, caps: &EngineCaps) -> Vec<String> {
        let mut args = vec![
            "-ngl".to_string(),
            self.n_gpu_layers.to_string(),
            "-c".to_string(),
            self.ctx.to_string(),
            "-b".to_string(),
            self.batch.to_string(),
            "-ub".to_string(),
            self.u_batch.to_string(),
            "-np".to_string(),
            self.parallel.to_string(),
            "-t".to_string(),
            self.threads.to_string(),
        ];
        if let Some(n_cpu_moe) = self.n_cpu_moe {
            args.push("-ncmoe".to_string());
            args.push(n_cpu_moe.to_string());
        }
        if self.flash_attn && caps.flash_attn {
            args.push("-fa".to_string());
        }
        if self.kv_type_k != "f16" {
            args.push("-ctk".to_string());
            args.push(self.kv_type_k.clone());
            args.push("-ctv".to_string());
            args.push(self.kv_type_v.clone());
        }
        if let Some(device) = &self.device_id {
            args.push("-dev".to_string());
            args.push(device.clone());
        }
        if self.n_gpu_layers > 0 && caps.fit {
            args.push("-fit".to_string());
            args.push("off".to_string());
        }
        args
    }
}

pub fn plan_launch_params(
    input: &PlanInput,
    hw: &HardwareReport,
    caps: &EngineCaps,
) -> AppResult<LaunchPlan> {
    validate(input)?;

    let ram = ram_budget(hw);
    let cpu = || cpu_plan(input, hw, ram, Vec::new());
    let Some(gpu) = crate::hardware::select_gpu(hw, input.preferred_backend.as_deref()) else {
        return cpu();
    };
    let budget = memory::gpu_budget(hw, gpu);
    let total_budget = memory::total_gpu_budget(hw, gpu);
    let backend = backend_for(gpu, input.preferred_backend.as_deref());
    let vram_total = gpu.total_bytes.unwrap_or(hw.ram_total_bytes);
    let (base_ctx, batch, u_batch) = profile(vram_total);
    let requested = input.requested_ctx.unwrap_or(base_ctx);
    let ctx_limit = requested.min(base_ctx).min(input.context_length).max(128);
    let kv_type = if caps.kv_q8_0 && (vram_total < 16 * memory::GIB || budget < 16 * memory::GIB) {
        KvType::Q8_0
    } else {
        KvType::F16
    };
    let workspace = memory::workspace_bytes(u_batch);
    let shared = gpu.memory_kind != MemoryKind::Dedicated;
    let cpu_fallback = cpu_plan(input, hw, ram, vec![PlanReason::GpuUnavailable]);

    for (force, available_gpu, available_ram) in [
        (false, budget, ram),
        (true, total_budget, memory::total_ram_budget(hw)),
    ] {
        if force && cpu_fallback.as_ref().is_ok_and(|plan| !plan.force) {
            return cpu_fallback;
        }
        let mut ctx = ctx_limit;
        let min_ctx = ctx.min(512);
        loop {
            let kv = memory::kv_bytes(input, ctx, kv_type);
            let mut reasons = Vec::new();
            if let Some((n_gpu_layers, n_cpu_moe, vram_need, ram_need)) = candidate_for(
                input,
                input.block_count,
                available_gpu,
                available_ram,
                kv,
                workspace,
                caps,
                shared,
                force,
                &mut reasons,
            ) {
                if requested > ctx {
                    reasons.push(PlanReason::ContextReduced {
                        requested,
                        actual: ctx,
                    });
                }
                if force {
                    reasons.push(PlanReason::MemoryTight);
                }
                if input.is_moe() && !caps.n_cpu_moe {
                    reasons.push(PlanReason::MoeUnsupported);
                }
                return Ok(LaunchPlan {
                    plan_id: format!("{}-{backend}-{ctx}", input.model_id),
                    model_id: input.model_id.clone(),
                    backend,
                    device_id: Some(gpu.id.clone()),
                    n_gpu_layers,
                    n_cpu_moe,
                    flash_attn: caps.flash_attn,
                    kv_type_k: kv_type.as_str().into(),
                    kv_type_v: kv_type.as_str().into(),
                    ctx,
                    batch,
                    u_batch,
                    parallel: 1,
                    threads: hw.cpu_physical_cores.max(1),
                    weight_bytes: input.weight_bytes,
                    kv_bytes: kv,
                    required_ram_bytes: ram_need,
                    required_vram_bytes: vram_need,
                    provisional: hw.confidence != crate::hardware::Confidence::High,
                    force,
                    warning: force.then(|| "memory_tight".into()),
                    reasons,
                    speed_range: None,
                });
            }
            if ctx == min_ctx {
                break;
            }
            ctx = (ctx / 2).max(min_ctx);
        }
    }

    cpu_fallback
}

#[allow(clippy::too_many_arguments)]
fn candidate_for(
    input: &PlanInput,
    layers: u32,
    budget: u64,
    ram: u64,
    kv: u64,
    workspace: u64,
    caps: &EngineCaps,
    shared: bool,
    force: bool,
    reasons: &mut Vec<PlanReason>,
) -> Option<(u32, Option<u32>, u64, u64)> {
    if input.is_moe() && caps.n_cpu_moe {
        moe_profile(
            input, layers, budget, ram, kv, workspace, shared, force, reasons,
        )
    } else {
        dense_profile(
            input, layers, budget, ram, kv, workspace, shared, force, reasons,
        )
    }
}

fn validate(input: &PlanInput) -> AppResult<()> {
    if input.block_count == 0 || input.block_count > 1024 {
        return Err(AppError::new(
            "invalid_model_layers",
            "Invalid model layer count",
            false,
        ));
    }
    if input.weight_bytes == 0 || input.context_length == 0 {
        return Err(AppError::new(
            "invalid_model_metadata",
            "Missing model size or context length",
            false,
        ));
    }
    Ok(())
}

fn share(total: u64, part: u32, whole: u32) -> u64 {
    if whole == 0 {
        return 0;
    }
    ((total as u128 * part as u128) / whole as u128).min(u64::MAX as u128) as u64
}

fn backend_for(gpu: &crate::hardware::GpuReport, preferred: Option<&str>) -> String {
    if let Some(preferred) = preferred {
        if gpu
            .backends
            .iter()
            .any(|backend| backend.eq_ignore_ascii_case(preferred))
        {
            return preferred.to_ascii_lowercase();
        }
    }
    for candidate in ["cuda", "metal", "rocm", "vulkan"] {
        if gpu.backends.iter().any(|backend| backend == candidate) {
            return candidate.to_string();
        }
    }
    "cpu".to_string()
}

/// Profile from the decision table: card class, context, batch.
pub(crate) fn profile(vram_total: u64) -> (u32, u32, u32) {
    let gib = memory::GIB;
    if vram_total >= 24 * gib {
        (32768, 512, 256)
    } else if vram_total >= 7 * gib {
        (16384, 256, 128)
    } else if vram_total >= 5 * gib {
        (8192, 128, 64)
    } else {
        (4096, 128, 64)
    }
}

/// Dense or MoE-without-offload: split layers between GPU and CPU.
#[allow(clippy::too_many_arguments)]
fn dense_profile(
    input: &PlanInput,
    layers: u32,
    budget: u64,
    ram: u64,
    kv: u64,
    workspace: u64,
    shared: bool,
    force: bool,
    reasons: &mut Vec<PlanReason>,
) -> Option<(u32, Option<u32>, u64, u64)> {
    let scan = layers.min(256);
    for ngl in (1..=scan).rev() {
        let gpu_weight = share(input.weight_bytes, ngl, layers);
        let kv_gpu = share(kv, ngl, layers);
        let vram_need = gpu_weight
            .saturating_add(kv_gpu)
            .saturating_add(workspace)
            .saturating_add(memory::compute_reserve(gpu_weight));
        let ram_need = input
            .weight_bytes
            .saturating_sub(gpu_weight)
            .saturating_add(kv.saturating_sub(kv_gpu))
            .saturating_add(CPU_BASE);

        if fits_memory(vram_need, ram_need, budget, ram, shared, force) {
            if ngl < layers {
                reasons.push(PlanReason::LayersOffloaded {
                    gpu_layers: ngl,
                    total_layers: layers,
                });
            }
            return Some((ngl, None, vram_need, ram_need));
        }
    }
    None
}

/// MoE with `-n-cpu-moe`: all attention layers stay on the GPU, the minimal
/// number of expert layers moves to RAM.
#[allow(clippy::too_many_arguments)]
fn moe_profile(
    input: &PlanInput,
    layers: u32,
    budget: u64,
    ram: u64,
    kv: u64,
    workspace: u64,
    shared: bool,
    force: bool,
    reasons: &mut Vec<PlanReason>,
) -> Option<(u32, Option<u32>, u64, u64)> {
    let scan = layers.min(256);
    for n_cpu_moe in 0..=scan {
        let gpu_weight = share(input.weight_bytes, layers.saturating_sub(n_cpu_moe), layers);
        let vram_need = gpu_weight
            .saturating_add(kv)
            .saturating_add(workspace)
            .saturating_add(memory::compute_reserve(gpu_weight));
        let ram_need = share(input.weight_bytes, n_cpu_moe, layers).saturating_add(CPU_BASE);

        if fits_memory(vram_need, ram_need, budget, ram, shared, force) {
            if n_cpu_moe > 0 {
                reasons.push(PlanReason::MoeOffloaded {
                    cpu_layers: n_cpu_moe,
                });
            }
            let n_cpu_moe = (n_cpu_moe > 0).then_some(n_cpu_moe);
            return Some((layers, n_cpu_moe, vram_need, ram_need));
        }
    }
    None
}

fn fits_memory(
    vram: u64,
    ram: u64,
    gpu_budget: u64,
    ram_budget: u64,
    shared: bool,
    force: bool,
) -> bool {
    if shared {
        return vram <= gpu_budget && vram.saturating_add(ram) <= ram_budget;
    }
    vram <= gpu_budget
        && (ram <= ram_budget
            || (force && vram.saturating_add(ram) <= gpu_budget.saturating_add(ram_budget)))
}

fn cpu_plan(
    input: &PlanInput,
    hw: &HardwareReport,
    ram: u64,
    mut reasons: Vec<PlanReason>,
) -> AppResult<LaunchPlan> {
    let base_ctx = 4096;
    let requested = input.requested_ctx.unwrap_or(base_ctx);
    let mut ctx = requested.min(base_ctx).min(input.context_length).max(128);
    let min_ctx = ctx.min(512);
    let fixed = input
        .weight_bytes
        .saturating_add(memory::workspace_bytes(64))
        .saturating_add(CPU_BASE);
    let (kv, ram_need) = loop {
        let kv = memory::kv_bytes(input, ctx, KvType::F16);
        let required = fixed.saturating_add(kv);
        if required <= ram || ctx == min_ctx {
            break (kv, required);
        }
        ctx = (ctx / 2).max(min_ctx);
    };
    if requested > ctx {
        reasons.push(PlanReason::ContextReduced {
            requested,
            actual: ctx,
        });
    }
    let ram_total = memory::total_ram_budget(hw);
    if ram_need > ram_total {
        return Err(memory::insufficient(&format!(
            "Insufficient RAM: {:.1} GiB required, {:.1} GiB available",
            ram_need as f64 / memory::GIB as f64,
            ram_total as f64 / memory::GIB as f64
        )));
    }
    let force = ram_need > ram;
    if force {
        reasons.push(PlanReason::MemoryTight);
    }
    reasons.push(PlanReason::CpuProfile);

    Ok(LaunchPlan {
        plan_id: format!("{}-cpu-{ctx}", input.model_id),
        model_id: input.model_id.clone(),
        backend: "cpu".to_string(),
        device_id: None,
        n_gpu_layers: 0,
        n_cpu_moe: None,
        flash_attn: false,
        kv_type_k: "f16".to_string(),
        kv_type_v: "f16".to_string(),
        ctx,
        batch: 128,
        u_batch: 64,
        parallel: 1,
        threads: hw.cpu_physical_cores.max(1),
        weight_bytes: input.weight_bytes,
        kv_bytes: kv,
        required_ram_bytes: ram_need,
        required_vram_bytes: 0,
        provisional: false,
        force,
        warning: force.then(|| "memory_tight".to_string()),
        reasons,
        speed_range: None,
    })
}

const CPU_BASE: u64 = 256 << 20;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_limit_caps_the_safe_profile() {
        let mut hw = crate::hardware::detect_hardware(&crate::hardware::SystemProbes);
        hw.gpus.clear();
        hw.ram_total_bytes = 8 * memory::GIB;
        hw.ram_available_bytes = 8 * memory::GIB;
        let mut input = PlanInput {
            model_id: "test".into(),
            architecture: "llama".into(),
            block_count: 16,
            head_count: 16,
            head_count_kv: 4,
            embedding_length: 1024,
            head_dim: Some(64),
            context_length: 65536,
            expert_count: 0,
            expert_used_count: 0,
            weight_bytes: memory::GIB,
            requested_ctx: None,
            preferred_backend: None,
        };
        for (raw, expected) in [("null", 4096), ("2048", 2048), ("65536", 4096)] {
            let settings: crate::db::Settings =
                serde_json::from_str(&format!(r#"{{"ctxLimit":{raw}}}"#)).unwrap();
            input.requested_ctx = settings.ctx_limit;
            let plan = plan_launch_params(&input, &hw, &EngineCaps::default()).unwrap();
            assert_eq!(plan.ctx, expected);
            if raw == "65536" {
                assert!(plan.reasons.iter().any(|reason| matches!(
                    reason,
                    PlanReason::ContextReduced {
                        requested: 65536,
                        actual: 4096
                    }
                )));
            }
        }
    }

    #[test]
    fn dedicated_vram_reserve_applies_to_available_headroom() {
        let gib = memory::GIB;
        let hw = hardware(8 * gib, 4 * gib, 32 * gib, 24 * gib);
        assert!(memory::gpu_budget(&hw, &hw.gpus[0]) <= 4 * gib - memory::VRAM_RESERVE);
    }

    fn hardware(vram_total: u64, vram_free: u64, ram_total: u64, ram_free: u64) -> HardwareReport {
        HardwareReport {
            os: "test".into(),
            arch: "x86_64".into(),
            cpu_name: "test".into(),
            cpu_physical_cores: 8,
            cpu_logical_cores: 16,
            cpu_flags: Vec::new(),
            ram_total_bytes: ram_total,
            ram_available_bytes: ram_free,
            gpus: vec![crate::hardware::GpuReport {
                id: "gpu0".into(),
                name: "Test GPU".into(),
                backends: vec!["cuda".into()],
                memory_kind: crate::hardware::MemoryKind::Dedicated,
                total_bytes: Some(vram_total),
                free_bytes: Some(vram_free),
                driver_version: None,
                probe_state: crate::hardware::ProbeState::Verified,
                discrete: true,
                hardware_id: None,
            }],
            probed_at_ms: 0,
            confidence: crate::hardware::Confidence::High,
        }
    }

    fn moe_input(weight_bytes: u64) -> PlanInput {
        PlanInput {
            model_id: "qwen35moe".into(),
            architecture: "qwen35moe".into(),
            block_count: 41,
            head_count: 16,
            head_count_kv: 2,
            embedding_length: 2048,
            head_dim: Some(256),
            context_length: 262_144,
            expert_count: 256,
            expert_used_count: 8,
            weight_bytes,
            requested_ctx: None,
            preferred_backend: Some("cuda".into()),
        }
    }

    #[test]
    fn seventeen_gigabyte_moe_fits_eight_gigabytes_of_vram() {
        let hw = hardware(7_700_000_000, 7_500_000_000, 31_200_000_000, 19_800_000_000);
        let plan =
            plan_launch_params(&moe_input(17_500_000_000), &hw, &EngineCaps::default()).unwrap();
        let required = plan.required_ram_bytes + plan.required_vram_bytes;
        assert!(
            (18_000_000_000..=20_500_000_000).contains(&required),
            "required {required}"
        );
        assert!(plan.n_cpu_moe.is_some(), "MoE offload expected");
        assert!(plan.required_vram_bytes <= 7_000_000_000);
        assert!(!plan.force);
    }

    #[test]
    fn tight_free_memory_offers_a_force_launch_instead_of_blocking() {
        let hw = hardware(7_700_000_000, 7_500_000_000, 31_200_000_000, 14_800_000_000);
        let plan =
            plan_launch_params(&moe_input(17_500_000_000), &hw, &EngineCaps::default()).unwrap();
        let required = plan.required_ram_bytes + plan.required_vram_bytes;
        assert!(
            (18_000_000_000..=20_500_000_000).contains(&required),
            "required {required}"
        );
        assert!(plan.n_cpu_moe.is_some());
        assert!(plan.force);
        assert_eq!(plan.warning.as_deref(), Some("memory_tight"));
    }

    #[test]
    fn thirty_gigabyte_moe_is_allowed_on_total_hardware() {
        let hw = hardware(7_700_000_000, 7_500_000_000, 31_200_000_000, 19_800_000_000);
        let plan =
            plan_launch_params(&moe_input(31_088_349_664), &hw, &EngineCaps::default()).unwrap();
        assert!(plan.n_cpu_moe.is_some());
        assert!(plan.force);
        assert!(plan.required_ram_bytes + plan.required_vram_bytes <= 33_000_000_000);
    }
}
