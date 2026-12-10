//! Memory arithmetic for the planner.

use crate::error::AppError;
use crate::hardware::{GpuReport, HardwareReport, MemoryKind};
use crate::tuner::PlanInput;

pub const GIB: u64 = 1 << 30;
/// 1.2 GiB of VRAM that llama.cpp and the compositor keep free.
pub const VRAM_RESERVE: u64 = 1_288_490_189;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KvType {
    F16,
    Q8_0,
    Q4_0,
}

impl KvType {
    pub fn as_str(self) -> &'static str {
        match self {
            KvType::F16 => "f16",
            KvType::Q8_0 => "q8_0",
            KvType::Q4_0 => "q4_0",
        }
    }

    /// (block elements, bytes per block)
    pub fn block(self) -> (u64, u64) {
        match self {
            KvType::F16 => (1, 2),
            KvType::Q8_0 => (32, 34),
            KvType::Q4_0 => (32, 18),
        }
    }
}

pub fn head_dim(input: &PlanInput) -> u64 {
    input
        .head_dim
        .map(u64::from)
        .or_else(|| {
            (input.head_count > 0)
                .then(|| u64::from(input.embedding_length) / u64::from(input.head_count))
        })
        .filter(|dim| *dim > 0)
        .unwrap_or(128)
}

fn row_bytes(dim: u64, kv: KvType) -> u64 {
    let (block, bytes) = kv.block();
    dim.div_ceil(block) * bytes
}

/// KV cache bytes for one sequence (`-np 1`).
pub fn kv_bytes(input: &PlanInput, ctx: u32, kv: KvType) -> u64 {
    let layers = u64::from(input.block_count);
    let kv_heads = u64::from(input.head_count_kv.max(1));
    let dim = head_dim(input);
    let (block, _) = kv.block();
    let padded_ctx = (u64::from(ctx)).div_ceil(block) * block;
    let row = row_bytes(dim, kv).saturating_mul(2); // key + value share the same layout for GQA models
    layers
        .saturating_mul(kv_heads)
        .saturating_mul(padded_ctx)
        .saturating_mul(row)
}

/// VRAM the planner may use. Unified memory falls back to the RAM budget.
pub fn gpu_budget(hw: &HardwareReport, gpu: &GpuReport) -> u64 {
    if gpu.memory_kind == MemoryKind::Unified {
        return ram_budget(hw);
    }
    if gpu.memory_kind == MemoryKind::Shared {
        let ram = ram_budget(hw);
        let capacity = gpu.total_bytes.unwrap_or(ram);
        return gpu
            .free_bytes
            .map(|free| free.saturating_sub(VRAM_RESERVE))
            .unwrap_or(capacity)
            .min(capacity)
            .min(ram);
    }
    let total = gpu.total_bytes.unwrap_or(0);
    if total == 0 {
        return 0;
    }
    gpu.free_bytes
        .unwrap_or(total / 10 * 7)
        .min(total)
        .saturating_sub(VRAM_RESERVE)
}

/// RAM the planner may use, keeping headroom for the OS and the app.
pub fn ram_budget(hw: &HardwareReport) -> u64 {
    let reserve = (hw.ram_total_bytes as u128 * 15 / 100).max(2 * GIB as u128) as u64;
    hw.ram_available_bytes.saturating_sub(reserve)
}

/// RAM the planner may count on when weights can stay memory-mapped and the
/// machine is allowed to page them in later. This is hardware capacity, not
/// the free snapshot taken when the app started.
pub fn total_ram_budget(hw: &HardwareReport) -> u64 {
    let reserve = (hw.ram_total_bytes as u128 * 15 / 100).max(2 * GIB as u128) as u64;
    hw.ram_total_bytes.saturating_sub(reserve)
}

/// Same idea as [`gpu_budget`], but based on the GPU's total memory instead of
/// the momentary free amount.
pub fn total_gpu_budget(hw: &HardwareReport, gpu: &GpuReport) -> u64 {
    if gpu.memory_kind == MemoryKind::Unified {
        return total_ram_budget(hw);
    }
    if gpu.memory_kind == MemoryKind::Shared {
        let ram = total_ram_budget(hw);
        return gpu.total_bytes.unwrap_or(ram).min(ram);
    }
    gpu.total_bytes
        .map(|total| total.saturating_sub(VRAM_RESERVE))
        .unwrap_or(0)
}

pub fn compute_reserve(weight_bytes: u64) -> u64 {
    (weight_bytes / 10).max(256 << 20)
}

pub fn workspace_bytes(u_batch: u32) -> u64 {
    ((u64::from(u_batch) * 4) << 20).max(256 << 20)
}

pub fn insufficient(detail: &str) -> AppError {
    AppError {
        code: "memory_insufficient",
        message: detail.to_string(),
        retryable: false,
    }
}
