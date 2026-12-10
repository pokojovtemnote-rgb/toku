use toku_lib::error::AppError;
use toku_lib::hardware::{Confidence, GpuReport, HardwareReport, MemoryKind, ProbeState};
use toku_lib::tuner::memory::{gpu_budget, kv_bytes, ram_budget, KvType};
use toku_lib::tuner::{
    forecast, plan_launch_params, EngineCaps, ForecastInput, PlanInput, PlanReason, SpeedRange,
};

const GIB: u64 = 1 << 30;

fn hw_with_gpu(total: u64, free: u64, ram_total: u64, ram_available: u64) -> HardwareReport {
    HardwareReport {
        os: "windows".into(),
        arch: "x86_64".into(),
        cpu_name: "Test CPU".into(),
        cpu_physical_cores: 16,
        cpu_logical_cores: 32,
        cpu_flags: vec!["AVX2".into()],
        ram_total_bytes: ram_total,
        ram_available_bytes: ram_available,
        gpus: vec![GpuReport {
            id: "gpu-0".into(),
            name: "NVIDIA GeForce RTX 4060 Laptop GPU".into(),
            backends: vec!["cuda".into(), "vulkan".into()],
            memory_kind: MemoryKind::Dedicated,
            total_bytes: Some(total),
            free_bytes: Some(free),
            driver_version: Some("32.0.15.6109".into()),
            probe_state: ProbeState::Verified,
            discrete: true,
            hardware_id: Some("pci:10de:2882".into()),
        }],
        probed_at_ms: 0,
        confidence: Confidence::High,
    }
}

fn cpu_only(ram_total: u64, ram_available: u64) -> HardwareReport {
    HardwareReport {
        os: "linux".into(),
        arch: "x86_64".into(),
        cpu_name: "Test CPU".into(),
        cpu_physical_cores: 8,
        cpu_logical_cores: 16,
        cpu_flags: vec!["AVX2".into()],
        ram_total_bytes: ram_total,
        ram_available_bytes: ram_available,
        gpus: Vec::new(),
        probed_at_ms: 0,
        confidence: Confidence::Medium,
    }
}

fn dense(weight_bytes: u64) -> PlanInput {
    PlanInput {
        model_id: "dense-8b".into(),
        architecture: "llama".into(),
        block_count: 32,
        head_count: 32,
        head_count_kv: 8,
        embedding_length: 4096,
        head_dim: Some(128),
        context_length: 32768,
        expert_count: 0,
        expert_used_count: 0,
        weight_bytes,
        requested_ctx: None,
        preferred_backend: None,
    }
}

fn moe(weight_bytes: u64) -> PlanInput {
    PlanInput {
        model_id: "qwen4-35b-a3b".into(),
        architecture: "qwen4moe".into(),
        block_count: 40,
        head_count: 40,
        head_count_kv: 8,
        embedding_length: 5120,
        head_dim: Some(128),
        context_length: 32768,
        expert_count: 128,
        expert_used_count: 8,
        weight_bytes,
        requested_ctx: None,
        preferred_backend: None,
    }
}

#[test]
fn kv_gqa_f16_exact() {
    let meta = dense(4 * GIB);
    // 2 * 32 layers * 8 kv heads * 128 dim * 4096 ctx * 2 bytes
    assert_eq!(kv_bytes(&meta, 4096, KvType::F16), 536_870_912);
}

#[test]
fn kv_blocked_q8_0_exact() {
    let meta = dense(4 * GIB);
    // row = ceil(128/32)*34 = 136; K+V = 272; 32*8*4096*272
    assert_eq!(kv_bytes(&meta, 4096, KvType::Q8_0), 285_212_672);
}

#[test]
fn budgets_reserve_headroom() {
    let hw = hw_with_gpu(8 * GIB, 7 * GIB, 32 * GIB, 24 * GIB);
    let gpu = &hw.gpus[0];

    assert_eq!(
        gpu_budget(&hw, gpu),
        (7 * GIB).saturating_sub(1_288_490_189)
    );
    assert_eq!(ram_budget(&hw), 24 * GIB - (32 * GIB * 15 / 100));
}

#[test]
fn shared_igpu_respects_adapter_and_ram_budgets() {
    let mut hw = cpu_only(32 * GIB, 24 * GIB);
    hw.gpus.push(GpuReport {
        id: "gpu-igpu".into(),
        name: "AMD Radeon 610M".into(),
        backends: vec!["vulkan".into()],
        memory_kind: MemoryKind::Shared,
        total_bytes: Some(16 * GIB),
        free_bytes: Some(15 * GIB),
        driver_version: None,
        probe_state: ProbeState::Verified,
        discrete: false,
        hardware_id: Some("pci:1002:164e".into()),
    });

    assert_eq!(gpu_budget(&hw, &hw.gpus[0]), 15 * GIB - 1_288_490_189);
    hw.gpus[0].free_bytes = Some(0);
    let plan = plan_launch_params(&dense(4 * GIB), &hw, &EngineCaps::default()).unwrap();
    assert_eq!(plan.backend, "cpu");
    assert!(!plan.force);
}

#[test]
fn zero_gpu_budget_falls_back_to_cpu() {
    let hw = hw_with_gpu(8 * GIB, 0, 32 * GIB, 24 * GIB);
    let plan = plan_launch_params(&dense(4 * GIB), &hw, &EngineCaps::default()).unwrap();

    assert_eq!(plan.backend, "cpu");
    assert_eq!(plan.n_gpu_layers, 0);
    assert!(plan.device_id.is_none());
}

