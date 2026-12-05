// Game requirement database and per-game evaluation against this system.

pub mod installed;
pub mod vdf;

use crate::analyze::Component;
use crate::db;
use crate::hw::SystemInfo;
use crate::i18n::t;
use crate::tf;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

const GAMES_JSON: &str = include_str!("../../../../data/games.json");

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct ReqLevel {
    pub cpu: Vec<String>,
    pub gpu: Vec<String>,
    pub ram_gb: f32,
    #[serde(default)]
    pub vram_gb: f32,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Game {
    pub name: String,
    #[serde(default)]
    pub steam_appid: Option<u32>,
    #[serde(default)]
    pub storage_gb: f32,
    #[serde(default)]
    pub ssd: bool,
    pub minimum: ReqLevel,
    #[serde(default)]
    pub recommended: Option<ReqLevel>,
}

#[derive(Deserialize)]
struct GameFile {
    #[serde(default)]
    schema_version: u32,
    games: Vec<Game>,
}

// Built-in games, optionally extended/overridden by a user JSON file of the
// same shape (entries with the same name replace built-ins).
pub fn load(extra: Option<&Path>) -> Result<Vec<Game>> {
    let file: GameFile = serde_json::from_str(GAMES_JSON).expect("embedded games.json is valid");
    assert!(
        file.schema_version <= crate::datalint::GAMES_SCHEMA_VERSION,
        "games.json schema {} is newer than this build supports",
        file.schema_version
    );
    let mut games = file.games;
    if let Some(path) = extra {
        let src =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let user: GameFile =
            serde_json::from_str(&src).with_context(|| format!("parsing {}", path.display()))?;
        for g in user.games {
            games.retain(|x| norm(&x.name) != norm(&g.name));
            games.push(g);
        }
    }
    games.sort_by_key(|g| g.name.to_lowercase());
    Ok(games)
}

pub fn norm(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub fn find<'a>(games: &'a [Game], appid: Option<u32>, name: &str) -> Option<&'a Game> {
    appid
        .and_then(|id| games.iter().find(|g| g.steam_appid == Some(id)))
        .or_else(|| {
            let n = norm(name);
            games.iter().find(|g| norm(&g.name) == n)
        })
}

