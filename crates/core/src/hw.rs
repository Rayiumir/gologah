// Static hardware detection (what the machine *is*).

use crate::db::{self, Matched};
use serde::Serialize;
use sysinfo::{DiskKind, Disks, Gpus, System};

#[derive(Serialize, Clone, Debug)]
pub struct CpuInfo {
    pub brand: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub max_ghz: f32,
    // Relative gaming index (i7-8700 = 100).
    pub score: u32,
    // Database row it matched, or `None` when the score is an estimate.
    pub matched: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct GpuInfo {
    pub identity: String,
    pub name: String,
    pub vendor: String,
    pub vram_bytes: Option<u64>,
    pub score: Option<u32>,
    pub matched: Option<String>,
    pub integrated: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct DiskInfo {
    pub mount: String,
    pub name: String,
    pub kind: String, // "SSD" | "HDD" | "Unknown"
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub is_system: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct SystemInfo {
    pub os: String,
    pub cpu: CpuInfo,
    pub ram_bytes: u64,
    pub swap_bytes: u64,
    pub gpus: Vec<GpuInfo>,
    pub disks: Vec<DiskInfo>,
    // Battery-powered machine (laptop/handheld): derived from the DMI chassis
    // type on Linux and from battery presence on Windows; `false` when unknown.
    pub laptop: bool,
    // Native resolution of the primary display, when detectable.
    pub display: Option<(u32, u32)>,
}

// Bytes → GiB.
pub fn gib(bytes: u64) -> f64 {
    bytes as f64 / 1024f64.powi(3)
}

// sysinfo probes GPUs through Vulkan, and two threads creating instances at
// once crash some NVIDIA drivers while the ICD is loaded the first time
// (observed as a segfault inside `libvulkan.so.1`). All GPU enumeration and
// refresh in this crate is serialized through this lock.
pub(crate) static GPU_ENUM_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

// User-supplied overrides for when auto-detection guesses wrong.
#[derive(Clone, Debug, Default)]
pub struct Overrides {
    pub cpu: Option<String>,
    pub gpu: Option<String>,
}

impl SystemInfo {
    // The GPU games will most likely run on: best known score, preferring
    // discrete adapters, then largest VRAM.
    pub fn primary_gpu(&self) -> Option<&GpuInfo> {
        self.gpus.iter().max_by_key(|g| {
            (
                g.score.unwrap_or(0),
                !g.integrated,
                g.vram_bytes.unwrap_or(0),
            )
        })
    }

    pub fn system_disk(&self) -> Option<&DiskInfo> {
        self.disks
            .iter()
            .find(|d| d.is_system)
            .or_else(|| self.disks.first())
    }

    pub fn ram_gb(&self) -> f64 {
        gib(self.ram_bytes)
    }
}

pub fn detect(ov: &Overrides) -> SystemInfo {
    let mut sys = System::new().expect("system info");
    sys.refresh_memory();
    sys.refresh_cpu_all();

    let os = format!(
        "{} {}",
        System::name().unwrap_or_else(|_| std::env::consts::OS.into()),
        System::os_version().unwrap_or_default()
    )
    .trim()
    .to_string();

    SystemInfo {
        os,
        cpu: detect_cpu(&sys, ov),
        ram_bytes: sys.total_memory(),
        swap_bytes: sys.total_swap(),
        gpus: detect_gpus(ov),
        disks: detect_disks(),
        laptop: is_portable(),
        display: display_resolution(),
    }
}

// Primary display resolution, best-effort per platform.
// Linux: the largest mode of the connected panel (eDP/LVDS or any connector).
// Windows: GetSystemMetrics for the primary screen.
#[cfg(target_os = "linux")]
fn display_resolution() -> Option<(u32, u32)> {
    let mut best: Option<(u64, (u32, u32))> = None;
    let class = std::path::Path::new("/sys/class/drm");
    let Ok(entries) = std::fs::read_dir(class) else {
        return None;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        // Connectors are `cardN-eDP-1`, `card0-HDMI-A-1`, …; plain `cardN`
        // entries are the render nodes without modes.
        if !name.contains('-') {
            continue;
        }
        let Ok(modes) = std::fs::read_to_string(entry.path().join("modes")) else {
            continue;
        };
        for mode in modes.lines() {
            let Some((w, h)) = mode.trim().split_once('x') else {
                continue;
            };
            let (Ok(w), Ok(h)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>()) else {
                continue;
            };
            let pixels = u64::from(w) * u64::from(h);
            if best.is_none_or(|(p, _)| pixels > p) {
                best = Some((pixels, (w, h)));
            }
        }
    }
    best.map(|(_, size)| size)
}

#[cfg(windows)]
fn display_resolution() -> Option<(u32, u32)> {
    const SM_CXSCREEN: i32 = 0;
    const SM_CYSCREEN: i32 = 1;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
    }
    // SAFETY: a parameterless metric query.
    let (Ok(w), Ok(h)) = (
        u32::try_from(unsafe { GetSystemMetrics(SM_CXSCREEN) }),
        u32::try_from(unsafe { GetSystemMetrics(SM_CYSCREEN) }),
    ) else {
        return None;
    };
    (w > 0 && h > 0).then_some((w, h))
}

#[cfg(not(any(target_os = "linux", windows)))]
fn display_resolution() -> Option<(u32, u32)> {
    None
}

// Best-effort portable-machine detection, one implementation per platform.
// Linux: DMI chassis type (8 portable, 9 laptop, 10 notebook, 11 hand-held,
// 14 sub-notebook, 30 tablet, 31 convertible, 32 detachable).
// Windows: a battery that is neither absent (128) nor unknown (255).
#[cfg(target_os = "linux")]
fn is_portable() -> bool {
    std::fs::read_to_string("/sys/class/dmi/id/chassis_type")
        .ok()
        .and_then(|t| t.trim().parse::<u8>().ok())
        .is_some_and(|t| [8u8, 9, 10, 11, 14, 30, 31, 32].contains(&t))
}

#[cfg(windows)]
fn is_portable() -> bool {
    #[repr(C)]
    struct PowerStatus {
        ac_line: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        _reserved: u8,
        battery_life_time: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemPowerStatus(status: *mut PowerStatus) -> i32;
    }
    // SAFETY: a single out-struct call with no shared state.
    let mut status = PowerStatus {
        ac_line: 0,
        battery_flag: 0,
        battery_life_percent: 0,
        _reserved: 0,
        battery_life_time: 0,
    };
    (unsafe { GetSystemPowerStatus(&mut status) } != 0)
        && ![128u8, 255].contains(&status.battery_flag)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn is_portable() -> bool {
    false
}

fn detect_cpu(sys: &System, ov: &Overrides) -> CpuInfo {
    let detected = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .unwrap_or_default();
    let brand = ov.cpu.clone().unwrap_or(detected);
    let logical = sys.cpus().len().max(1);
    let physical = System::physical_core_count().unwrap_or(logical).max(1);
    let max_ghz = max_cpu_ghz().unwrap_or_else(|| {
        sys.cpus().iter().map(|c| c.frequency()).max().unwrap_or(0) as f32 / 1000.0
    });

    match db::db().cpu(&brand) {
        Some(Matched { key, score }) => CpuInfo {
            brand,
            physical_cores: physical,
            logical_cores: logical,
            max_ghz,
            score,
            matched: Some(key),
        },
        None => CpuInfo {
            score: db::estimate_cpu(&brand)
                .unwrap_or_else(|| estimate_cpu_score(max_ghz, physical)),
            brand,
            physical_cores: physical,
            logical_cores: logical,
            max_ghz,
            matched: None,
        },
    }
}

// Very rough fallback for CPUs missing from the table: clock speed with a
// core-count factor (games scale well up to ~6–8 cores).
fn estimate_cpu_score(ghz: f32, cores: usize) -> u32 {
    let ghz = if ghz > 0.5 { ghz } else { 3.0 };
    let core_factor = (cores.min(8) as f32 / 6.0).clamp(0.4, 1.2);
    (ghz * 25.0 * core_factor).round() as u32
}

#[cfg(target_os = "linux")]
fn max_cpu_ghz() -> Option<f32> {
    let khz: f32 = std::fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq")
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(khz / 1_000_000.0)
}

#[cfg(not(target_os = "linux"))]
fn max_cpu_ghz() -> Option<f32> {
    None
}

fn detect_gpus(ov: &Overrides) -> Vec<GpuInfo> {
    let mut out = Vec::new();
    // The lock guards sysinfo's Vulkan probe, see `GPU_ENUM_LOCK`.
    // `GOLOGAH_NO_SYSINFO_GPU=1` skips the probe entirely for debugging.
    if std::env::var_os("GOLOGAH_NO_SYSINFO_GPU").is_none()
        && let Ok(gpus) = {
            let _guard = GPU_ENUM_LOCK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            Gpus::new_with_refreshed_list()
        }
    {
        for g in &gpus {
            let vendor = g.vendor().unwrap_or("").to_string();
            let name = g
                .model()
                .map(str::to_string)
                .unwrap_or_else(|| vendor.clone());
            if name.is_empty() || is_virtual_adapter(&name) {
                continue;
            }
            let identity = gpu_identity(g.pci(), &vendor, &name);
            out.push(make_gpu(identity, name, vendor, g.total_memory()));
        }
    }
    if let Some(forced) = &ov.gpu {
        let target = out
            .iter()
            .enumerate()
            .filter(|(_, gpu)| !gpu.integrated)
            .max_by_key(|(_, gpu)| (gpu.score.unwrap_or(0), gpu.vram_bytes.unwrap_or(0)))
            .map(|(index, _)| index);
        if let Some(index) = target {
            let identity = out[index].identity.clone();
            let vendor = out[index].vendor.clone();
            let vram = out[index].vram_bytes;
            out[index] = make_gpu(identity, forced.clone(), vendor, vram);
        } else {
            out.insert(
                0,
                make_gpu(
                    format!("manual:{}", forced.to_lowercase()),
                    forced.clone(),
                    String::new(),
                    None,
                ),
            );
        }
    }
    out
}

fn make_gpu(identity: String, name: String, vendor: String, vram: Option<u64>) -> GpuInfo {
    let m = db::db().gpu(&name);
    let lname = name.to_lowercase();
    let integrated = [
        "uhd graphics",
        "hd graphics",
        "iris",
        "vega 8",
        "vega 7",
        "radeon graphics",
        "680m",
        "780m",
        "890m",
        "apple",
    ]
    .iter()
    .any(|k| lname.contains(k))
        || (lname.contains("radeon")
            && !lname.contains("rx")
            && !lname.contains("r9")
            && !lname.contains("pro"));
    GpuInfo {
        identity,
        score: m.as_ref().map(|m| m.score),
        matched: m.map(|m| m.key),
        name,
        vendor,
        vram_bytes: vram.filter(|v| *v > 0),
        integrated,
    }
}

pub fn gpu_identity(pci: &sysinfo::PCI, vendor: &str, model: &str) -> String {
    if pci.domain == u32::MAX && pci.bus == 0xff && pci.device == 0xff && pci.function == 0xff {
        format!(
            "gpu:{}:{}",
            vendor.trim().to_lowercase(),
            model.trim().to_lowercase()
        )
    } else {
        pci.to_string()
    }
}

fn is_virtual_adapter(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "llvmpipe",
        "microsoft basic",
        "virtualbox",
        "vmware",
        "virtio",
        "parsec",
        "qxl",
        "bochs",
    ]
    .iter()
    .any(|k| n.contains(k))
}

fn detect_disks() -> Vec<DiskInfo> {
    let disks =
        Disks::new_with_refreshed_list().unwrap_or_else(|_| Disks::new().expect("disk listing"));
    let mut out: Vec<DiskInfo> = disks
        .iter()
        .filter(|d| {
            d.total_space() > 1 << 30
                && !d.is_removable()
                && is_local_fs(&d.file_system().to_string_lossy())
        })
        .map(|d| {
            let mount = d.mount_point().to_string_lossy().to_string();
            DiskInfo {
                is_system: is_system_mount(&mount),
                name: d.name().to_string_lossy().to_string(),
                kind: match d.kind() {
                    DiskKind::SSD => "SSD",
                    DiskKind::HDD => "HDD",
                    _ => "Unknown",
                }
                .to_string(),
                total_bytes: d.total_space(),
                available_bytes: d.available_space(),
                mount,
            }
        })
        .collect();
    // De-duplicate bind mounts / subvolumes of the same device.
    out.sort_by(|a, b| {
        b.is_system
            .cmp(&a.is_system)
            .then(a.mount.len().cmp(&b.mount.len()))
    });
    let mut seen = std::collections::HashSet::new();
    out.retain(|d| seen.insert((d.name.clone(), d.total_bytes)));
    out
}

// Skip network, virtual and container filesystems that are not real drives.
fn is_local_fs(fs: &str) -> bool {
    let fs = fs.to_lowercase();
    ![
        "fuse", "nfs", "cifs", "smb", "9p", "overlay", "tmpfs", "squashfs", "virtiofs", "afs",
    ]
    .iter()
    .any(|k| fs.contains(k))
}

fn is_system_mount(mount: &str) -> bool {
    if cfg!(windows) {
        let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        mount.to_uppercase().starts_with(&sys_drive.to_uppercase())
    } else {
        mount == "/"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn estimate_is_sane() {
        assert!((80..=120).contains(&estimate_cpu_score(4.0, 6)));
        assert!(estimate_cpu_score(2.0, 2) < 40);
    }

    #[test]
    fn gpu_identity_handles_invalid_apple_pci_addresses() {
        let invalid = sysinfo::PCI {
            domain: u32::MAX,
            bus: 0xff,
            device: 0xff,
            function: 0xff,
        };
        assert_eq!(
            gpu_identity(&invalid, "Apple", "M3 Pro"),
            "gpu:apple:m3 pro"
        );
        let valid = sysinfo::PCI {
            domain: 0,
            bus: 3,
            device: 0,
            function: 0,
        };
        assert_eq!(gpu_identity(&valid, "NVIDIA", "RTX 4070"), "0000:03:00.0");
    }
}
