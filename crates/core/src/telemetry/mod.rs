// Native GPU telemetry.
//
// `sysinfo` only exposes GPU load for a few adapters, and never temperature,
// power or clocks. This module asks the real sources instead, per adapter:
//
// - NVIDIA anywhere: NVML, loaded at runtime with `dlopen`/`LoadLibrary` so a
//   clean build needs no NVIDIA SDK and machines without the driver just
//   fall back (see [`nvml`]).
// - Linux amdgpu/Intel: the kernel's DRM sysfs interface (see [`drm`]).
// - Windows: D3DKMT query statistics, the same source Task Manager uses
//   (see [`d3dkmt`]).
//
// Every backend is best-effort: `read` returns `None` for values it cannot
// get, and [`Telemetry`] never fails to construct.

use std::path::PathBuf;

#[cfg(windows)]
pub mod d3dkmt;
pub mod drm;
pub mod nvml;
pub mod sysinfo;

pub use sysinfo::{adapters_from_sysinfo, sysinfo_identity};

// One reading from one adapter. Every field is optional: backends report only
// what the hardware and driver actually expose.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuReading {
    pub usage: Option<f32>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
    pub clock_mhz: Option<f32>,
}

impl GpuReading {
    // VRAM fill level in percent, when both sides are known.
    pub fn vram_pct(&self) -> Option<f32> {
        match (self.vram_used, self.vram_total) {
            (Some(used), Some(total)) if total > 0 => Some(used as f32 / total as f32 * 100.0),
            _ => None,
        }
    }
}

// One adapter to watch. `identity` matches `crate::hw::gpu_identity`, so the
// app can pick an adapter by its stable id and telemetry follows along.
#[derive(Clone, Debug)]
pub struct Adapter {
    pub identity: String,
    pub pci: Option<String>, // "0000:03:00.0", when the kernel exposed it
    pub vendor: String,
    pub model: String,
    pub is_nvidia: bool,
}

pub(crate) trait Backend: Send {
    // `None` when this reading failed entirely; fields stay `None` when a
    // single value is unavailable.
    fn read(&mut self) -> Option<GpuReading>;
}

pub struct Telemetry {
    backends: Vec<(String, Box<dyn Backend>)>,
}

impl Telemetry {
    // Build the best backend available for every adapter. Adapters without a
    // native backend fall back to sysinfo's readings inside `Sampler`.
    // `GOLOGAH_DISABLE_NATIVE_GPU=1` opts out entirely, in case a driver
    // library misbehaves when loaded into the running app.
    pub fn detect(adapters: &[Adapter]) -> Self {
        let mut backends = Vec::new();
        if std::env::var_os("GOLOGAH_DISABLE_NATIVE_GPU").is_some_and(|v| v == "1") {
            return Self { backends };
        }
        for a in adapters {
            if a.is_nvidia
                && let Some(b) = nvml::Nvml::for_pci(a.pci.as_deref())
            {
                backends.push((a.identity.clone(), Box::new(b) as Box<dyn Backend>));
                continue;
            }
            #[cfg(target_os = "linux")]
            {
                if let Some(pci) = &a.pci
                    && let Some(b) = drm::Drm::for_pci(pci)
                {
                    backends.push((a.identity.clone(), Box::new(b) as Box<dyn Backend>));
                    continue;
                }
            }
            #[cfg(windows)]
            {
                // D3DKMT covers all vendors; the adapter must be found by name
                // because DXGI descriptions and sysinfo models differ slightly.
                if let Some(b) = d3dkmt::D3dkmt::for_model(&a.model) {
                    backends.push((a.identity.clone(), Box::new(b) as Box<dyn Backend>));
                    continue;
                }
            }
            // No native backend: sysinfo remains the fallback for this adapter.
        }
        Self { backends }
    }

    // Read one adapter's native telemetry, if a backend exists for it.
    pub fn read(&mut self, identity: &str) -> Option<GpuReading> {
        let (_, backend) = self.backends.iter_mut().find(|(id, _)| id == identity)?;
        backend.read()
    }

    pub fn has_backend(&self, identity: &str) -> bool {
        self.backends.iter().any(|(id, _)| id == identity)
    }
}

// Format a PCI address the way NVML and sysfs spell it: `0000:03:00.0`.
pub(crate) fn pci_string(domain: u32, bus: u32, device: u32, function: u32) -> String {
    format!("{domain:04x}:{bus:02x}:{device:02x}.{function:x}")
}

// Best-effort driver "model file" read used by the Linux backends.
pub(crate) fn read_sys_u64(path: &PathBuf) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(identity: &str, pci: Option<&str>, nvidia: bool) -> Adapter {
        Adapter {
            identity: identity.into(),
            pci: pci.map(str::to_string),
            vendor: if nvidia {
                "NVIDIA".into()
            } else {
                String::new()
            },
            model: if nvidia {
                "RTX 4060".into()
            } else {
                "AMD Radeon".into()
            },
            is_nvidia: nvidia,
        }
    }

    #[test]
    fn detect_never_fails_and_falls_back() {
        // No NVIDIA driver and no DRM files in the test environment: every
        // adapter must simply have no native backend instead of panicking.
        let t = Telemetry::detect(&[
            adapter("a", Some("0000:aa:00.0"), false),
            adapter("b", Some("0000:bb:00.0"), true),
            adapter("c", None, true),
        ]);
        assert!(!t.has_backend("a"));
        assert!(!t.has_backend("c")); // no PCI address, nothing to ask NVML about
        // NVML only backs the NVIDIA adapter when the driver library loads.
        assert_eq!(t.has_backend("b"), nvml::Nvml::global().is_ok());
    }

    #[test]
    fn pci_string_formats_like_the_kernel() {
        assert_eq!(pci_string(0, 3, 0, 0), "0000:03:00.0");
        assert_eq!(pci_string(0x1002, 0x0b, 0, 0), "1002:0b:00.0");
    }
}
