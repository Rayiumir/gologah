// Preferences kept between runs: language, hardware overrides and an extra
// games file. Stored as JSON in the platform's config directory:
// - Windows: `%APPDATA%\gologah\settings.json`
// - macOS:   `~/Library/Application Support/gologah/settings.json`
// - Linux:   `$XDG_CONFIG_HOME/gologah/settings.json` (default `~/.config`)

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub english: bool,
    /// CPU model to use instead of the detected one.
    pub cpu: Option<String>,
    /// GPU model to use instead of the detected one.
    pub gpu: Option<String>,
    /// JSON file with extra games (same schema as the built-in list).
    pub games_file: Option<PathBuf>,
    #[serde(default = "default_monitor_retention_days")]
    pub monitor_retention_days: u16,
    pub monitor_gpu_identity: Option<String>,
    pub resolution_width: u32,
    pub resolution_height: u32,
    pub quality_preset: String,
    pub upscaler: String,
    pub upscaler_mode: String,
    /// Version the user chose "Don't show again" for.
    pub update_skipped_version: Option<String>,
    /// Unix time before which the update pop-up stays quiet ("Remind me later").
    pub update_remind_after: u64,
    /// Anonymous daily "still installed" ping: `None` until the user answers
    /// the first-run question, then `Some(true)` or `Some(false)`.
    pub usage_ping: Option<bool>,
    /// Random id sent with the ping. Created on first ping, deleted when the
    /// user turns the ping off.
    pub install_id: Option<String>,
    /// Unix time of the last ping attempt.
    pub usage_ping_last: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            english: false,
            cpu: None,
            gpu: None,
            games_file: None,
            monitor_retention_days: default_monitor_retention_days(),
            monitor_gpu_identity: None,
            resolution_width: 1920,
            resolution_height: 1080,
            quality_preset: "High".into(),
            upscaler: "Off".into(),
            upscaler_mode: "Native".into(),
            update_skipped_version: None,
            update_remind_after: 0,
            usage_ping: None,
            install_id: None,
            usage_ping_last: 0,
        }
    }
}

fn default_monitor_retention_days() -> u16 {
    90
}

impl Settings {
    pub fn overrides(&self) -> gologah::hw::Overrides {
        gologah::hw::Overrides {
            cpu: self.cpu.clone(),
            gpu: self.gpu.clone(),
        }
    }
}

fn config_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))
    }
}

pub fn path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("gologah").join("settings.json"))
}

// Saved settings, or defaults when there are none (or they can't be read).
pub fn load() -> Settings {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

// Write atomically (temp file + rename) so a crash can't leave half a file.
pub fn save(s: &Settings) -> std::io::Result<()> {
    let Some(p) = path() else { return Ok(()) };
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(s).map_err(std::io::Error::other)?,
    )?;
    std::fs::rename(tmp, p)
}

// Open a file with the system's default app (the report in a browser).
pub fn open_path(path: &std::path::Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(path)
        .spawn()
        .map(drop)
}

// Tests
#[cfg(test)]
mod tests {
    use super::Settings;

    #[test]
    fn missing_fields_take_defaults() {
        let s: Settings = serde_json::from_str(r#"{"english":true}"#).unwrap();
        assert!(s.english && s.cpu.is_none() && s.games_file.is_none());
        assert_eq!(s.monitor_retention_days, 90);
        assert!(s.monitor_gpu_identity.is_none());
        assert_eq!((s.update_skipped_version, s.update_remind_after), (None, 0));
        // Nothing is sent until the user has said yes.
        assert_eq!(s.usage_ping, None);
        assert!(s.install_id.is_none());
    }
}
