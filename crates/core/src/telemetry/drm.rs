// Linux DRM sysfs telemetry for amdgpu and Intel drivers.
//
// The kernel exposes per-adapter files under `/sys/class/drm/cardN/device/`
// (and hwmon subdirectories). Everything here is plain file reads: no root,
// no extra libraries. NVIDIA's proprietary driver does not publish these
// files, which is why NVIDIA adapters prefer the NVML backend instead.

use super::{Backend, GpuReading, read_sys_u64};
use std::path::{Path, PathBuf};

// One candidate file per metric; the first readable one wins.
const BUSY_PATHS: [&str; 4] = [
    "device/gpu_busy_percent", // amdgpu
    "gt/gt0/gpu_busy_percent", // newer i915/xe
    "device/gt/gt0/gpu_busy_percent",
    "gpu_busy_percent",
];
const FREQ_PATHS: [&str; 5] = [
    "device/freq1_current", // i915/xe, kHz
    "gt/gt0/cur_freq_mhz",  // newer i915/xe, MHz
    "device/gt/gt0/cur_freq_mhz",
    "device/gt_cur_freq_mhz",
    "device/pp_dpm_sclk", // amdgpu, the `*` line is current
];
const VRAM_USED: [&str; 2] = ["device/mem_info_vram_used", "mem_info_vram_used"];
const VRAM_TOTAL: [&str; 2] = ["device/mem_info_vram_total", "mem_info_vram_total"];

pub struct Drm {
    card: PathBuf, // e.g. /sys/class/drm/card1
}

impl Drm {
    // Find the cardX directory whose device backs `pci` (e.g. "0000:03:00.0").
    pub fn for_pci(pci: &str) -> Option<Self> {
        let class = Path::new("/sys/class/drm");
        let mut cards: Vec<PathBuf> = std::fs::read_dir(class)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with("card") && n[4..].chars().all(|c| c.is_ascii_digit())
                })
            })
            .collect();
        cards.sort();
        for card in cards {
            // `device` is a symlink to the PCI device directory, whose real
            // path ends with the PCI address.
            let device = card.join("device");
            if let Ok(real) = std::fs::canonicalize(&device)
                && real.to_string_lossy().ends_with(pci)
            {
                return Some(Self { card });
            }
        }
        None
    }

    fn read_first(&self, candidates: &[&str]) -> Option<String> {
        candidates
            .iter()
            .find_map(|c| std::fs::read_to_string(self.card.join(c)).ok())
            .map(|s| s.trim().to_string())
    }

    fn hwmon_value(&self, names: &[&str]) -> Option<u64> {
        let hwmon = self.card.join("device/hwmon");
        let dir = std::fs::read_dir(hwmon)
            .or_else(|_| std::fs::read_dir(self.card.join("hwmon")))
            .ok()?;
        for entry in dir.flatten() {
            for name in names {
                if let Some(v) = read_sys_u64(&entry.path().join(name)) {
                    return Some(v);
                }
            }
        }
        None
    }
}

impl Backend for Drm {
    fn read(&mut self) -> Option<GpuReading> {
        let mut r = GpuReading::default();

        if let Some(s) = self.read_first(&BUSY_PATHS) {
            r.usage = s.parse().ok();
        }
        if let (Some(used), Some(total)) = (
            self.read_first(&VRAM_USED)
                .and_then(|s| s.parse::<u64>().ok()),
            self.read_first(&VRAM_TOTAL)
                .and_then(|s| s.parse::<u64>().ok()),
        ) {
            r.vram_used = Some(used);
            r.vram_total = Some(total);
        }

        // hwmon: millidegrees Celsius, microwatts.
        if let Some(millis) = self.hwmon_value(&["temp1_input"]) {
            r.temp_c = Some(millis as f32 / 1000.0);
        }
        if let Some(microwatts) = self.hwmon_value(&["power1_average"]) {
            r.power_w = Some(microwatts as f32 / 1_000_000.0);
        }

        if let Some(text) = self.read_first(&FREQ_PATHS) {
            r.clock_mhz = if text.contains("Mhz") || text.contains("MHz") {
                // pp_dpm_sclk: "  2: 2200Mhz *" — the starred level runs now.
                text.lines().find(|l| l.contains('*')).and_then(digits_mhz)
            } else {
                digits_mhz(&text)
            };
        }
        Some(r)
    }
}

// First plausible MHz number in a string (values between 10 MHz and 8 GHz).
fn digits_mhz(s: &str) -> Option<f32> {
    s.split(|c: char| !c.is_ascii_digit() && c != '.')
        .filter_map(|t| t.parse::<f32>().ok())
        .find(|v| (10.0..=8000.0).contains(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_current_sclk_level() {
        assert_eq!(digits_mhz("  3: 2200Mhz *"), Some(2200.0));
        assert_eq!(digits_mhz("1665"), Some(1665.0));
        // A DDR clock or a percentage is not a core clock.
        assert_eq!(digits_mhz("0"), None);
        assert_eq!(digits_mhz("no digits"), None);
    }

    #[test]
    fn no_card_matches_a_bogus_pci_address() {
        assert!(Drm::for_pci("ffff:ff:ff.ff").is_none());
    }
}
