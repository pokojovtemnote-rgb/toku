use toku_lib::hardware::{
    detect_hardware, select_gpu, Confidence, CpuProbe, GpuProbe, HardwareProbes, MemoryKind,
    ProbeState, RamProbe,
};

const GIB: u64 = 1 << 30;

struct Fake {
    os: &'static str,
    arch: &'static str,
    cpu: CpuProbe,
    ram: RamProbe,
    gpus: Vec<GpuProbe>,
}

impl HardwareProbes for Fake {
    fn os(&self) -> String {
        self.os.to_string()
    }
    fn arch(&self) -> String {
        self.arch.to_string()
    }
    fn cpu(&self) -> CpuProbe {
        self.cpu.clone()
    }
    fn ram(&self) -> RamProbe {
        self.ram
    }
    fn gpus(&self) -> Vec<GpuProbe> {
        self.gpus.clone()
    }
}

fn cpu(flags: &[&str]) -> CpuProbe {
    CpuProbe {
        name: "Test CPU".into(),
        physical_cores: 16,
        logical_cores: 32,
        flags: flags.iter().map(|flag| flag.to_string()).collect(),
    }
}

fn gpu(name: &str, vendor: u16, dedicated: Option<u64>, shared: Option<u64>) -> GpuProbe {
    GpuProbe {
        name: name.into(),
        vendor_id: vendor,
        device_id: 0x2882,
        dedicated_bytes: dedicated,
        shared_bytes: shared,
        free_bytes: dedicated.map(|bytes| bytes * 9 / 10),
        dedicated_used_bytes: None,
        shared_used_bytes: None,
        driver_version: Some("32.0.15.6109".into()),
        unified: false,
        software: false,
        hardware_id: Some(format!("pci:{vendor:04x}:2882")),
    }
}

#[test]
fn windows_avx2_detects_flags_and_ram() {
    let fake = Fake {
        os: "windows",
        arch: "x86_64",
        cpu: cpu(&["SSE4.2", "AVX2", "FMA"]),
        ram: RamProbe {
            total_bytes: 32 * GIB,
            available_bytes: 20 * GIB,
        },
        gpus: vec![gpu(
            "NVIDIA GeForce RTX 4060 Laptop GPU",
            0x10de,
            Some(8 * GIB),
            None,
        )],
    };

    let report = detect_hardware(&fake);

    assert_eq!(report.os, "windows");
    assert_eq!(report.cpu_physical_cores, 16);
    assert_eq!(report.ram_total_bytes, 32 * GIB);
    assert!(report.cpu_flags.iter().any(|flag| flag == "AVX2"));
    assert!(!report.cpu_flags.iter().any(|flag| flag == "AVX-512F"));
    assert_eq!(report.gpus.len(), 1);
    assert_eq!(report.gpus[0].memory_kind, MemoryKind::Dedicated);
    assert!(report.gpus[0].backends.iter().any(|b| b == "cuda"));
    assert_eq!(report.confidence, Confidence::High);
}

#[test]
fn windows_avx512_keeps_flag() {
    let fake = Fake {
        os: "windows",
        arch: "x86_64",
        cpu: cpu(&["SSE4.2", "AVX2", "AVX-512F", "AVX-512VNNI"]),
        ram: RamProbe {
            total_bytes: 64 * GIB,
            available_bytes: 48 * GIB,
        },
        gpus: vec![],
    };

    let report = detect_hardware(&fake);

    assert!(report.cpu_flags.iter().any(|flag| flag == "AVX-512F"));
    assert!(report.cpu_flags.iter().any(|flag| flag == "AVX-512VNNI"));
    assert!(report.gpus.is_empty());
}

#[test]
fn linux_aarch64_neon_is_reported() {
    let fake = Fake {
        os: "linux",
        arch: "aarch64",
        cpu: cpu(&["NEON"]),
        ram: RamProbe {
            total_bytes: 16 * GIB,
            available_bytes: 12 * GIB,
        },
        gpus: vec![],
    };

    let report = detect_hardware(&fake);

    assert_eq!(report.arch, "aarch64");
    assert_eq!(report.cpu_flags, vec!["NEON".to_string()]);
}