#[test]
fn vram_below_requirement_reduces_offload() {
    let hw = hw_with_gpu(8 * GIB, 8 * GIB, 32 * GIB, 24 * GIB);
    let plan = plan_launch_params(&dense(16 * GIB), &hw, &EngineCaps::default()).unwrap();

    assert!(plan.n_gpu_layers > 0);
    assert!(plan.n_gpu_layers < 32);
    assert_eq!(plan.backend, "cuda");
    assert!(plan.required_vram_bytes <= gpu_budget(&hw, &hw.gpus[0]));
    assert!(plan
        .reasons
        .iter()
        .any(|reason| matches!(reason, PlanReason::LayersOffloaded { .. })));
}

#[test]
fn moe_on_8gb_uses_ncmoe_not_oom() {
    let hw = hw_with_gpu(8 * GIB, 8 * GIB, 32 * GIB, 24 * GIB);
    let plan = plan_launch_params(&moe(20 * GIB), &hw, &EngineCaps::default()).unwrap();

    assert_eq!(plan.backend, "cuda");
    assert!(plan.n_cpu_moe.unwrap_or(0) > 0);
    assert!(plan.n_cpu_moe.unwrap_or(0) < 40);
    assert!(!plan.provisional);
    let args = plan.to_args(&EngineCaps::default());
    assert!(args.windows(2).any(|pair| pair[0] == "-ncmoe"));
}

#[test]
fn moe_with_insufficient_ram_errors() {
    let hw = hw_with_gpu(8 * GIB, 8 * GIB, 8 * GIB, 4 * GIB);
    let error = plan_launch_params(&moe(20 * GIB), &hw, &EngineCaps::default())
        .expect_err("20 GiB of experts cannot live in 2 GiB of RAM");

    assert_eq!(error.code, "memory_insufficient");
    assert!(error.message.contains("RAM"));
}

#[test]
fn missing_moe_flag_falls_back_to_gpu_layers() {
    let hw = hw_with_gpu(8 * GIB, 8 * GIB, 32 * GIB, 24 * GIB);
    let caps = EngineCaps {
        n_cpu_moe: false,
        ..EngineCaps::default()
    };
    let plan = plan_launch_params(&moe(20 * GIB), &hw, &caps).unwrap();

    assert!(plan.n_cpu_moe.is_none());
    assert!(plan.n_gpu_layers < 40);
    assert!(plan
        .reasons
        .iter()
        .any(|reason| matches!(reason, PlanReason::MoeUnsupported)));
    let args = plan.to_args(&caps);
    assert!(!args.iter().any(|arg| arg == "-ncmoe"));
}

#[test]
fn no_gpu_plan_never_emits_gpu_flags() {
    let hw = cpu_only(16 * GIB, 12 * GIB);
    let plan = plan_launch_params(&dense(4 * GIB), &hw, &EngineCaps::default()).unwrap();

    assert_eq!(plan.backend, "cpu");
    assert_eq!(plan.n_gpu_layers, 0);
    assert!(plan.n_cpu_moe.is_none());
    let args = plan.to_args(&EngineCaps::default());
    assert!(args.iter().all(|arg| arg != "-ncmoe"));
    assert!(args.iter().all(|arg| arg != "-fa"));
    assert!(args.iter().all(|arg| arg != "-dev"));
    assert_eq!(
        args[args.iter().position(|arg| arg == "-ngl").unwrap() + 1],
        "0"
    );
}

#[test]
fn plan_keeps_requested_ctx_or_returns_reason() {
    let hw = hw_with_gpu(8 * GIB, 8 * GIB, 32 * GIB, 24 * GIB);
    let mut input = dense(3 * GIB);
    input.requested_ctx = Some(32768);

    let plan = plan_launch_params(&input, &hw, &EngineCaps::default()).unwrap();

    assert_eq!(plan.ctx, 16384);
    assert!(plan.reasons.iter().any(|reason| matches!(
        reason,
        PlanReason::ContextReduced {
            requested: 32768,
            actual: 16384
        }
    )));
}

#[test]
fn overflow_returns_error_not_panic() {
    let hw = hw_with_gpu(8 * GIB, 8 * GIB, 8 * GIB, 6 * GIB);
    let error = plan_launch_params(&dense(u64::MAX), &hw, &EngineCaps::default())
        .expect_err("impossible weights must not panic");

    assert_eq!(error.code, "memory_insufficient");
}

#[test]
fn forecast_without_calibration_uses_bandwidth() {
    let input = ForecastInput {
        active_weight_bytes: 2 * GIB,
        memory_bandwidth_gbps: Some(448.0),
        calibrated_tok_s: None,
    };
    let range: SpeedRange = forecast(&input).expect("bandwidth is enough for an estimate");

    assert!(range.min_tok_s > 0.0);
    assert!(range.max_tok_s >= range.min_tok_s);
    assert!(range.max_tok_s < 200.0);
}

#[test]
fn forecast_without_measurements_is_none() {
    let input = ForecastInput {
        active_weight_bytes: 2 * GIB,
        memory_bandwidth_gbps: None,
        calibrated_tok_s: None,
    };
    assert!(forecast(&input).is_none());
}

#[test]
fn app_error_is_reported_with_code() {
    let error = AppError::internal("test");
    assert_eq!(error.code, "internal_error");
}

#[test]
fn gpu_memory_pressure_reduces_context_before_forcing() {
    let hw = hw_with_gpu(8 * GIB, 2 * GIB, 32 * GIB, 24 * GIB);
    let mut input = moe(3 * GIB);
    input.requested_ctx = Some(16384);
    let plan = plan_launch_params(&input, &hw, &EngineCaps::default()).unwrap();
    assert_eq!(plan.backend, "cuda");
    assert!(!plan.force);
    assert!(plan.ctx < 16384);
    assert!(plan.required_vram_bytes <= gpu_budget(&hw, &hw.gpus[0]));
}
