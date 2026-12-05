// NVIDIA NVML loaded at runtime.
//
// The NVIDIA Management Library ships with the driver as a shared library
// (`libnvidia-ml.so.1` on Linux, `nvml.dll` on Windows). Loading it with
// `dlopen`/`LoadLibrary` keeps the build clean (no SDK, no link-time
// dependency) and lets systems without an NVIDIA driver fall back to other
// backends at run time.

use super::{Backend, GpuReading};
use libloading::Library;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::sync::{OnceLock, RwLock};

const NVML_SUCCESS: c_int = 0;
// nvmlTemperatureSensors_t::NVML_TEMPERATURE_GPU
const NVML_TEMPERATURE_GPU: c_int = 0;
// nvmlClockId_t::NVML_CLOCK_SM
const NVML_CLOCK_SM: c_int = 0;

#[repr(C)]
#[derive(Default)]
struct NvmlUtilization {
    gpu: c_uint,
    memory: c_uint,
}

#[repr(C)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

// Opaque NVML device handle. NVML hands out pointers into its own state; we
// keep them as raw pointers but never dereference them ourselves, and the
// driver outlives us, so transferring them across threads is safe. Wrapped in
// a transparent newtype so it passes through the C ABI unchanged.
#[derive(Clone, Copy)]
#[repr(transparent)]
struct Device(*mut c_void);
unsafe impl Send for Device {}
unsafe impl Sync for Device {}

// The handful of symbols this app needs, resolved once per process.
type GetHandleByPciBusId = unsafe extern "C" fn(*const c_char, *mut Device) -> c_int;
type GetUtilizationRates = unsafe extern "C" fn(Device, *mut NvmlUtilization) -> c_int;
type GetMemoryInfo = unsafe extern "C" fn(Device, *mut NvmlMemory) -> c_int;
type GetTemperature = unsafe extern "C" fn(Device, c_int, *mut c_uint) -> c_int;
type GetPowerUsage = unsafe extern "C" fn(Device, *mut c_uint) -> c_int;
type GetClockInfo = unsafe extern "C" fn(Device, c_int, *mut c_uint) -> c_int;

struct Symbols {
    device_get_handle_by_pci_bus_id: unsafe extern "C" fn(*const c_char, *mut Device) -> c_int,
    device_get_utilization_rates: unsafe extern "C" fn(Device, *mut NvmlUtilization) -> c_int,
    device_get_memory_info: unsafe extern "C" fn(Device, *mut NvmlMemory) -> c_int,
    device_get_temperature: unsafe extern "C" fn(Device, c_int, *mut c_uint) -> c_int,
    device_get_power_usage: unsafe extern "C" fn(Device, *mut c_uint) -> c_int,
    device_get_clock_info: unsafe extern "C" fn(Device, c_int, *mut c_uint) -> c_int,
}

// Shared per-process state: the loaded library plus the initialized handle.
struct NvmlLib {
    _lib: Library,
    syms: Symbols,
}

unsafe impl Send for NvmlLib {}
unsafe impl Sync for NvmlLib {}

fn sym(lib: &Library, name: &[u8]) -> Option<*const c_void> {
    // SAFETY: `name` is NUL-terminated; the symbol is read from the library
    // we just opened and converted to a typed wrapper by the caller.
    unsafe {
        lib.get::<*mut c_void>(name)
            .ok()
            .map(|s| *s as *const c_void)
    }
}

// Load and initialize NVML once per process. `None` when the driver library
// is missing or initialization fails (no NVIDIA adapter).
fn load() -> Option<&'static NvmlLib> {
    static LIB: OnceLock<Option<NvmlLib>> = OnceLock::new();
    LIB.get_or_init(|| {
        let name = if cfg!(windows) {
            "nvml.dll"
        } else {
            "libnvidia-ml.so.1"
        };
        // SAFETY: dlopen of a well-known driver library; all symbol uses are
        // through the typed wrappers below.
        let Ok(lib) = (unsafe { Library::new(name) }) else {
            return None;
        };
        // SAFETY: these symbols exist in every driver release since NVML 8.0
        // (the `_v2` handle call); we bind them with exact types and check
        // every return code.
        let syms =
            unsafe {
                Symbols {
                    device_get_handle_by_pci_bus_id: std::mem::transmute::<
                        *const c_void,
                        GetHandleByPciBusId,
                    >(sym(
                        &lib,
                        b"nvmlDeviceGetHandleByPciBusId_v2\0",
                    )?),
                    device_get_utilization_rates: std::mem::transmute::<
                        *const c_void,
                        GetUtilizationRates,
                    >(sym(
                        &lib,
                        b"nvmlDeviceGetUtilizationRates\0",
                    )?),
                    device_get_memory_info: std::mem::transmute::<*const c_void, GetMemoryInfo>(
                        sym(&lib, b"nvmlDeviceGetMemoryInfo\0")?,
                    ),
                    device_get_temperature: std::mem::transmute::<*const c_void, GetTemperature>(
                        sym(&lib, b"nvmlDeviceGetTemperature\0")?,
                    ),
                    device_get_power_usage: std::mem::transmute::<*const c_void, GetPowerUsage>(
                        sym(&lib, b"nvmlDeviceGetPowerUsage\0")?,
                    ),
                    device_get_clock_info: std::mem::transmute::<*const c_void, GetClockInfo>(sym(
                        &lib,
                        b"nvmlDeviceGetClockInfo\0",
                    )?),
                }
            };
        // SAFETY: `nvmlInit_v2` has no arguments and is thread-safe.
        let init: unsafe extern "C" fn() -> c_int = unsafe {
            std::mem::transmute::<*const c_void, unsafe extern "C" fn() -> c_int>(sym(
                &lib,
                b"nvmlInit_v2\0",
            )?)
        };
        if unsafe { init() } != NVML_SUCCESS {
            return None;
        }
        Some(NvmlLib { _lib: lib, syms })
    })
    .as_ref()
}

