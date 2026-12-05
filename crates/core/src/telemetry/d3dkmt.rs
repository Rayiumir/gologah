// Windows GPU telemetry via D3DKMT — the same interface Task Manager uses.
//
// DXGI enumerates the adapters (giving us a description to match against
// sysinfo's model name and the adapter LUID); D3DKMTQueryStatistics then
// reports per-node running time, from which utilization is derived as
//
//     usage = ΔRunningTime / (Δwallclock × node_count)
//
// Every call failure degrades to `None`, and the Sampler falls back to
// sysinfo for that reading.

use super::{Backend, GpuReading};
use std::time::Instant;
use windows::Win32::Devices::Display::{
    D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYSTATISTICS,
    D3DKMT_QUERYSTATISTICS_QUERY_NODE, D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid,
    D3DKMTQueryStatistics,
};
use windows::Win32::Foundation::{LUID, WIN32_ERROR};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_DESC1, IDXGIFactory1};

pub struct D3dkmt {
    luid: Option<(u32, i32)>,
    adapter: Option<isize>, // D3DKMT_HANDLE once opened
    nodes: u32,
    last: Option<(Instant, u64)>, // (wallclock, running time in 100 ns units)
}

impl D3dkmt {
    pub fn for_model(model: &str) -> Option<Self> {
        let luid = find_adapter_luid(model)?;
        Some(Self {
            luid: Some(luid),
            adapter: None,
            nodes: 0,
            last: None,
        })
    }

    // Open the D3DKMT adapter handle (once). The node count is learned from
    // the adapter query and cached.
    fn open(&mut self) -> Option<isize> {
        if self.adapter.is_some() {
            return self.adapter;
        }
        let (low, high) = self.luid?;
        let mut open = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: LUID {
                LowPart: low,
                HighPart: high,
            },
            ..Default::default()
        };
        // SAFETY: `open` is initialized; on success the API sets hAdapter.
        if unsafe { D3DKMTOpenAdapterFromLuid(&mut open) } != WIN32_ERROR(0) {
            return None;
        }
        self.adapter = Some(open.hAdapter);
        self.adapter
    }

    fn node_count(&mut self) -> u32 {
        if self.nodes > 0 {
            return self.nodes;
        }
        let Some(luid) = self.luid else { return 1 };
        let mut query = D3DKMT_QUERYSTATISTICS {
            AdapterLuid: LUID {
                LowPart: luid.0,
                HighPart: luid.1,
            },
            ..Default::default()
        };
        // SAFETY: `query` is initialized; the API fills the adapter result.
        if unsafe { D3DKMTQueryStatistics(&mut query) } == WIN32_ERROR(0) {
            let nodes = unsafe { query.QueryResult.AdapterInformation.NodeCount };
            if nodes > 0 {
                self.nodes = nodes;
            }
        }
        self.nodes.max(1)
    }
}

// DXGI adapter whose description contains `model`, matched loosely because
// sysinfo trims names ("RTX 4060" vs "NVIDIA GeForce RTX 4060").
fn find_adapter_luid(model: &str) -> Option<(u32, i32)> {
    // SAFETY: factory creation with a valid out value.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let want = tokenize(model);
    let mut index = 0u32;
    loop {
        // SAFETY: index-based enumeration; an error means the list ended.
        let adapter = unsafe { factory.EnumAdapters1(index) }.ok()?;
        let mut desc = DXGI_ADAPTER_DESC1::default();
        // SAFETY: `desc` is a valid out structure.
        if unsafe { adapter.GetDesc1(&mut desc) }.is_ok() {
            let text = desc_text(&desc);
            if contains_sequence(&tokenize(&text), &want) {
                let l = desc.AdapterLuid;
                return Some((l.LowPart, l.HighPart));
            }
        }
        index += 1;
    }
}

fn desc_text(desc: &DXGI_ADAPTER_DESC1) -> String {
    let len = desc
        .Description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(desc.Description.len());
    desc.Description[..len]
        .iter()
        .map(|&c| char::from_u32(c as u32).unwrap_or(' '))
        .collect()
}

// Lowercase word tokens, so matching survives punctuation differences.
fn tokenize(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect()
}

fn contains_sequence(hay: &[String], needle: &[String]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

impl Backend for D3dkmt {
    fn read(&mut self) -> Option<GpuReading> {
        self.open()?;
        let (low, high) = self.luid?;
        let nodes = self.node_count();

        // Running time summed over all nodes of this adapter.
        let mut running: u64 = 0;
        for node in 0..nodes {
            let mut query = D3DKMT_QUERYSTATISTICS {
                AdapterLuid: LUID {
                    LowPart: low,
                    HighPart: high,
                },
                QueryNode: windows::Win32::Devices::Display::D3DKMT_QUERYSTATISTICS_NODE {
                    NodeIndex: node,
                    ..Default::default()
                },
                ..Default::default()
            };
            query.Type = D3DKMT_QUERYSTATISTICS_QUERY_NODE;
            // SAFETY: `query` is initialized for the node query type.
            if unsafe { D3DKMTQueryStatistics(&mut query) } != WIN32_ERROR(0) {
                continue;
            }
            // SAFETY: the result is the node-information variant of the union.
            let info = unsafe { &query.QueryResult.NodeInformation };
            running += u64::from(info.RunningTime);
        }

        let now = Instant::now();
        let usage = self.last.replace((now, running)).and_then(|(t, prev)| {
            let seconds = now.duration_since(t).as_secs_f32().max(0.05) / 10.0;
            Some(
                ((running.saturating_sub(prev)) as f32 / (seconds * f32::from(nodes)) * 100.0)
                    .clamp(0.0, 100.0),
            )
        });

        Some(GpuReading {
            usage,
            ..GpuReading::default()
        })
    }
}

impl Drop for D3dkmt {
    fn drop(&mut self) {
        if let Some(adapter) = self.adapter.take() {
            let mut close = D3DKMT_CLOSEADAPTER { hAdapter: adapter };
            // SAFETY: closing a handle this module opened.
            unsafe { D3DKMTCloseAdapter(&mut close) };
        }
    }
}