#[test]
fn apple_unified_memory_is_not_dedicated_vram() {
    let mut metal = gpu("Apple M4 Pro", 0x106b, None, Some(24 * GIB));
    metal.unified = true;
    metal.free_bytes = None;

    let fake = Fake {
        os: "macos",
        arch: "aarch64",
        cpu: cpu(&["NEON"]),
        ram: RamProbe {
            total_bytes: 24 * GIB,
            available_bytes: 18 * GIB,
        },
        gpus: vec![metal],
    };

    let report = detect_hardware(&fake);

    assert_eq!(report.gpus[0].memory_kind, MemoryKind::Unified);
    assert_eq!(report.gpus[0].total_bytes, None);
    assert!(report.gpus[0].backends.iter().any(|b| b == "metal"));
    assert_eq!(report.confidence, Confidence::High);
}

#[test]
fn driver_without_device_falls_back() {
    let mut software = gpu("Microsoft Basic Render Driver", 0x1414, None, None);
    software.software = true;
    software.driver_version = Some("10.0.26100".into());

    let fake = Fake {
        os: "windows",
        arch: "x86_64",
        cpu: cpu(&["AVX2"]),
        ram: RamProbe {
            total_bytes: 16 * GIB,
            available_bytes: 12 * GIB,
        },
        gpus: vec![software],
    };

    let report = detect_hardware(&fake);

    assert!(
        report.gpus.is_empty(),
        "software adapters must not be reported"
    );
    assert!(select_gpu(&report, Some("cuda")).is_none());
    assert_ne!(report.confidence, Confidence::High);
}

#[test]
fn integrated_gpu_is_listed_after_discrete() {
    let fake = Fake {
        os: "windows",
        arch: "x86_64",
        cpu: cpu(&["AVX2", "AVX-512F"]),
        ram: RamProbe {
            total_bytes: 32 * GIB,
            available_bytes: 24 * GIB,
        },
        gpus: vec![
            gpu("AMD Radeon 610M", 0x1002, Some(256 << 20), Some(16 * GIB)),
            gpu(
                "NVIDIA GeForce RTX 4060 Laptop GPU",
                0x10de,
                Some(8 * GIB),
                None,
            ),
            gpu("Intel Arc Graphics", 0x8086, None, Some(16 * GIB)),
        ],
    };

    let report = detect_hardware(&fake);

    assert_eq!(report.gpus.len(), 3);
    assert_eq!(report.gpus[0].name, "NVIDIA GeForce RTX 4060 Laptop GPU");
    assert!(report.gpus[0].discrete);
    assert!(!report.gpus[1].discrete);
    assert!(!report.gpus[2].discrete);
    assert!(!report.gpus[1].backends.iter().any(|b| b == "cuda"));

    let selected = select_gpu(&report, None).expect("discrete GPU selected");
    assert_eq!(selected.name, "NVIDIA GeForce RTX 4060 Laptop GPU");
}

#[test]
fn two_discrete_gpus_order_by_free_memory() {
    let mut small = gpu("NVIDIA RTX 4060", 0x10de, Some(8 * GIB), None);
    small.free_bytes = Some(6 * GIB);
    let mut large = gpu("NVIDIA RTX 4090", 0x10de, Some(24 * GIB), None);
    large.free_bytes = Some(20 * GIB);

    let fake = Fake {
        os: "windows",
        arch: "x86_64",
        cpu: cpu(&["AVX2"]),
        ram: RamProbe {
            total_bytes: 64 * GIB,
            available_bytes: 48 * GIB,
        },
        gpus: vec![small, large],
    };

    let report = detect_hardware(&fake);

    assert_eq!(report.gpus[0].name, "NVIDIA RTX 4090");
    assert_eq!(report.gpus[0].probe_state, ProbeState::Verified);
    assert_eq!(
        select_gpu(&report, Some("vulkan")).map(|gpu| gpu.name.as_str()),
        Some("NVIDIA RTX 4090")
    );
}
