// Fixed-data scenes for headless snapshots (`--snap out.png --scene NAME`)
// and the README screenshots. Real runs never use them.

use crate::{GameFilter, HISTORY, State, Tab, recompute};
use gologah_core::hw::{CpuInfo, DiskInfo, GpuInfo, SystemInfo};
use gologah_core::i18n::{self, Lang};
use gologah_core::monitor::Sample;

type Scene = (&'static str, fn(&mut State));

pub const SCENES: &[Scene] = &[
    ("system", |s| fill(s, Tab::System, false)),
    ("monitor", |s| fill(s, Tab::Monitor, false)),
    ("games", |s| fill(s, Tab::Games, false)),
    ("games-en", |s| fill(s, Tab::Games, true)),
    ("system-en", |s| fill(s, Tab::System, true)),
    ("steam", |s| steam(s, false)),
    ("steam-en", |s| steam(s, true)),
    ("steam-results", |s| {
        steam(s, false);
        s.steam.back();
    }),
    ("settings", |s| {
        fill(s, Tab::Settings, false);
        s.gpu_field = rune::TextEdit::new("RTX 4070");
        s.settings.gpu = Some("RTX 4070".into());
        s.settings.games_file = Some("C:\\Users\\Raymond\\Documents\\my-games.json".into());
    }),
    ("report-saved", |s| {
        fill(s, Tab::System, false);
        let path = std::path::PathBuf::from("C:\\Users\\Raymond\\Documents\\gologah-report.html");
        s.notice = Some(crate::Notice {
            ok: true,
            text: gologah_core::tf!(
                "گزارش ذخیره شد: {}",
                "Report saved: {}",
                gologah_core::i18n::ltr(&path.display().to_string())
            ),
            open: Some(path),
        });
    }),
    ("update", |s| update(s, false, false)),
    ("update-en", |s| update(s, true, false)),
    ("update-downloading", |s| update(s, false, true)),
    ("update-downloading-en", |s| update(s, true, true)),
    ("language", |s| {
        fill(s, Tab::System, false);
        s.lang_open = true;
    }),
];

// Steam tab with a loaded result, built from a Steam-shaped payload so the
// snapshot exercises the same parser as a live request.
fn steam(s: &mut State, english: bool) {
    fill(s, Tab::Steam, english);
    s.search = rune::TextEdit::new("elden ring");
    let payload = serde_json::json!({
        "1245620": { "success": true, "data": {
            "name": "ELDEN RING",
            "header_image": "",
            "pc_requirements": {
                "minimum": "<strong>Minimum:</strong><br><ul class=\"bb_ul\"><li><strong>OS:</strong> Windows 10<br></li><li><strong>Processor:</strong> INTEL CORE I5-8400 or AMD RYZEN 3 3300X<br></li><li><strong>Memory:</strong> 12 GB RAM<br></li><li><strong>Graphics:</strong> NVIDIA GEFORCE GTX 1060 3 GB or AMD RADEON RX 580 4 GB<br></li><li><strong>Storage:</strong> 60 GB available space<br></li></ul>",
                "recommended": "<strong>Recommended:</strong><br><ul class=\"bb_ul\"><li><strong>OS:</strong> Windows 10/11<br></li><li><strong>Processor:</strong> INTEL CORE I7-8700K or AMD RYZEN 5 3600X<br></li><li><strong>Memory:</strong> 16 GB RAM<br></li><li><strong>Graphics:</strong> NVIDIA GEFORCE GTX 1070 8 GB or AMD RADEON RX VEGA 56 8 GB<br></li><li><strong>Storage:</strong> 60 GB available space<br></li></ul>"
            }
        }}
    });
    let game = gologah_core::steam::from_appdetails(1245620, &payload).ok();
    let hit = |id, name: &str| gologah_core::steam::SearchHit {
        id,
        name: name.into(),
        tiny_image: String::new(),
    };
    s.steam.show(
        vec![
            hit(1245620, "ELDEN RING"),
            hit(2778580, "ELDEN RING NIGHTREIGN"),
        ],
        game,
    );
    recompute(s);
}

// The update dialog over the System page, with a made-up release.
fn update(s: &mut State, english: bool, downloading: bool) {
    use crate::update_ui::Stage;
    use gologah_core::update::{Asset, Release};
    fill(s, Tab::System, english);
    let size = 9_420_000;
    let release = Release {
        version: "1.1.0".into(),
        page_url: "https://github.com/Rayiumir/gologah/releases/tag/v1.1.0".into(),
        notes: gologah_core::i18n::t(
            "اسکن سخت‌افزار سریع‌تر شد\nجست‌وجوی استیم برای نام‌های دارای نماد درست شد\nنمایش بهتر نمودار پایش زنده",
            "Faster hardware scan\nFixed Steam search for names with symbols\nSmoother live monitor charts",
        )
        .into(),
        asset: Some(Asset {
            name: "gologah_1.1.0_amd64.deb".into(),
            url: "https://github.com/Rayiumir/gologah/releases/download/v1.1.0/gologah_1.1.0_amd64.deb".into(),
            size,
            sha256: None,
            signature_url: None,
        }),
    };
    let stage = if downloading {
        Stage::Downloading {
            done: size * 64 / 100,
            total: size,
        }
    } else {
        Stage::Available
    };
    s.update.show_demo(release, stage);
}

fn fill(s: &mut State, tab: Tab, english: bool) {
    s.demo = true;
    s.english = english;
    i18n::set_lang(if english { Lang::En } else { Lang::Fa });
    s.tab = tab;
    s.filter = GameFilter::All;
    s.expanded = Some("Cyberpunk 2077".into());
    let gb = 1u64 << 30;
    s.sys = Some(SystemInfo {
        os: "Windows 11 (26100)".into(),
        cpu: CpuInfo {
            brand: "Intel(R) Core(TM) i5-8400 CPU @ 2.80GHz".into(),
            physical_cores: 6,
            logical_cores: 6,
            max_ghz: 4.0,
            score: 88,
            matched: Some("i5-8400".into()),
        },
        ram_bytes: 16 * gb - 600 * (1 << 20),
        swap_bytes: 4 * gb,
        gpus: vec![GpuInfo {
            identity: "0000:01:00.0".into(),
            name: "NVIDIA GeForce RTX 4070".into(),
            vendor: "NVIDIA".into(),
            vram_bytes: Some(12 * gb),
            score: Some(17800),
            matched: Some("rtx 4070".into()),
            integrated: false,
        }],
        laptop: false,
        display: Some((1920, 1080)),
        disks: vec![
            DiskInfo {
                mount: "C:\\".into(),
                name: "NVMe".into(),
                kind: "SSD".into(),
                total_bytes: 476 * gb,
                available_bytes: 38 * gb,
                is_system: true,
            },
            DiskInfo {
                mount: "D:\\".into(),
                name: "HDD".into(),
                kind: "HDD".into(),
                total_bytes: 931 * gb,
                available_bytes: 410 * gb,
                is_system: false,
            },
        ],
    });
    s.db = gologah_core::games::load(None).unwrap_or_default();
    s.installed = vec![];
    s.history = (0..HISTORY)
        .map(|i| {
            let x = i as f32;
            Sample {
                cpu_total: 62.0 + 8.0 * (x * 0.35).sin(),
                cpu_max_core: 96.0 + 3.0 * (x * 0.5).sin(),
                gpu_util: Some(68.0 + 6.0 * (x * 0.27).cos()),
                vram_pct: Some(71.0),
                gpu_identity: Some("0000:01:00.0".into()),
                ram_pct: 74.0 + 2.0 * (x * 0.1).sin(),
                swap_used_mb: 300.0,
                disk_busy_pct: Some(4.0),
                disk_mb_s: 12.5,
                cpu_temp: Some(78.0),
                gpu_temp: Some(71.0),
                gpu_power_w: Some(168.0),
                gpu_clock_mhz: Some(2610.0),
            }
        })
        .collect();
    recompute(s);
}