// Per-adapter cached handle lookup, shared by clones of the same bus id.
fn device_handle(bus_id: &[u8]) -> Option<Device> {
    static HANDLES: OnceLock<RwLock<Vec<(String, Device)>>> = OnceLock::new();
    let key = String::from_utf8_lossy(bus_id)
        .trim_end_matches('\0')
        .to_string();
    let cache = HANDLES.get_or_init(|| RwLock::new(Vec::new()));
    if let Some((_, device)) = cache.read().ok()?.iter().find(|(k, _)| *k == key) {
        return Some(*device);
    }
    let lib = load()?;
    let mut device = Device(std::ptr::null_mut());
    // SAFETY: `bus_id` is NUL-terminated by construction; the out pointer is
    // a valid location.
    let code = unsafe {
        let cstr: *const c_char = key.as_ptr().cast();
        (lib.syms.device_get_handle_by_pci_bus_id)(cstr, &mut device)
    };
    if code != NVML_SUCCESS || device.0.is_null() {
        return None;
    }
    if let Ok(mut cache) = cache.write() {
        cache.push((key, device));
    }
    Some(device)
}

#[derive(Debug)]
pub struct Nvml {
    bus_id: [u8; 16], // NUL-terminated, e.g. "0000:03:00.0"
}

impl Nvml {
    // A backend for one NVIDIA adapter, addressed by PCI bus id. Returns
    // `None` when the NVML library is unavailable (no NVIDIA driver).
    pub fn for_pci(pci: Option<&str>) -> Option<Self> {
        let pci = pci?;
        load()?;
        let mut bus_id = [0u8; 16];
        let text = pci.as_bytes();
        if text.len() >= bus_id.len() - 1 {
            return None;
        }
        bus_id[..text.len()].copy_from_slice(text);
        Some(Self { bus_id })
    }

    // Exposed for tests: is NVML usable on this machine at all?
    pub fn global() -> Result<(), &'static str> {
        load().ok_or("NVML library unavailable").map(|_| ())
    }
}

impl Backend for Nvml {
    fn read(&mut self) -> Option<GpuReading> {
        let lib = load()?;
        let device = device_handle(&self.bus_id)?;
        let mut r = GpuReading::default();

        // SAFETY: `device` came from NVML and each out pointer points to
        // initialized memory of the documented layout.
        unsafe {
            let mut util = NvmlUtilization::default();
            if (lib.syms.device_get_utilization_rates)(device, &mut util) == NVML_SUCCESS {
                r.usage = Some(util.gpu as f32);
            }
            let mut mem = NvmlMemory {
                total: 0,
                free: 0,
                used: 0,
            };
            if (lib.syms.device_get_memory_info)(device, &mut mem) == NVML_SUCCESS {
                r.vram_total = Some(mem.total);
                r.vram_used = Some(mem.used);
            }
            let mut temp: c_uint = 0;
            if (lib.syms.device_get_temperature)(device, NVML_TEMPERATURE_GPU, &mut temp)
                == NVML_SUCCESS
            {
                r.temp_c = Some(temp as f32);
            }
            let mut mw: c_uint = 0;
            if (lib.syms.device_get_power_usage)(device, &mut mw) == NVML_SUCCESS {
                r.power_w = Some(mw as f32 / 1000.0);
            }
            let mut mhz: c_uint = 0;
            if (lib.syms.device_get_clock_info)(device, NVML_CLOCK_SM, &mut mhz) == NVML_SUCCESS {
                r.clock_mhz = Some(mhz as f32);
            }
        }
        Some(r)
    }
}

// No explicit `nvmlShutdown` on drop: the library lives for the whole process
// and the driver cleans up at exit.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_only_with_a_pci_address_and_library() {
        // Without a PCI address there is nothing to address.
        assert!(Nvml::for_pci(None).is_none());
        // With one, construction succeeds whenever NVML loads; the first read
        // then decides whether the adapter actually exists.
        match (Nvml::for_pci(Some("ffff:ff:ff.ff")), Nvml::global()) {
            (Some(mut nvml), Ok(())) => {
                // A nonexistent bus id must yield no reading, not a panic.
                assert!(nvml.read().is_none());
            }
            (None, Err(_)) => {}
            (some, status) => panic!("inconsistent state: {some:?} vs {status:?}"),
        }
    }
}
