// Embedded hardware performance tables and fuzzy name matching.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::OnceLock;

const HARDWARE_JSON: &str = include_str!("../../../data/hardware.json");

#[derive(Deserialize)]
struct RawDb {
    #[serde(default)]
    schema_version: u32,
    cpus: BTreeMap<String, u32>,
    gpus: BTreeMap<String, u32>,
}

// One table row with its pre-tokenized name.
struct Entry {
    key: String,
    tokens: Vec<String>,
    score: u32,
}

pub struct HardwareDb {
    cpus: Vec<Entry>,
    gpus: Vec<Entry>,
}

// Result of a successful lookup.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Matched {
    pub key: String,
    pub score: u32,
}

// Reference "top-end" scores used to put CPU and GPU on a common 0–100 scale.
pub const CPU_REF: f32 = 215.0; // Ryzen 7 9800X3D
pub const GPU_REF: f32 = 36000.0; // RTX 4090

pub fn db() -> &'static HardwareDb {
    static DB: OnceLock<HardwareDb> = OnceLock::new();
    DB.get_or_init(|| {
        let raw: RawDb =
            serde_json::from_str(HARDWARE_JSON).expect("embedded hardware.json is valid");
        assert!(
            raw.schema_version <= crate::datalint::HARDWARE_SCHEMA_VERSION,
            "hardware.json schema {} is newer than this build supports",
            raw.schema_version
        );
        let build = |m: BTreeMap<String, u32>| {
            m.into_iter()
                .map(|(key, score)| Entry {
                    tokens: tokenize(&key),
                    key,
                    score,
                })
                .collect()
        };
        HardwareDb {
            cpus: build(raw.cpus),
            gpus: build(raw.gpus),
        }
    })
}

// Lowercase, strip trademark noise, and split into tokens. Digit/letter
// boundaries are split too, so "RX 6600XT", "rx 6600 xt" and "i5-8400"
// "i5 8400" all normalize identically.
pub fn tokenize(name: &str) -> Vec<String> {
    let lowered = name
        .to_lowercase()
        .replace("(r)", " ")
        .replace("(tm)", " ")
        .replace(['®', '™'], " ");
    let mut tokens = Vec::new();
    for word in lowered.split(|c: char| !c.is_ascii_alphanumeric()) {
        let mut cur = String::new();
        let mut last_digit: Option<bool> = None;
        for ch in word.chars() {
            let d = ch.is_ascii_digit();
            if last_digit.is_some_and(|ld| ld != d) && !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            cur.push(ch);
            last_digit = Some(d);
        }
        if !cur.is_empty() {
            tokens.push(cur);
        }
    }
    tokens
}

