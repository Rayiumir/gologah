// Steam Store lookups: search games by name and turn their published PC
// requirements into a [`Game`] that can be evaluated against this system.
// Uses the public, key-less store endpoints:
// - `GET /api/storesearch/?term=…`  → matching titles
// - `GET /api/appdetails?appids=…`  → `pc_requirements.{minimum,recommended}` (HTML)
// Requests honour `HTTPS_PROXY` / `ALL_PROXY` from the environment.

use crate::db;
use crate::games::{Game, ReqLevel};
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const STORE: &str = "https://store.steampowered.com";
// Two retries after the first attempt, with 0.4 s / 0.8 s backoff.
const ATTEMPTS: u32 = 3;
const BACKOFF: Duration = Duration::from_millis(400);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SearchHit {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub tiny_image: String,
}

// A requirement level as published, plus what we could and could not map.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct RawLevel {
    // `(label, value)` lines in published order, e.g. `("Processor", "Intel Core i5-8400")`.
    pub lines: Vec<(String, String)>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SteamGame {
    pub appid: u32,
    pub name: String,
    pub header_image: Option<String>,
    pub game: Game,
    pub minimum: RawLevel,
    pub recommended: Option<RawLevel>,
    /// Requirement lines whose parts are not in the hardware table.
    pub unmatched: Vec<String>,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .user_agent(concat!("gologah/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

// One GET with rate limiting and retries; `offline` is the user-facing error
// for transport failures.
fn get_json<T: serde::de::DeserializeOwned>(
    path: &str,
    query: &[(&str, &str)],
    offline: &'static str,
) -> Result<T> {
    crate::net::throttle();
    let url = format!("{STORE}{path}");
    let mut response = crate::net::retry(
        ATTEMPTS,
        BACKOFF,
        |_| {
            let mut request = agent().get(&url);
            for (k, v) in query {
                request = request.query(k, v);
            }
            request.call()
        },
        crate::net::is_retryable_ureq,
        std::thread::sleep,
    )
    .map_err(|error| anyhow!("{offline}: {error}").context(offline))?;
    response
        .body_mut()
        .read_json()
        .context("unexpected Steam response")
}

// Search the store. English names keep requirement text parseable.
pub fn search(term: &str) -> Result<Vec<SearchHit>> {
    #[derive(Deserialize)]
    struct Resp {
        #[serde(default)]
        items: Vec<SearchHit>,
    }
    let resp: Resp = get_json(
        "/api/storesearch/",
        &[("term", term), ("l", "english"), ("cc", "us")],
        crate::i18n::t(
            "اتصال به استیم برقرار نشد (اینترنت یا فیلترشکن را بررسی کنید)",
            "Could not reach Steam (check your connection or proxy)",
        ),
    )?;
    Ok(resp.items)
}

// Fetch one app's details and parse its PC requirements.
pub fn details(appid: u32) -> Result<SteamGame> {
    let v: serde_json::Value = get_json(
        "/api/appdetails",
        &[("appids", &appid.to_string()), ("l", "english")],
        crate::i18n::t(
            "اتصال به استیم برقرار نشد (اینترنت یا فیلترشکن را بررسی کنید)",
            "Could not reach Steam (check your connection or proxy)",
        ),
    )?;
    from_appdetails(appid, &v)
}

// Parse an `appdetails` response (split out for testing).
pub fn from_appdetails(appid: u32, v: &serde_json::Value) -> Result<SteamGame> {
    let entry = &v[appid.to_string()];
    if entry["success"].as_bool() != Some(true) {
        return Err(anyhow!(crate::tf!(
            "استیم صفحه‌ای برای برنامه {} ندارد.",
            "Steam has no store page for app {}.",
            appid
        )));
    }
    let data = &entry["data"];
    let name = data["name"].as_str().unwrap_or("?").to_string();
    // `pc_requirements` is an object, or `[]` when the publisher listed none.
    let req = &data["pc_requirements"];
    let min_html = req["minimum"].as_str().unwrap_or("");
    let rec_html = req["recommended"].as_str().unwrap_or("");
    if min_html.trim().is_empty() && rec_html.trim().is_empty() {
        return Err(anyhow!(crate::tf!(
            "«{}» در استیم سیستم مورد نیاز PC ندارد.",
            "\"{}\" lists no PC requirements on Steam.",
            name
        )));
    }
    let minimum = parse_level(if min_html.trim().is_empty() {
        rec_html
    } else {
        min_html
    });
    let recommended =
        (!rec_html.trim().is_empty() && !min_html.trim().is_empty()).then(|| parse_level(rec_html));

    let mut unmatched = Vec::new();
    let min_req = to_req(&minimum, &mut unmatched);
    let rec_req = recommended.as_ref().map(|r| to_req(r, &mut unmatched));
    let storage = minimum
        .get(&[
            "storage",
            "hard drive",
            "hard disk space",
            "disk space",
            "hdd",
        ])
        .and_then(size_gb)
        .unwrap_or(0.0);
    let ssd = [&minimum].into_iter().chain(recommended.as_ref()).any(|l| {
        l.lines.iter().any(|(k, v)| {
            let k = k.to_lowercase();
            (k.contains("storage") || k.contains("note") || k.contains("hard"))
                && v.to_lowercase().contains("ssd")
        })
    });

    Ok(SteamGame {
        appid,
        header_image: data["header_image"].as_str().map(str::to_string),
        game: Game {
            name: name.clone(),
            steam_appid: Some(appid),
            storage_gb: storage,
            ssd,
            minimum: min_req,
            recommended: rec_req,
        },
        name,
        minimum,
        recommended,
        unmatched,
    })
}

impl RawLevel {
    fn get(&self, keys: &[&str]) -> Option<&str> {
        self.lines
            .iter()
            .find(|(k, _)| {
                let k = k.to_lowercase();
                keys.iter().any(|x| k.starts_with(x))
            })
            .map(|(_, v)| v.as_str())
    }
}

// Turn Steam's requirement HTML into labelled lines.
pub fn parse_level(html: &str) -> RawLevel {
    let mut s = html
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("</li>", "\n");
    // Strip remaining tags.
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    s = out
        .replace("&amp;", "&")
        .replace("&nbsp;", " ")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&reg;", "")
        .replace("&trade;", "")
        .replace(['®', '™'], "");

    let mut lines = Vec::new();
    for line in s.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        // Skip the "Minimum:" / "Recommended:" headings and stray colons in values.
        if v.is_empty() || k.is_empty() || k.len() > 24 {
            continue;
        }
        lines.push((k.to_string(), v.to_string()));
    }
    RawLevel { lines }
}

fn to_req(l: &RawLevel, unmatched: &mut Vec<String>) -> ReqLevel {
    let d = db::db();
    let mut cpu: Vec<String> = Vec::new();
    if let Some(text) = l.get(&["processor", "cpu"]) {
        cpu = d.scan_cpus(text).into_iter().map(|m| m.key).collect();
        if cpu.is_empty() && db::estimate_cpu(text).is_some() {
            cpu.push(text.to_string());
        }
        if cpu.is_empty() {
            unmatched.push(text.to_string());
        }
    }
    let mut gpu: Vec<String> = Vec::new();
    let mut vram_gb = 0.0;
    if let Some(text) = l.get(&["graphics", "video", "gpu"]) {
        gpu = d.scan_gpus(text).into_iter().map(|m| m.key).collect();
        if gpu.is_empty() {
            unmatched.push(text.to_string());
        }
        vram_gb = vram_in(text).unwrap_or(0.0);
    }
    cpu.dedup();
    gpu.dedup();
    ReqLevel {
        cpu,
        gpu,
        ram_gb: l.get(&["memory", "ram"]).and_then(size_gb).unwrap_or(0.0),
        vram_gb,
    }
}

// First "N GB" / "N MB" size in a string, in GB.
pub fn size_gb(s: &str) -> Option<f32> {
    sizes(s).into_iter().next()
}

// Smallest plausible VRAM size mentioned for the GPU alternatives.
fn vram_in(s: &str) -> Option<f32> {
    sizes(s)
        .into_iter()
        .filter(|v| (0.25..=48.0).contains(v))
        .reduce(f32::min)
}

fn sizes(s: &str) -> Vec<f32> {
    let lower = s.to_lowercase().replace(',', "");
    let chars: Vec<char> = lower.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let num: f32 = chars[start..i]
                .iter()
                .collect::<String>()
                .parse()
                .unwrap_or(0.0);
            let rest: String = chars[i..]
                .iter()
                .collect::<String>()
                .trim_start()
                .chars()
                .take(2)
                .collect();
            match rest.as_str() {
                "gb" => out.push(num),
                "mb" => out.push(num / 1024.0),
                "tb" => out.push(num * 1024.0),
                _ => {}
            }
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shaped like Steam's appdetails payload for ELDEN RING.
    fn fixture() -> serde_json::Value {
        serde_json::json!({
            "1245620": { "success": true, "data": {
                "name": "ELDEN RING",
                "header_image": "https://example.invalid/header.jpg",
                "pc_requirements": {
                    "minimum": "<strong>Minimum:</strong><br><ul class=\"bb_ul\"><li>Requires a 64-bit processor and operating system<br></li><li><strong>OS:</strong> Windows 10<br></li><li><strong>Processor:</strong> INTEL CORE I5-8400 or AMD RYZEN 3 3300X<br></li><li><strong>Memory:</strong> 12 GB RAM<br></li><li><strong>Graphics:</strong> NVIDIA GEFORCE GTX 1060 3 GB or AMD RADEON RX 580 4 GB<br></li><li><strong>DirectX:</strong> Version 12<br></li><li><strong>Storage:</strong> 60 GB available space<br></li><li><strong>Sound Card:</strong> Windows Compatible Audio Device<br></li></ul>",
                    "recommended": "<strong>Recommended:</strong><br><ul class=\"bb_ul\"><li><strong>Processor:</strong> INTEL CORE I7-8700K or AMD RYZEN 5 3600X<br></li><li><strong>Memory:</strong> 16 GB RAM<br></li><li><strong>Graphics:</strong> NVIDIA GEFORCE GTX 1070 8 GB or AMD RADEON RX VEGA 56 8 GB<br></li><li><strong>Storage:</strong> 60 GB available space<br></li><li><strong>Additional Notes:</strong> SSD recommended&nbsp;</li></ul>"
                }
            }}
        })
    }

    #[test]
    fn parses_appdetails() {
        let g = from_appdetails(1245620, &fixture()).unwrap();
        assert_eq!(g.name, "ELDEN RING");
        let m = &g.game.minimum;
        assert_eq!(m.cpu, vec!["i5-8400", "ryzen 3 3300x"]);
        assert_eq!(m.gpu, vec!["gtx 1060", "rx 580"]);
        assert_eq!(m.ram_gb, 12.0);
        assert_eq!(m.vram_gb, 3.0);
        let r = g.game.recommended.as_ref().unwrap();
        assert_eq!(r.cpu, vec!["i7-8700k", "ryzen 5 3600x"]);
        assert_eq!(r.gpu, vec!["gtx 1070", "rx vega 56"]);
        assert_eq!(g.game.storage_gb, 60.0);
        assert!(g.game.ssd);
        assert!(g.unmatched.is_empty());
    }

    #[test]
    fn handles_missing_requirements() {
        let v = serde_json::json!({ "10": { "success": true, "data": { "name": "X", "pc_requirements": [] } } });
        assert!(from_appdetails(10, &v).is_err());
        let v = serde_json::json!({ "11": { "success": false } });
        assert!(from_appdetails(11, &v).is_err());
    }

    #[test]
    fn parses_sizes() {
        assert_eq!(size_gb("8 GB RAM"), Some(8.0));
        assert_eq!(size_gb("4096 MB RAM"), Some(4.0));
        assert_eq!(vram_in("GTX 970 4GB / RX 470 2 GB"), Some(2.0));
        assert_eq!(vram_in("DirectX 11 compatible"), None);
    }

    #[test]
    fn unknown_parts_are_reported_and_estimates_used() {
        let l = parse_level(
            "<li><strong>Processor:</strong> Intel Core i5-4590<br></li><li><strong>Graphics:</strong> 1 GB DirectX 11 card<br></li>",
        );
        let mut un = Vec::new();
        let r = to_req(&l, &mut un);
        assert_eq!(r.cpu.len(), 1); // estimated from the model number
        assert!(r.gpu.is_empty());
        assert_eq!(un, vec!["1 GB DirectX 11 card"]);
    }
}