// evaluation

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    BelowMinimum,
    Minimum,
    Recommended,
    Exceeds,
    Unknown,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::BelowMinimum => t("زیر حداقل", "Below min"),
            Status::Minimum => t("حداقل", "Minimum"),
            Status::Recommended => t("پیشنهادی", "Recommended"),
            Status::Exceeds => t("فراتر", "Exceeds"),
            Status::Unknown => t("نامشخص", "Unknown"),
        }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Check {
    pub component: Component,
    pub status: Status,
    pub have: String,
    pub need_min: String,
    pub need_rec: String,
    // have / recommended (or / minimum when there is no recommended tier).
    pub ratio: Option<f32>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Evaluation {
    pub game: String,
    pub checks: Vec<Check>,
    pub verdict: Status,
    pub preset: String,
    // Component that limits this game the most.
    pub limiting: Option<Component>,
    pub notes: Vec<String>,
}

// The bar for a requirement level is the weakest of the listed alternatives.
fn bar(keys: &[String], lookup: impl Fn(&str) -> Option<u32>) -> Option<u32> {
    keys.iter().filter_map(|k| lookup(k)).min()
}

fn status_for(have: f32, min: f32, rec: Option<f32>) -> Status {
    if have < min * 0.97 {
        Status::BelowMinimum
    } else if let Some(r) = rec {
        if have >= r * 1.5 {
            Status::Exceeds
        } else if have >= r * 0.97 {
            Status::Recommended
        } else {
            Status::Minimum
        }
    } else if have >= min * 1.5 {
        Status::Exceeds
    } else {
        Status::Minimum
    }
}

fn check(
    component: Component,
    have: Option<f32>,
    min: Option<f32>,
    rec: Option<f32>,
    fmt: impl Fn(f32) -> String,
    have_label: String,
) -> Check {
    let (status, ratio) = match (have, min) {
        (Some(h), Some(m)) => (status_for(h, m, rec), Some(h / rec.unwrap_or(m).max(0.01))),
        _ => (Status::Unknown, None),
    };
    Check {
        component,
        status,
        have: have_label,
        need_min: min.map(&fmt).unwrap_or_else(|| "—".into()),
        need_rec: rec.map(&fmt).unwrap_or_else(|| "—".into()),
        ratio,
    }
}

pub fn evaluate(game: &Game, s: &SystemInfo) -> Evaluation {
    let d = db::db();
    let gpu = s.primary_gpu();
    let rec = game.recommended.as_ref();
    let mut checks = Vec::new();
    let mut notes = Vec::new();

    let cpu_min = bar(&game.minimum.cpu, |k| d.cpu_score(k));
    let cpu_rec = rec.and_then(|r| bar(&r.cpu, |k| d.cpu_score(k)));
    checks.push(check(
        Component::Cpu,
        Some(s.cpu.score as f32),
        cpu_min.map(|v| v as f32),
        cpu_rec.map(|v| v as f32),
        |_| String::new(),
        s.cpu.matched.clone().unwrap_or_else(|| s.cpu.brand.clone()),
    ));
    if let Some(c) = checks.last_mut() {
        c.need_min = game.minimum.cpu.join(" / ");
        c.need_rec = rec.map(|r| r.cpu.join(" / ")).unwrap_or_else(|| "—".into());
    }

    let gpu_min = bar(&game.minimum.gpu, |k| d.gpu_score(k));
    let gpu_rec = rec.and_then(|r| bar(&r.gpu, |k| d.gpu_score(k)));
    checks.push(check(
        Component::Gpu,
        gpu.and_then(|g| g.score).map(|v| v as f32),
        gpu_min.map(|v| v as f32),
        gpu_rec.map(|v| v as f32),
        |_| String::new(),
        gpu.map(|g| g.matched.clone().unwrap_or_else(|| g.name.clone()))
            .unwrap_or_else(|| "—".into()),
    ));
    if let Some(c) = checks.last_mut() {
        c.need_min = game.minimum.gpu.join(" / ");
        c.need_rec = rec.map(|r| r.gpu.join(" / ")).unwrap_or_else(|| "—".into());
    }

    let ram = s.ram_gb() as f32;
    // Systems sold as "16 GB" report ~15.4 GB usable, so compare with slack.
    checks.push(check(
        Component::Ram,
        Some(ram + 1.0),
        Some(game.minimum.ram_gb).filter(|v| *v > 0.0),
        rec.map(|r| r.ram_gb).filter(|v| *v > 0.0),
        |v| format!("{v:.0} GB"),
        format!("{:.0} GB", ram.round()),
    ));

    let vram = gpu
        .filter(|g| !g.integrated)
        .and_then(|g| g.vram_bytes)
        .map(|b| crate::hw::gib(b) as f32);
    if game.minimum.vram_gb > 0.0 {
        checks.push(check(
            Component::Vram,
            vram.map(|v| v + 0.3),
            Some(game.minimum.vram_gb),
            rec.map(|r| r.vram_gb).filter(|v| *v > 0.0),
            |v| format!("{v:.0} GB"),
            vram.map(|v| format!("{v:.0} GB"))
                .unwrap_or_else(|| "—".into()),
        ));
    }

    let has_ssd = s.disks.iter().any(|d| d.kind == "SSD");
    if game.ssd {
        // A missing SSD makes the game stutter but it still runs, so it caps the
        // verdict at "Minimum" rather than failing it.
        let st = if has_ssd {
            Status::Recommended
        } else if s.disks.iter().all(|d| d.kind == "Unknown") {
            Status::Unknown
        } else {
            Status::Minimum
        };
        checks.push(Check {
            component: Component::Storage,
            status: st,
            have: if has_ssd { "SSD".into() } else { "HDD".into() },
            need_min: format!("SSD · {:.0} GB", game.storage_gb),
            need_rec: format!("SSD · {:.0} GB", game.storage_gb),
            ratio: None,
        });
        if st == Status::Minimum {
            notes.push(
                t(
                    "این بازی SSD لازم دارد؛ روی HDD با استاتر و لود طولانی اجرا می‌شود.",
                    "This game requires an SSD; on an HDD expect stutter and long loads.",
                )
                .into(),
            );
        }
    }

    let known: Vec<&Check> = checks
        .iter()
        .filter(|c| c.status != Status::Unknown)
        .collect();
    let verdict = known
        .iter()
        .map(|c| c.status)
        .min()
        .unwrap_or(Status::Unknown);
    let limiting = checks
        .iter()
        .filter(|c| {
            c.ratio.is_some()
                && matches!(
                    c.component,
                    Component::Cpu | Component::Gpu | Component::Ram | Component::Vram
                )
        })
        .min_by(|a, b| a.ratio.partial_cmp(&b.ratio).unwrap())
        .map(|c| c.component);

    if checks
        .iter()
        .any(|c| c.component == Component::Gpu && c.status == Status::Unknown)
    {
        notes.push(
            t(
                "کارت گرافیک شناسایی نشد؛ نتیجه ناقص است. از --gpu استفاده کنید.",
                "GPU not identified; result is incomplete. Use --gpu.",
            )
            .into(),
        );
    }
    if rec.is_none() {
        notes.push(
            t(
                "ناشر فقط حداقل سیستم را اعلام کرده است.",
                "The publisher lists only minimum requirements.",
            )
            .into(),
        );
    }

    let preset = preset_for(&checks, verdict, s.display).to_string();
    Evaluation {
        game: game.name.clone(),
        checks,
        verdict,
        preset,
        limiting,
        notes,
    }
}

// Expected quality, judged for the display the player actually has. Higher
// resolutions cost GPU time roughly in proportion to pixel count, while the
// CPU load barely changes — so the GPU ratio is discounted by the full pixel
// factor and the CPU only slightly.
fn preset_for(checks: &[Check], verdict: Status, display: Option<(u32, u32)>) -> String {
    let core = |c: Component| checks.iter().find(|x| x.component == c);
    let ratio = |c: Component| core(c).and_then(|x| x.ratio).unwrap_or(1.0);
    let (width, height) = display.unwrap_or((1920, 1080));
    let res = if height >= 1900 {
        t("4K", "4K")
    } else if height >= 1300 {
        t("1440p", "1440p")
    } else {
        "1080p"
    };
    let pixels = width as f32 * height as f32;
    let pixel_scale = (pixels / (1920.0 * 1080.0)).clamp(0.5, 4.0);
    let gpu = ratio(Component::Gpu) / pixel_scale;
    let cpu = ratio(Component::Cpu) / pixel_scale.powf(0.25);
    match verdict {
        Status::Unknown => t("نامشخص", "Unknown").into(),
        Status::BelowMinimum => t("اجرا نمی‌شود یا با مشکل جدی", "Won't run properly").into(),
        Status::Minimum => tf!("Low · ~30 FPS در {res}", "Low · ~30 FPS @{res}"),
        _ if gpu >= 1.8 && cpu >= 1.3 => {
            tf!("Ultra · {res} ممکن", "Ultra · {res} viable")
        }
        _ if gpu >= 1.3 => tf!(
            "High/Ultra · ~60 FPS در {res}",
            "High/Ultra · ~60 FPS @{res}"
        ),
        _ => tf!("High · ~60 FPS در {res}", "High · ~60 FPS @{res}"),
    }
}

// Tests
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_requirement_part_is_in_hardware_db() {
        let d = db::db();
        for g in load(None).unwrap() {
            let levels = std::iter::once(&g.minimum).chain(g.recommended.as_ref());
            for l in levels {
                for c in &l.cpu {
                    assert!(d.cpu_key(c).is_some(), "{}: unknown CPU '{}'", g.name, c);
                }
                for x in &l.gpu {
                    assert!(d.gpu_key(x).is_some(), "{}: unknown GPU '{}'", g.name, x);
                }
            }
        }
    }

    #[test]
    fn status_thresholds() {
        assert_eq!(status_for(50.0, 100.0, Some(200.0)), Status::BelowMinimum);
        assert_eq!(status_for(120.0, 100.0, Some(200.0)), Status::Minimum);
        assert_eq!(status_for(200.0, 100.0, Some(200.0)), Status::Recommended);
        assert_eq!(status_for(320.0, 100.0, Some(200.0)), Status::Exceeds);
    }

    #[test]
    fn preset_follows_the_display_resolution() {
        // A comfortable headroom reads as "Ultra" at 1080p but only "High"
        // once the same GPU has to feed a 4K panel.
        let headroom = |display| {
            let checks = vec![
                Check {
                    component: Component::Gpu,
                    status: Status::Exceeds,
                    have: "".into(),
                    need_min: "".into(),
                    need_rec: "".into(),
                    ratio: Some(2.0),
                },
                Check {
                    component: Component::Cpu,
                    status: Status::Exceeds,
                    have: "".into(),
                    need_min: "".into(),
                    need_rec: "".into(),
                    ratio: Some(1.5),
                },
            ];
            preset_for(&checks, Status::Exceeds, display)
        };
        assert!(
            headroom(Some((1920, 1080))).contains("Ultra"),
            "{}",
            headroom(Some((1920, 1080)))
        );
        assert!(
            headroom(Some((3840, 2160))).starts_with("High"),
            "{}",
            headroom(Some((3840, 2160)))
        );
        assert!(headroom(Some((3840, 2160))).contains("4K"));
        assert!(headroom(Some((2560, 1440))).contains("1440p"));
    }
}
