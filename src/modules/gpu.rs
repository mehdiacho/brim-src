//! GPU: how busy the graphics card is and how much of its memory is in use, from the same
//! performance counters Task Manager reads (`GPU Engine` and `GPU Adapter Memory`). DXGI's
//! memory numbers are only the calling process's, so they aren't used. The counter query is
//! opened when the module is turned on and closed when it's dropped.

use windows::Win32::System::Performance::*;
use windows::core::{PCWSTR, w};

use super::{Face, Module, bright, dim};

pub struct Gpu {
    query: PDH_HQUERY,
    engines: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
    busy: Option<u32>,
    used: String,
}

impl Gpu {
    pub fn new() -> Self {
        let (mut query, mut engines, mut memory) = (PDH_HQUERY::default(), PDH_HCOUNTER::default(), PDH_HCOUNTER::default());
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) == 0 {
                // Every instance of each; they're listed again at each collect.
                PdhAddEnglishCounterW(query, w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut engines);
                PdhAddEnglishCounterW(query, w!(r"\GPU Adapter Memory(*)\Dedicated Usage"), 0, &mut memory);
                PdhCollectQueryData(query);
            }
        }
        Self { query, engines, memory, busy: None, used: String::new() }
    }
}

/// (instance name, value) for every instance of `counter`, as of the last collect.
fn instances(counter: PDH_HCOUNTER) -> Option<Vec<(String, f64)>> {
    unsafe {
        if counter.is_invalid() {
            return None;
        }
        let (mut size, mut count) = (0u32, 0u32);
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None) != PDH_MORE_DATA {
            return None;
        }
        // Room for the items and the names they point at, in u64s to keep it aligned.
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) != 0 {
            return None;
        }
        let items = std::slice::from_raw_parts(items, count as usize);
        Some(items.iter().filter(|i| i.FmtValue.CStatus == 0).map(|i| (i.szName.to_string().unwrap_or_default(), i.FmtValue.Anonymous.doubleValue)).collect())
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        if !self.query.is_invalid() {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}

/// Dedicated memory in use on the card that uses the most: one instance per adapter.
pub fn most_used(items: &[(String, f64)]) -> u64 {
    items.iter().map(|i| i.1).fold(0.0, f64::max) as u64
}

/// The busiest engine's load in whole percent. Each instance is one process on one engine
/// (`pid_12_luid_0x0_0x1_phys_0_eng_3_engtype_3D`); an engine's load is the sum over its
/// processes, and the card is as busy as its busiest engine, as in Task Manager.
pub fn busiest(items: &[(String, f64)]) -> u32 {
    let mut engines: Vec<(&str, f64)> = Vec::new();
    for (name, v) in items {
        let engine = name.find("_luid_").map_or(name.as_str(), |i| &name[i..]);
        match engines.iter_mut().find(|e| e.0 == engine) {
            Some(e) => e.1 += v,
            None => engines.push((engine, *v)),
        }
    }
    engines.iter().map(|e| e.1).fold(0.0, f64::max).round().clamp(0.0, 100.0) as u32
}

/// Bytes, short: `850M`, `2.1G`, `12G`.
pub fn size_text(bytes: u64) -> String {
    let g = bytes as f64 / 1e9;
    if g < 0.995 {
        format!("{:.0}M", bytes as f64 / 1e6)
    } else if g < 9.95 {
        format!("{g:.1}G")
    } else {
        format!("{g:.0}G")
    }
}

impl Module for Gpu {
    fn poll(&mut self) -> bool {
        let collected = !self.query.is_invalid() && unsafe { PdhCollectQueryData(self.query) } == 0;
        let busy = collected.then(|| instances(self.engines)).flatten().map(|items| busiest(&items));
        let used = collected.then(|| instances(self.memory)).flatten().filter(|items| !items.is_empty()).map(|items| size_text(most_used(&items)));
        let (busy, used) = (busy.or(self.busy), used.unwrap_or_else(|| self.used.clone()));
        let changed = busy != self.busy || used != self.used;
        (self.busy, self.used) = (busy, used);
        changed
    }

    fn face(&self) -> Face {
        let mut face = vec![dim("GPU"), bright(self.busy.map_or("\u{2013}".into(), |b| format!("{b}%")))];
        if !self.used.is_empty() {
            face.extend([dim("VRAM"), bright(self.used.clone())]);
        }
        face
    }

    fn room(&self) -> Face {
        vec![dim("GPU"), bright("100%"), dim("VRAM"), bright("8.8G")]
    }

    fn note(&self) -> Option<String> {
        self.engines.is_invalid().then(|| "Windows' GPU counters aren't available".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_busiest_engine_sums_its_processes() {
        let i = |n: &str, v: f64| (n.to_string(), v);
        let items = [
            i("pid_10_luid_0x0_0xD1_phys_0_eng_0_engtype_3D", 20.0),
            i("pid_22_luid_0x0_0xD1_phys_0_eng_0_engtype_3D", 15.4),
            i("pid_10_luid_0x0_0xD1_phys_0_eng_4_engtype_VideoDecode", 30.0),
            i("pid_10_luid_0x0_0xE2_phys_0_eng_0_engtype_3D", 5.0),
        ];
        assert_eq!(busiest(&items), 35);
        assert_eq!(busiest(&[]), 0);
        assert_eq!(busiest(&[i("pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 140.0)]), 100);
    }

    #[test]
    fn memory_is_the_fullest_card() {
        let i = |n: &str, v: f64| (n.to_string(), v);
        assert_eq!(most_used(&[i("luid_0x0_0xD1_phys_0", 2.1e9), i("luid_0x0_0xE2_phys_0", 3.0e8)]), 2_100_000_000);
        assert_eq!(most_used(&[]), 0);
    }

    #[test]
    fn sizes_read_short() {
        assert_eq!([size_text(850_000_000), size_text(2_140_000_000), size_text(12_400_000_000)], ["850M", "2.1G", "12G"]);
    }
}