fn contains_seq(hay: &[String], needle: &[String]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

fn best_match(entries: &[Entry], name: &str) -> Option<Matched> {
    let hay = tokenize(name);
    entries
        .iter()
        .filter(|e| contains_seq(&hay, &e.tokens))
        // Longest token match wins: "rtx 4070 ti super" beats "rtx 4070".
        .max_by_key(|e| {
            (
                e.tokens.len(),
                e.tokens.iter().map(|t| t.len()).sum::<usize>(),
            )
        })
        .map(|e| Matched {
            key: e.key.clone(),
            score: e.score,
        })
}

// Every table entry mentioned in `text`, left to right, taking the longest
// match at each position (so "GTX 1060 3GB / RX 580" yields both parts).
fn scan(entries: &[Entry], text: &str) -> Vec<Matched> {
    let hay = tokenize(text);
    let mut out = Vec::new();
    let mut i = 0;
    while i < hay.len() {
        let best = entries
            .iter()
            .filter(|e| hay[i..].starts_with(&e.tokens))
            .max_by_key(|e| e.tokens.len());
        match best {
            Some(e) => {
                out.push(Matched {
                    key: e.key.clone(),
                    score: e.score,
                });
                i += e.tokens.len();
            }
            None => i += 1,
        }
    }
    out
}

// Rough score for Intel Core / AMD Ryzen desktop models missing from the
// table, from the generation and tier encoded in the model number.
pub fn estimate_cpu(name: &str) -> Option<u32> {
    let toks = tokenize(name);
    for w in toks.windows(3) {
        // Intel: "i5" "8400" ["k"] → tokens "i", "5", "8400"
        if w[0] == "i"
            && ["3", "5", "7", "9"].contains(&w[1].as_str())
            && w[2].len() >= 4
            && w[2].chars().all(|c| c.is_ascii_digit())
        {
            let generation: u32 = if w[2].len() == 5 {
                w[2][..2].parse().ok()?
            } else {
                w[2][..1].parse().ok()?
            };
            let base = match generation {
                2 => 55.0,
                3 => 58.0,
                4 => 65.0,
                5 => 68.0,
                6 => 75.0,
                7 => 78.0,
                8 => 88.0,
                9 => 92.0,
                10 => 98.0,
                11 => 112.0,
                12 => 126.0,
                13 => 136.0,
                14 => 140.0,
                _ => return None,
            };
            let tier = match w[1].as_str() {
                "3" => 0.8,
                "5" => 1.0,
                "7" => 1.12,
                _ => 1.2,
            };
            return Some((base * tier) as u32);
        }
        // Apple Silicon: "m" "3" ["pro"|"max"|"ultra"]
        if w[0] == "m"
            && ["1", "2", "3", "4"].contains(&w[1].as_str())
            && toks
                .iter()
                .any(|t| ["pro", "max", "ultra"].contains(&t.as_str()))
        {
            let generation: u32 = w[1].parse().ok()?;
            let base = match generation {
                1 => 60.0,
                2 => 72.0,
                3 => 82.0,
                _ => 92.0,
            };
            let variant = if toks.contains(&"ultra".to_string()) {
                2.4
            } else if toks.contains(&"max".to_string()) {
                1.7
            } else {
                1.35
            };
            return Some((base * variant) as u32);
        }
        // Intel Core Ultra (Meteor Lake / Arrow Lake): "ultra" "5" "225"
        if w[0] == "ultra"
            && ["3", "5", "7", "9"].contains(&w[1].as_str())
            && w[2].len() == 3
            && w[2].chars().all(|c| c.is_ascii_digit())
        {
            let base = match w[1].as_str() {
                "3" => 105.0,
                "5" => 125.0,
                "7" => 145.0,
                _ => 160.0,
            };
            return Some(base as u32);
        }
        // AMD: "ryzen" "5" "3600"
        if w[0] == "ryzen" && ["3", "5", "7", "9"].contains(&w[1].as_str()) && w[2].len() == 4 {
            let generation: u32 = w[2][..1].parse().ok()?;
            let base = match generation {
                1 => 68.0,
                2 => 80.0,
                3 => 98.0,
                4 => 105.0,
                5 => 120.0,
                7 => 158.0,
                8 => 160.0,
                9 => 172.0,
                _ => return None,
            };
            let tier = match w[1].as_str() {
                "3" => 0.85,
                "5" => 1.0,
                "7" => 1.08,
                _ => 1.12,
            };
            return Some((base * tier) as u32);
        }
    }
    None
}

impl HardwareDb {
    // All CPU keys with their scores, for the data linter.
    pub fn cpu_keys(&self) -> impl Iterator<Item = (&str, u32)> {
        self.cpus.iter().map(|e| (e.key.as_str(), e.score))
    }

    // All GPU keys with their scores, for the data linter.
    pub fn gpu_keys(&self) -> impl Iterator<Item = (&str, u32)> {
        self.gpus.iter().map(|e| (e.key.as_str(), e.score))
    }

    // All CPUs named in a free-text requirement line.
    pub fn scan_cpus(&self, text: &str) -> Vec<Matched> {
        scan(&self.cpus, text)
    }
    // All GPUs named in a free-text requirement line.
    pub fn scan_gpus(&self, text: &str) -> Vec<Matched> {
        scan(&self.gpus, text)
    }
    // Score for a requirement entry: exact key, fuzzy match, then estimate.
    pub fn cpu_score(&self, name: &str) -> Option<u32> {
        self.cpu_key(name)
            .or_else(|| self.cpu(name).map(|m| m.score))
            .or_else(|| estimate_cpu(name))
    }
    pub fn gpu_score(&self, name: &str) -> Option<u32> {
        self.gpu_key(name)
            .or_else(|| self.gpu(name).map(|m| m.score))
    }

    pub fn cpu(&self, name: &str) -> Option<Matched> {
        best_match(&self.cpus, name)
    }
    pub fn gpu(&self, name: &str) -> Option<Matched> {
        best_match(&self.gpus, name)
    }
    // Exact-key lookup used for game requirement entries.
    pub fn cpu_key(&self, key: &str) -> Option<u32> {
        self.cpus.iter().find(|e| e.key == key).map(|e| e.score)
    }
    pub fn gpu_key(&self, key: &str) -> Option<u32> {
        self.gpus.iter().find(|e| e.key == key).map(|e| e.score)
    }
}

// Tests
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_real_world_names() {
        let d = db();
        assert_eq!(
            d.cpu("Intel(R) Core(TM) i7-8700K CPU @ 3.70GHz")
                .unwrap()
                .key,
            "i7-8700k"
        );
        assert_eq!(
            d.cpu("AMD Ryzen 7 5800X3D 8-Core Processor").unwrap().key,
            "ryzen 7 5800x3d"
        );
        assert_eq!(
            d.cpu("AMD Ryzen 5 5600X 6-Core Processor").unwrap().key,
            "ryzen 5 5600x"
        );
        assert_eq!(
            d.cpu("12th Gen Intel(R) Core(TM) i5-12400F").unwrap().key,
            "i5-12400f"
        );
        assert_eq!(
            d.gpu("NVIDIA GeForce RTX 4070 SUPER").unwrap().key,
            "rtx 4070 super"
        );
        assert_eq!(
            d.gpu("NVIDIA GeForce RTX 3060 Ti").unwrap().key,
            "rtx 3060 ti"
        );
        assert_eq!(
            d.gpu("GA106 [GeForce RTX 3060 Lite Hash Rate]")
                .unwrap()
                .key,
            "rtx 3060"
        );
        assert_eq!(d.gpu("AMD Radeon RX 7900 XTX").unwrap().key, "rx 7900 xtx");
        assert_eq!(d.gpu("Radeon RX 6600XT").unwrap().key, "rx 6600 xt");
        assert_eq!(
            d.gpu("NVIDIA GeForce GTX 1060 6GB").unwrap().key,
            "gtx 1060"
        );
        assert!(d.gpu("Some Unknown Adapter").is_none());
    }

    #[test]
    fn scans_alternatives_in_free_text() {
        let d = db();
        let g: Vec<_> = d
            .scan_gpus("NVIDIA GeForce GTX 1060 3 GB or AMD Radeon RX 580 4 GB")
            .into_iter()
            .map(|m| m.key)
            .collect();
        assert_eq!(g, vec!["gtx 1060", "rx 580"]);
        let c: Vec<_> = d
            .scan_cpus("Intel Core i5-8400 | AMD Ryzen 3 3300X")
            .into_iter()
            .map(|m| m.key)
            .collect();
        assert_eq!(c, vec!["i5-8400", "ryzen 3 3300x"]);
    }

    #[test]
    fn estimates_unlisted_cpus() {
        let a = estimate_cpu("Intel Core i5-4590").unwrap();
        assert!((60..75).contains(&a), "{a}");
        let b = estimate_cpu("AMD Ryzen 5 1600X").unwrap();
        assert!((60..80).contains(&b), "{b}");
        assert!(estimate_cpu("Intel Core i7-12700K").unwrap() > 130);
        assert!(estimate_cpu("Pentium G4560").is_none());
    }

    #[test]
    fn estimates_core_ultra_and_apple_silicon() {
        // Arrow Lake desktop tiers sit between 12th-gen and current Ryzen.
        let u5 = estimate_cpu("Intel Core Ultra 5 225").unwrap();
        let u9 = estimate_cpu("Intel Core Ultra 9 285K").unwrap();
        assert!((115..=135).contains(&u5), "{u5}");
        assert!(u9 > u5, "{u9} vs {u5}");
        // Apple Silicon scales with generation and variant.
        let m1 = estimate_cpu("Apple M1 Pro").unwrap();
        let m4_max = estimate_cpu("Apple M4 Max").unwrap();
        assert!(m4_max > m1, "{m4_max} vs {m1}");
        assert!(estimate_cpu("Apple M3").is_none()); // base M-chips stay estimated by clock
    }
}
