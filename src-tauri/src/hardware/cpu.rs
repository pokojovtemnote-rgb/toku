//! CPU and RAM probes.

use sysinfo::System;

use super::{CpuProbe, RamProbe};

struct Snapshot {
    cpu: CpuProbe,
    ram: RamProbe,
}

fn snapshot() -> &'static Snapshot {
    static SNAPSHOT: std::sync::OnceLock<Snapshot> = std::sync::OnceLock::new();
    SNAPSHOT.get_or_init(|| {
        let system = System::new_all().or_else(|_| System::new()).ok();
        let cpu = CpuProbe {
            name: system
                .as_ref()
                .and_then(|system| system.cpus().first())
                .map(|cpu| cpu.brand().trim().to_string())
                .unwrap_or_else(|| "Unknown CPU".to_string()),
            physical_cores: System::physical_core_count().unwrap_or(0) as u32,
            logical_cores: system
                .as_ref()
                .map(|system| system.cpus().len() as u32)
                .unwrap_or(0),
            flags: arch_flags(),
        };
        let ram = RamProbe {
            total_bytes: system
                .as_ref()
                .map(|system| system.total_memory())
                .unwrap_or(0),
            available_bytes: system
                .as_ref()
                .map(|system| system.available_memory())
                .unwrap_or(0),
        };
        Snapshot { cpu, ram }
    })
}

pub fn probe() -> CpuProbe {
    snapshot().cpu.clone()
}

pub fn ram() -> RamProbe {
    snapshot().ram
}

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
fn arch_flags() -> Vec<String> {
    let mut flags = Vec::new();
    if std::arch::is_x86_feature_detected!("sse4.2") {
        flags.push("SSE4.2".to_string());
    }
    if std::arch::is_x86_feature_detected!("avx") {
        flags.push("AVX".to_string());
    }
    if std::arch::is_x86_feature_detected!("avx2") {
        flags.push("AVX2".to_string());
    }
    if std::arch::is_x86_feature_detected!("fma") {
        flags.push("FMA".to_string());
    }
    if std::arch::is_x86_feature_detected!("avx512f") {
        flags.push("AVX-512F".to_string());
    }
    if std::arch::is_x86_feature_detected!("avx512vnni") {
        flags.push("AVX-512VNNI".to_string());
    }
    if std::arch::is_x86_feature_detected!("avx512bf16") {
        flags.push("AVX-512BF16".to_string());
    }
    flags
}

#[cfg(target_arch = "aarch64")]
fn arch_flags() -> Vec<String> {
    let mut flags = Vec::new();
    if std::arch::is_aarch64_feature_detected!("neon") {
        flags.push("NEON".to_string());
    }
    flags
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64")))]
fn arch_flags() -> Vec<String> {
    Vec::new()
}
