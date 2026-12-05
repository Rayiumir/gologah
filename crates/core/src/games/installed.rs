// Discover games installed through Steam, the Epic Games Launcher and GOG.

use super::vdf;
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Serialize, Clone, Debug)]
pub struct InstalledGame {
    pub name: String,
    pub source: &'static str,
    pub steam_appid: Option<u32>,
    pub size_bytes: u64,
    pub path: String,
}

pub fn discover() -> Vec<InstalledGame> {
    let mut games = steam_games();
    games.extend(epic_games());
    games.extend(gog_games());
    games.sort_by_key(|g| g.name.to_lowercase());
    games
}

// Steam

fn steam_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = home_dir() {
        if cfg!(target_os = "linux") {
            roots.push(home.join(".steam/steam"));
            roots.push(home.join(".local/share/Steam"));
            roots.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
            roots.push(home.join("snap/steam/common/.local/share/Steam"));
        } else if cfg!(target_os = "macos") {
            roots.push(home.join("Library/Application Support/Steam"));
        }
    }
    if cfg!(windows) {
        if let Some(p) = windows_steam_path_from_registry() {
            roots.push(p);
        }
        for var in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Some(pf) = std::env::var_os(var) {
                roots.push(PathBuf::from(pf).join("Steam"));
            }
        }
    }
    roots
}

#[cfg(windows)]
fn windows_steam_path_from_registry() -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("reg")
        .args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().find(|l| l.contains("SteamPath"))?;
    let value = line.split("REG_SZ").nth(1)?.trim();
    Some(PathBuf::from(value.replace('/', "\\")))
}

#[cfg(not(windows))]
fn windows_steam_path_from_registry() -> Option<PathBuf> {
    None
}

fn steam_library_dirs() -> Vec<PathBuf> {
    let mut libs = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |p: PathBuf, libs: &mut Vec<PathBuf>| {
        let key = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        if p.join("steamapps").is_dir() && seen.insert(key) {
            libs.push(p);
        }
    };
    for root in steam_roots() {
        push(root.clone(), &mut libs);
        let vdf_path = root.join("steamapps/libraryfolders.vdf");
        if let Ok(src) = fs::read_to_string(&vdf_path) {
            for (k, v) in vdf::pairs(&src) {
                if k == "path" {
                    push(PathBuf::from(v), &mut libs);
                }
            }
        }
    }
    libs
}

// Runtimes and redistributables that show up as "apps" but are not games.
fn is_steam_tool(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "proton",
        "steam linux runtime",
        "steamworks common",
        "redistributable",
        "steamvr",
        "dedicated server",
        "sdk",
    ]
    .iter()
    .any(|k| n.contains(k))
}

fn steam_games() -> Vec<InstalledGame> {
    let mut out = Vec::new();
    for lib in steam_library_dirs() {
        let apps = lib.join("steamapps");
        let Ok(entries) = fs::read_dir(&apps) else {
            continue;
        };
        for e in entries.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            if !(fname.starts_with("appmanifest_") && fname.ends_with(".acf")) {
                continue;
            }
            let Ok(src) = fs::read_to_string(e.path()) else {
                continue;
            };
            let p = vdf::pairs(&src);
            let Some(name) = vdf::get(&p, "name") else {
                continue;
            };
            if is_steam_tool(name) {
                continue;
            }
            let installdir = vdf::get(&p, "installdir").unwrap_or("");
            out.push(InstalledGame {
                name: name.to_string(),
                source: "Steam",
                steam_appid: vdf::get(&p, "appid").and_then(|v| v.parse().ok()),
                size_bytes: vdf::get(&p, "sizeondisk")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
                path: apps
                    .join("common")
                    .join(installdir)
                    .to_string_lossy()
                    .to_string(),
            });
        }
    }
    out
}

// Epic

fn epic_games() -> Vec<InstalledGame> {
    let Some(pd) = std::env::var_os("ProgramData") else {
        return Vec::new();
    };
    let dir = Path::new(&pd).join(r"Epic\EpicGamesLauncher\Data\Manifests");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "item"))
        .filter_map(|e| {
            let v: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(e.path()).ok()?).ok()?;
            Some(InstalledGame {
                name: v.get("DisplayName")?.as_str()?.to_string(),
                source: "Epic",
                steam_appid: None,
                size_bytes: v.get("InstallSize").and_then(|s| s.as_u64()).unwrap_or(0),
                path: v
                    .get("InstallLocation")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect()
}

// GOG
//
// The Linux installers (mojosetup) create `$HOME/GOG Games/<Title>/`; the
// Windows client registers each game under HKLM\…\GOG.com\Games with a
// `gameName` and `path` value. Both are best-effort file/registry reads.

fn gog_games() -> Vec<InstalledGame> {
    let mut out = gog_linux();
    out.extend(gog_windows());
    out
}

fn gog_linux() -> Vec<InstalledGame> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(home.join("GOG Games")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| InstalledGame {
            name: e.file_name().to_string_lossy().to_string(),
            source: "GOG",
            steam_appid: None,
            size_bytes: dir_size(&e.path()),
            path: e.path().to_string_lossy().to_string(),
        })
        .collect()
}

#[cfg(windows)]
fn gog_windows() -> Vec<InstalledGame> {
    const KEYS: [&str; 2] = [
        r"HKLM\SOFTWARE\WOW6432Node\GOG.com\Games",
        r"HKLM\SOFTWARE\GOG.com\Games",
    ];
    let mut out = Vec::new();
    for key in KEYS {
        let text = reg_query_recursive(key);
        let mut record: (String, String) = (String::new(), String::new());
        let mut flush = |record: &mut (String, String), out: &mut Vec<InstalledGame>| {
            if !record.0.is_empty() && !record.1.is_empty() {
                let path = PathBuf::from(&record.1);
                out.push(InstalledGame {
                    name: std::mem::take(&mut record.0),
                    source: "GOG",
                    steam_appid: None,
                    size_bytes: dir_size(&path),
                    path: path.to_string_lossy().to_string(),
                });
            }
            record.0.clear();
            record.1.clear();
        };
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with("HKEY_LOCAL_MACHINE") {
                flush(&mut record, &mut out);
                continue;
            }
            if let Some((name, value)) = reg_value(line) {
                match name.as_str() {
                    "gameName" => record.0 = value,
                    "path" => record.1 = value,
                    _ => {}
                }
            }
        }
        flush(&mut record, &mut out);
    }
    out
}

#[cfg(not(windows))]
fn gog_windows() -> Vec<InstalledGame> {
    Vec::new()
}

// Parse one `reg query` value line: `    name    REG_SZ    value`.
#[cfg(windows)]
fn reg_value(line: &str) -> Option<(String, String)> {
    let (name, rest) = line.split_once("REG_SZ")?;
    Some((name.trim().to_string(), rest.trim().to_string()))
}

#[cfg(windows)]
fn reg_query_recursive(key: &str) -> String {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("reg")
        .args(["query", key, "/s"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default()
}

// Total file size of a directory tree. GOG installs are a few directories
// with many files; walking once is cheap enough for discovery.
fn dir_size(dir: &Path) -> u64 {
    fn walk(dir: &Path, total: &mut u64) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, total);
            } else if let Ok(meta) = entry.metadata() {
                *total += meta.len();
            }
        }
    }
    let mut total = 0;
    walk(dir, &mut total);
    total
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}
