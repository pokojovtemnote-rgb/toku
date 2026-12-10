use std::collections::HashMap;
use std::mem::size_of;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

use windows::core::{w, PCWSTR};
use windows::Win32::System::Performance::{
    PdhAddCounterW, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetCounterInfoW,
    PdhGetFormattedCounterArrayW, PdhOpenQueryW, PdhRemoveCounter, PDH_COUNTER_INFO_W,
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_LARGE,
    PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::hardware::GpuProbe;

#[derive(Default)]
pub(super) struct Usage {
    pub dedicated: HashMap<String, u64>,
    pub shared: HashMap<String, u64>,
}

struct Query(PDH_HQUERY);

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.0) };
    }
}

impl Query {
    fn open() -> Option<Self> {
        let mut raw = PDH_HQUERY::default();
        (unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut raw) } == 0).then_some(Self(raw))
    }

    fn add(&self, english: PCWSTR) -> Option<PDH_HCOUNTER> {
        let mut translator = PDH_HCOUNTER::default();
        if unsafe { PdhAddEnglishCounterW(self.0, english, 0, &mut translator) } != 0 {
            return None;
        }
        // Resolve localized object/counter names, retaining the wildcard for the array API.
        let mut bytes = 0;
        let result = if unsafe { PdhGetCounterInfoW(translator, 0, &mut bytes, None) }
            == PDH_MORE_DATA
        {
            let mut storage = vec![
                PDH_COUNTER_INFO_W::default();
                (bytes as usize).div_ceil(size_of::<PDH_COUNTER_INFO_W>())
            ];
            let buffer = storage.as_mut_ptr();
            if unsafe { PdhGetCounterInfoW(translator, 0, &mut bytes, Some(buffer)) } == 0 {
                let mut counter = PDH_HCOUNTER::default();
                let path = PCWSTR(storage[0].szFullPath.0);
                (unsafe { PdhAddCounterW(self.0, path, 0, &mut counter) } == 0).then_some(counter)
            } else {
                None
            }
        } else {
            None
        };
        unsafe { PdhRemoveCounter(translator) };
        result
    }
}

pub(super) fn sample() -> Usage {
    let Some(query) = Query::open() else {
        return Usage::default();
    };
    let dedicated = query.add(w!("\\GPU Adapter Memory(*)\\Dedicated Usage"));
    let shared = query.add(w!("\\GPU Adapter Memory(*)\\Shared Usage"));
    if unsafe { PdhCollectQueryData(query.0) } != 0 {
        return Usage::default();
    }
    Usage {
        dedicated: dedicated.map(read_counter).unwrap_or_default(),
        shared: shared.map(read_counter).unwrap_or_default(),
    }
}

fn read_counter(counter: PDH_HCOUNTER) -> HashMap<String, u64> {
    let mut usage = HashMap::<String, u64>::new();
    let mut bytes = 0;
    let mut count = 0;
    if unsafe { PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &mut bytes, &mut count, None) }
        != PDH_MORE_DATA
    {
        return usage;
    }
    let mut storage = vec![
        PDH_FMT_COUNTERVALUE_ITEM_W::default();
        (bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>())
    ];
    if unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_LARGE,
            &mut bytes,
            &mut count,
            Some(storage.as_mut_ptr()),
        )
    } != 0
    {
        return usage;
    }
    for item in storage.iter().take(count as usize) {
        if !matches!(
            item.FmtValue.CStatus,
            PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
        ) {
            continue;
        }
        if item.szName.is_null() {
            continue;
        }
        let Ok(name) = (unsafe { item.szName.to_string() }) else {
            continue;
        };
        let Some((id, _)) = name.split_once("_phys_") else {
            continue;
        };
        let Ok(bytes) = u64::try_from(unsafe { item.FmtValue.Anonymous.largeValue }) else {
            continue;
        };
        let total = usage.entry(id.to_ascii_lowercase()).or_default();
        *total = total.saturating_add(bytes);
    }
    usage
}

pub(super) fn fill_nvidia_fallback(probes: &mut [GpuProbe]) {
    // When GPU Adapter Memory counters are unavailable, NVML reports adapter-wide
    // framebuffer use. Accept it only for an unambiguous single NVIDIA adapter.
    let mut nvidia = probes
        .iter_mut()
        .filter(|gpu| gpu.vendor_id == 0x10de && !gpu.software);
    let Some(gpu) = nvidia.next() else {
        return;
    };
    if gpu.dedicated_used_bytes.is_some() || nvidia.next().is_some() {
        return;
    }
    let Some(system_root) = std::env::var_os("SystemRoot") else {
        return;
    };
    let path = PathBuf::from(system_root)
        .join("System32")
        .join("nvidia-smi.exe");
    let Ok(output) = Command::new(path)
        .args(["--query-gpu=memory.used", "--format=csv,noheader,nounits"])
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()
    else {
        return;
    };
    if output.status.success() {
        gpu.dedicated_used_bytes = String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u64>()
            .ok()
            .map(|mib| mib.saturating_mul(1 << 20));
    }
}
