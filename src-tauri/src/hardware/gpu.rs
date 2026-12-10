//! Platform GPU probes. Every path is best-effort: a missing driver or a
//! missing tool yields an empty list, never zeroed fake memory.

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn probe_command(program: &str) -> std::process::Command {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;

    let command = std::process::Command::new(program);
    #[cfg(windows)]
    let command = {
        let mut command = command;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        command
    };
    command
}

#[cfg(windows)]
pub fn probe_all() -> Vec<super::GpuProbe> {
    windows::probe_all()
}

#[cfg(target_os = "linux")]
pub fn probe_all() -> Vec<super::GpuProbe> {
    linux::probe_all()
}

#[cfg(target_os = "macos")]
pub fn probe_all() -> Vec<super::GpuProbe> {
    macos::probe_all()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn probe_all() -> Vec<super::GpuProbe> {
    Vec::new()
}

#[cfg(windows)]
mod windows_memory;

#[cfg(windows)]
mod windows {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter3, IDXGIFactory1, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
        DXGI_QUERY_VIDEO_MEMORY_INFO,
    };

    use crate::hardware::GpuProbe;

    pub fn probe_all() -> Vec<GpuProbe> {
        let mut probes = Vec::new();
        let factory: IDXGIFactory1 = match unsafe { CreateDXGIFactory1() } {
            Ok(factory) => factory,
            Err(_) => return probes,
        };

        let usage = super::windows_memory::sample();
        let mut index = 0u32;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
            index += 1;
            let desc = match unsafe { adapter.GetDesc1() } {
                Ok(desc) => desc,
                Err(_) => continue,
            };

            let name = String::from_utf16_lossy(&desc.Description)
                .trim_end_matches('\0')
                .trim()
                .to_string();
            let software = desc.VendorId == 0x1414 || name.contains("Basic Render");

            let luid = desc.AdapterLuid;
            let id = format!("luid_0x{:08x}_0x{:08x}", luid.HighPart as u32, luid.LowPart);
            // DXGI describes the querying process. Use it as a conservative
            // ceiling for a child launch, never as adapter-wide usage.
            let mut free_bytes = None;
            if let Ok(adapter3) = adapter.cast::<IDXGIAdapter3>() {
                let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                if unsafe {
                    adapter3.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
                }
                .is_ok()
                {
                    free_bytes = Some(info.Budget.saturating_sub(info.CurrentUsage));
                }
            }

            probes.push(GpuProbe {
                name,
                vendor_id: desc.VendorId as u16,
                device_id: desc.DeviceId as u16,
                dedicated_bytes: Some(desc.DedicatedVideoMemory as u64),
                shared_bytes: Some(desc.SharedSystemMemory as u64),
                free_bytes,
                dedicated_used_bytes: usage.dedicated.get(&id).copied(),
                shared_used_bytes: usage.shared.get(&id).copied(),
                driver_version: None,
                unified: false,
                software,
                hardware_id: Some(id),
            });
        }

        super::windows_memory::fill_nvidia_fallback(&mut probes);
        for gpu in &mut probes {
            let (total, used) =
                if gpu.dedicated_bytes.unwrap_or(0) >= crate::hardware::DISCRETE_VRAM_FLOOR {
                    (gpu.dedicated_bytes, gpu.dedicated_used_bytes)
                } else {
                    (gpu.shared_bytes, gpu.shared_used_bytes)
                };
            let adapter_free = total
                .zip(used)
                .map(|(total, used)| total.saturating_sub(used));
            gpu.free_bytes = match (gpu.free_bytes, adapter_free) {
                (Some(process_headroom), Some(adapter_headroom)) => {
                    Some(process_headroom.min(adapter_headroom))
                }
                (headroom, adapter_headroom) => headroom.or(adapter_headroom),
            };
        }
        probes
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::path::Path;

    use crate::hardware::GpuProbe;

    pub fn probe_all() -> Vec<GpuProbe> {
        let mut probes = nvidia();
        probes.extend(amd_and_intel());
        probes
    }

    fn nvidia() -> Vec<GpuProbe> {
        let output = super::probe_command("nvidia-smi")
            .args([
                "--query-gpu=name,memory.total,memory.free,driver_version,pci.bus_id",
                "--format=csv,noheader,nounits",
            ])
            .output();
        let Ok(output) = output else {
            return Vec::new();
        };
        if !output.status.success() {
            return Vec::new();
        }

        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let fields: Vec<&str> = line.split(',').map(str::trim).collect();
                if fields.len() < 5 {
                    return None;
                }
                let total = fields[1].parse::<u64>().ok().map(mib_to_bytes);
                let free = fields[2].parse::<u64>().ok().map(mib_to_bytes);
                Some(GpuProbe {
                    name: fields[0].to_string(),
                    vendor_id: 0x10de,
                    device_id: 0,
                    dedicated_bytes: total,
                    shared_bytes: None,
                    free_bytes: free,
                    dedicated_used_bytes: total
                        .zip(free)
                        .map(|(total, free)| total.saturating_sub(free)),
                    shared_used_bytes: None,
                    driver_version: Some(fields[3].to_string()),
                    unified: false,
                    software: false,
                    hardware_id: Some(format!("pci:{}", fields[4])),
                })
            })
            .collect()
    }

    fn amd_and_intel() -> Vec<GpuProbe> {
        let mut probes = Vec::new();
        let Ok(entries) = fs::read_dir("/sys/class/drm") else {
            return probes;
        };

        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let name = file_name.to_string_lossy();
            if !name.starts_with("card") || !name[4..].chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let device = entry.path().join("device");
            let vendor = read_hex(&device.join("vendor")).unwrap_or(0);
            if vendor == 0x10de {
                continue;
            }
            if vendor != 0x1002 && vendor != 0x8086 {
                continue;
            }

            let total = read_u64(&device.join("mem_info_vram_total"));
            let used = read_u64(&device.join("mem_info_vram_used"));
            let product = fs::read_to_string(device.join("product_name"))
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty());
            let label = product.unwrap_or_else(|| {
                if vendor == 0x1002 {
                    "AMD GPU".to_string()
                } else {
                    "Intel Graphics".to_string()
                }
            });

            probes.push(GpuProbe {
                name: label,
                vendor_id: vendor as u16,
                device_id: read_hex(&device.join("device")).unwrap_or(0) as u16,
                dedicated_bytes: total,
                shared_bytes: None,
                free_bytes: total
                    .zip(used)
                    .map(|(total, used)| total.saturating_sub(used)),
                dedicated_used_bytes: used,
                shared_used_bytes: None,
                driver_version: None,
                unified: false,
                software: false,
                hardware_id: Some(format!("pci:{vendor:04x}")),
            });
        }

        probes
    }

    fn read_trim(path: &Path) -> Option<String> {
        fs::read_to_string(path)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    }

    fn read_u64(path: &Path) -> Option<u64> {
        read_trim(path)?.parse().ok()
    }

    fn read_hex(path: &Path) -> Option<u32> {
        let value = read_trim(path)?;
        u32::from_str_radix(value.trim_start_matches("0x"), 16).ok()
    }

    fn mib_to_bytes(value: u64) -> u64 {
        value.saturating_mul(1024 * 1024)
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use crate::hardware::GpuProbe;

    pub fn probe_all() -> Vec<GpuProbe> {
        let output = super::probe_command("system_profiler")
            .args(["SPDisplaysDataType", "-json"])
            .output();
        let Ok(output) = output else {
            return Vec::new();
        };
        if !output.status.success() {
            return Vec::new();
        }
        let Ok(json) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
            return Vec::new();
        };
        let unified = std::env::consts::ARCH == "aarch64";

        json["SPDisplaysDataType"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        let name = item["_name"].as_str().unwrap_or("Apple GPU").to_string();
                        let dedicated = item["spdisplays_vram"]
                            .as_str()
                            .and_then(parse_size)
                            .or_else(|| {
                                item["spdisplays_vram_shared"].as_str().and_then(parse_size)
                            });
                        GpuProbe {
                            name,
                            vendor_id: 0x106b,
                            device_id: 0,
                            dedicated_bytes: if unified { None } else { dedicated },
                            shared_bytes: if unified { dedicated } else { None },
                            free_bytes: None,
                            dedicated_used_bytes: None,
                            shared_used_bytes: None,
                            driver_version: item["spdisplays_metal"]
                                .as_str()
                                .map(|version| format!("Metal {version}")),
                            unified,
                            software: false,
                            hardware_id: Some("apple:gpu".to_string()),
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn parse_size(value: &str) -> Option<u64> {
        let mut parts = value.split_whitespace();
        let number = parts.next()?.parse::<u64>().ok()?;
        let unit = parts.next().unwrap_or("MB").to_ascii_uppercase();
        let multiplier = match unit.as_str() {
            "GB" => 1u64 << 30,
            "MB" => 1u64 << 20,
            "KB" => 1u64 << 10,
            _ => 1u64 << 20,
        };
        Some(number.saturating_mul(multiplier))
    }
}
