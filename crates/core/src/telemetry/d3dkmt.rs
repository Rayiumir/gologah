// Windows GPU telemetry via D3DKMT — the same interface Task Manager uses.
//
// DXGI enumerates the adapters (giving us a description to match against
// sysinfo's model name and the adapter LUID); D3DKMTQueryStatistics then
// reports per-node running time, from which utilization is derived as
//
//     usage = ΔRunningTime / (Δwallclock × node_count)
//
// RunningTime is a wall-clock sum accumulated by the scheduler, sampled
// process-wide (hProcess = NULL), so the delta over one second divided by the
// elapsed time gives the fraction of time any engine was running.
//
// Every call failure degrades to `None`, and the Sampler falls back to
// sysinfo for that reading.

use super::{Backend, GpuReading};
use std::time::Instant;
use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYSTATISTICS,
    D3DKMT_QUERYSTATISTICS_ADAPTER, D3DKMT_QUERYSTATISTICS_NODE, D3DKMT_QUERYSTATISTICS_QUERY_NODE,
    D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryStatistics,
};
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_DESC1, IDXGIFactory1};

pub struct D3dkmt {
    luid: Option<(u32, i32)>,
    adapter: Option<u32>, // D3DKMT_HANDLE once opened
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
    fn open(&mut self) -> Option<u32> {
        if self.adapter.is_some() {
            return self.adapter;
        }
        let (low, high) = self.luid?;
        let mut open = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: LUID {
                LowPart: low,
                HighPart: high,
            },
            hAdapter: 0,
        };
        // SAFETY: `open` is initialized; on success the API sets hAdapter.
        let status = unsafe { D3DKMTOpenAdapterFromLuid(&mut open) };
        if !status.is_ok() {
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
        let query = D3DKMT_QUERYSTATISTICS {
            Type: D3DKMT_QUERYSTATISTICS_ADAPTER,
            AdapterLuid: LUID {
                LowPart: luid.0,
                HighPart: luid.1,
            },
            ..Default::default()
        };
        // SAFETY: `query` is initialized; the API fills the adapter result.
        let status = unsafe { D3DKMTQueryStatistics(&query) };
        if status.is_ok() {
            // SAFETY: the result is the adapter-information variant.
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
    // SAFETY: factory creation with a typed out value.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let want = tokenize(model);
    let mut index = 0u32;
    loop {
        // SAFETY: index-based enumeration; an error means the list ended.
        let adapter = unsafe { factory.EnumAdapters1(index) }.ok()?;
        // SAFETY: `desc` is a valid out structure.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            index += 1;
            continue;
        };
        if contains_sequence(&tokenize(&desc_text(&desc)), &want) {
            let l = desc.AdapterLuid;
            return Some((l.LowPart, l.HighPart));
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
        .map(str::to_string)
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
        let mut readable = false;
        for node in 0..nodes {
            let mut query = D3DKMT_QUERYSTATISTICS {
                Type: D3DKMT_QUERYSTATISTICS_NODE,
                AdapterLuid: LUID {
                    LowPart: low,
                    HighPart: high,
                },
                ..Default::default()
            };
            // Assigning a union member is safe; reading the matching variant
            // below is what needs `unsafe`.
            query.Anonymous.QueryNode = D3DKMT_QUERYSTATISTICS_QUERY_NODE { NodeId: node };
            // SAFETY: `query` is initialized for the node query type.
            let status = unsafe { D3DKMTQueryStatistics(&query) };
            if status.is_err() {
                continue;
            }
            // SAFETY: the result is the node-information variant of the union.
            // SAFETY: the result is the node-information variant of the union.
            let info = unsafe { &query.QueryResult.NodeInformation };
            running += info.GlobalInformation.RunningTime as u64;
            readable = true;
        }
        if !readable {
            return None;
        }

        let now = Instant::now();
        let usage = self.last.replace((now, running)).map(|(t, prev)| {
            let seconds = now.duration_since(t).as_secs_f32().max(0.05) / 10.0;
            ((running.saturating_sub(prev)) as f32 / (seconds * nodes as f32) * 100.0)
                .clamp(0.0, 100.0)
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
            let close = D3DKMT_CLOSEADAPTER { hAdapter: adapter };
            // Closing a handle this module opened; the status is ignored
            // because there is nothing to do if the close fails.
            let _ = unsafe { D3DKMTCloseAdapter(&close) };
        }
    }
}
