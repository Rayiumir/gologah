// sysinfo-derived helpers shared by the Sampler: adapter enumeration and
// identity strings. `sysinfo` itself remains the fallback reading source for
// adapters without a native backend.

use super::{Adapter, pci_string};
use sysinfo::Gpus;

// Helper for the Sampler: the identity string sysinfo's PCI data produces.
// Delegates to `hw::gpu_identity` so both paths spell identities identically.
pub fn sysinfo_identity(pci: &sysinfo::PCI, vendor: &str, model: &str) -> String {
    crate::hw::gpu_identity(pci, vendor, model)
}

// Adapter list derived from sysinfo's enumeration, used to seed Telemetry.
pub fn adapters_from_sysinfo(gpus: &Gpus) -> Vec<Adapter> {
    gpus.iter()
        .filter_map(|g| {
            let vendor = g.vendor().unwrap_or("").to_string();
            let model = g
                .model()
                .map(str::to_string)
                .unwrap_or_else(|| vendor.clone());
            if model.is_empty() {
                return None;
            }
            let pci = g.pci();
            let pci_addr = (pci.domain != u32::MAX)
                .then(|| pci_string(pci.domain, pci.bus, pci.device, pci.function));
            let lower = model.to_lowercase();
            Some(Adapter {
                identity: sysinfo_identity(pci, &vendor, &model),
                pci: pci_addr,
                is_nvidia: vendor.eq_ignore_ascii_case("nvidia") || lower.contains("nvidia"),
                vendor,
                model,
            })
        })
        .collect()
}
