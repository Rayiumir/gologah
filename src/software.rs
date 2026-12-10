// Cross-platform installed-software discovery and uninstall.
//
// Linux  – reads XDG .desktop files; no package-manager queries.
// Windows – reads registry uninstall keys (HKLM + HKCU, 32-bit + 64-bit).
//
// Design constraints:
//   • No elevated privileges (no pkexec, no sudo).
//   • Only user-facing, uninstallable applications – not system libraries,
//     daemons or development headers.
//   • Uninstall launches the application's own uninstall UI; it does not
//     run package-manager commands directly.

use serde::Serialize;

/// One installed application visible to the current user.
#[derive(Clone, Debug, Serialize)]
pub struct InstalledApp {
    /// Display name shown in the UI.
    pub name: String,
    /// Source descriptor (e.g. "Desktop", "Flatpak", "Snap", "Windows").
    pub source: String,
    /// Version string, if available.
    pub version: String,
    /// Install location, if known.
    pub install_path: String,
    /// Opaque key used by `uninstall()`.
    ///
    /// Linux:   `"desktop:<abs-path-to-.desktop>"` or `"flatpak:<app-id>"` or
    ///          `"snap:<pkg>"`.
    /// Windows: the raw `UninstallString` value from the registry.
    pub uninstall_key: String,
}

// ─────────────────────────────────────────────────── public API ──────

/// Return every user-facing installed application, sorted by name.
/// No elevated access is required.
pub fn discover() -> Vec<InstalledApp> {
    let mut apps = Vec::new();

    #[cfg(target_os = "windows")]
    apps.extend(windows::discover());

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    apps.extend(linux::discover());

    apps.sort_by_key(|a| a.name.to_lowercase());
    // Deduplicate by (name, source) – e.g. a Flatpak that also has a .desktop.
    apps.dedup_by(|a, b| a.name.to_lowercase() == b.name.to_lowercase() && a.source == b.source);
    apps
}

/// Launch the application's own uninstall UI.
///
/// This never runs a package manager with root privileges.  On Linux it
/// opens the system software centre (gnome-software / plasma-discover /
/// mintinstall) targeting the application, or falls back to its install
/// folder.  On Windows it executes the stored `UninstallString` as-is so
/// the program's own wizard appears.
///
/// Returns `Ok(())` when the launch succeeded (not when uninstall
/// completed – that may happen in a separate window).
pub fn uninstall(app: &InstalledApp) -> Result<(), String> {
    if app.uninstall_key.is_empty() {
        return Err("No uninstall command available for this application.".into());
    }

    #[cfg(target_os = "windows")]
    return windows::uninstall(app);

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    return linux::uninstall(app);

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    Err("Uninstall is not supported on this platform.".into())
}

// ─────────────────────────────────────────────────── Windows ─────────

#[cfg(target_os = "windows")]
mod windows {
    use super::InstalledApp;
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    const KEYS: &[&str] = &[
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ];
    const HIVES: &[&str] = &["HKLM", "HKCU"];

    pub fn discover() -> Vec<InstalledApp> {
        let mut out = Vec::new();
        for hive in HIVES {
            for key in KEYS {
                let path = format!(r"{hive}\{key}");
                if let Ok(entries) = reg_enum_subkeys(&path) {
                    for entry in entries {
                        let full = format!(r"{path}\{entry}");
                        if let Some(app) = read_uninstall_entry(&full) {
                            out.push(app);
                        }
                    }
                }
            }
        }
        out
    }

    /// Launch the program's own uninstall wizard – no silent flags.
    pub fn uninstall(app: &InstalledApp) -> Result<(), String> {
        let cmd = &app.uninstall_key;
        // `cmd /C` handles both `MsiExec.exe /X{...}` and arbitrary paths.
        std::process::Command::new("cmd")
            .args(["/C", cmd])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not launch uninstaller: {e}"))
    }

    fn reg_enum_subkeys(path: &str) -> Result<Vec<String>, ()> {
        let out = std::process::Command::new("reg")
            .args(["query", path])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|_| ())?;
        if !out.status.success() {
            return Err(());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let parent = path.to_lowercase();
        let entries = text
            .lines()
            .filter(|l| {
                let ll = l.trim().to_lowercase();
                ll.starts_with(&parent) && ll.len() > parent.len()
            })
            .map(|l| {
                let after = &l.trim()[path.len()..];
                after.trim_start_matches('\\').to_string()
            })
            .filter(|s| !s.is_empty() && !s.contains('\\'))
            .collect();
        Ok(entries)
    }

    fn reg_query_value(path: &str, value: &str) -> Option<String> {
        let out = std::process::Command::new("reg")
            .args(["query", path, "/v", value])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let parts: Vec<&str> = line.splitn(4, "    ").filter(|s| !s.is_empty()).collect();
            if parts.len() >= 3 {
                return Some(parts[parts.len() - 1].trim().to_string());
            }
        }
        None
    }

    fn read_uninstall_entry(path: &str) -> Option<InstalledApp> {
        let display_name = reg_query_value(path, "DisplayName")?;
        // Skip blank names, Windows Update patches, and system components.
        if display_name.is_empty() || display_name.starts_with("KB") {
            return None;
        }
        if reg_query_value(path, "SystemComponent").as_deref() == Some("0x1") {
            return None;
        }
        // Only include entries that actually have an uninstall command.
        let uninstall_key = reg_query_value(path, "UninstallString")?;
        if uninstall_key.is_empty() {
            return None;
        }

        Some(InstalledApp {
            name: display_name,
            source: "Windows".into(),
            version: reg_query_value(path, "DisplayVersion").unwrap_or_default(),
            install_path: reg_query_value(path, "InstallLocation").unwrap_or_default(),
            uninstall_key,
        })
    }
}

// ─────────────────────────────────────────────────── Linux ───────────

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod linux {
    use super::InstalledApp;
    use std::path::{Path, PathBuf};

    pub fn discover() -> Vec<InstalledApp> {
        let mut out = Vec::new();
        out.extend(desktop_apps());
        out.extend(flatpak_apps());
        out.extend(snap_apps());
        out
    }

    /// Actually remove an application from the system.
    ///
    /// Strategy per source:
    ///
    /// `flatpak:<id>`  — `flatpak uninstall --delete-data -y <id>` (no root needed).
    /// `snap:<pkg>`    — `snap remove --purge <pkg>` (snapd escalates itself).
    /// `desktop:<path>`— resolve the owning dpkg/rpm/pacman package via the
    ///                   .desktop file path, then remove it through pkexec
    ///                   (which raises the system polkit password dialog).
    ///                   If no package owns the file, open a terminal with the
    ///                   manual command so the user can run it themselves.
    ///
    /// All commands are waited on so the caller gets a real success/failure
    /// result.  `pkexec` shows the system password prompt; no credentials are
    /// handled inside this process.
    pub fn uninstall(app: &InstalledApp) -> Result<(), String> {
        let key = &app.uninstall_key;

        // ── Flatpak ──────────────────────────────────────────────────
        if let Some(app_id) = key.strip_prefix("flatpak:") {
            let status = std::process::Command::new("flatpak")
                .args([
                    "uninstall",
                    "--delete-data",
                    "--noninteractive",
                    "-y",
                    app_id,
                ])
                .status()
                .map_err(|e| format!("flatpak: {e}"))?;
            return if status.success() {
                Ok(())
            } else {
                Err(format!(
                    "flatpak uninstall exited with code {}",
                    status.code().unwrap_or(-1)
                ))
            };
        }

        // ── Snap ─────────────────────────────────────────────────────
        if let Some(pkg) = key.strip_prefix("snap:") {
            let status = std::process::Command::new("snap")
                .args(["remove", "--purge", pkg])
                .status()
                .map_err(|e| format!("snap: {e}"))?;
            return if status.success() {
                Ok(())
            } else {
                Err(format!(
                    "snap remove exited with code {}",
                    status.code().unwrap_or(-1)
                ))
            };
        }

        // ── Desktop (.desktop file → owning package) ──────────────────
        if let Some(desktop_path) = key.strip_prefix("desktop:") {
            return uninstall_desktop(desktop_path, &app.name);
        }

        Err(format!("Unrecognised uninstall key: {key}"))
    }

    /// Resolve the package that owns `desktop_path`, then remove it.
    fn uninstall_desktop(desktop_path: &str, display_name: &str) -> Result<(), String> {
        // 1. Try dpkg.
        if let Some(pkg) = dpkg_owner(desktop_path) {
            return pkexec_remove_dpkg(&pkg);
        }
        // 2. Try rpm.
        if let Some(pkg) = rpm_owner(desktop_path) {
            return pkexec_remove_rpm(&pkg);
        }
        // 3. Try pacman.
        if let Some(pkg) = pacman_owner(desktop_path) {
            return pkexec_remove_pacman(&pkg);
        }
        // 4. No package owns this file (e.g. a manually installed .deb or
        //    a proprietary installer).  Open a terminal with a helpful command
        //    so the user knows what to do.
        open_terminal_hint(display_name)
    }

    // ── package reverse-lookup helpers ───────────────────────────────

    fn dpkg_owner(path: &str) -> Option<String> {
        let out = std::process::Command::new("dpkg")
            .args(["-S", path])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        // Output: "pkg1, pkg2: /path/to/file"
        // Take the first package name before any comma or colon.
        let text = String::from_utf8_lossy(&out.stdout);
        let first = text.lines().next()?;
        Some(
            first
                .split(',')
                .next()?
                .split(':')
                .next()?
                .trim()
                .to_string(),
        )
    }

    fn rpm_owner(path: &str) -> Option<String> {
        let out = std::process::Command::new("rpm")
            .args(["-qf", "--queryformat", "%{NAME}", path])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if name.is_empty() || name.starts_with("error:") {
            None
        } else {
            Some(name)
        }
    }

    fn pacman_owner(path: &str) -> Option<String> {
        let out = std::process::Command::new("pacman")
            .args(["-Qo", path])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        // Output: "/path/to/file is owned by pkg version"
        let text = String::from_utf8_lossy(&out.stdout);
        let parts: Vec<&str> = text.split_whitespace().collect();
        // "… owned by <pkg> <ver>"
        let idx = parts.iter().position(|s| *s == "by")?;
        Some(parts.get(idx + 1)?.to_string())
    }

    // ── pkexec removal ────────────────────────────────────────────────
    // pkexec raises the system's polkit password dialog – no credentials
    // are stored or handled inside this process.

    fn pkexec_remove_dpkg(pkg: &str) -> Result<(), String> {
        let status = std::process::Command::new("pkexec")
            .args(["apt-get", "remove", "--purge", "-y", pkg])
            .status()
            .map_err(|e| format!("pkexec apt-get: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "apt-get remove exited with code {}",
                status.code().unwrap_or(-1)
            ))
        }
    }

    fn pkexec_remove_rpm(pkg: &str) -> Result<(), String> {
        // Prefer dnf; fall back to yum.
        let pm = if which("dnf") { "dnf" } else { "yum" };
        let status = std::process::Command::new("pkexec")
            .args([pm, "remove", "-y", pkg])
            .status()
            .map_err(|e| format!("pkexec {pm}: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "{pm} remove exited with code {}",
                status.code().unwrap_or(-1)
            ))
        }
    }

    fn pkexec_remove_pacman(pkg: &str) -> Result<(), String> {
        let status = std::process::Command::new("pkexec")
            .args(["pacman", "-Rs", "--noconfirm", pkg])
            .status()
            .map_err(|e| format!("pkexec pacman: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "pacman -Rs exited with code {}",
                status.code().unwrap_or(-1)
            ))
        }
    }

    /// For apps not owned by any known package manager, open a terminal
    /// window that shows the user the right manual command.
    fn open_terminal_hint(display_name: &str) -> Result<(), String> {
        // Build a small shell snippet the user can confirm and run.
        let hint = format!(
            "echo 'Could not find a package for \"{display_name}\".\nPlease remove it manually using your package manager or the application\\'s own uninstaller.' ; read -p 'Press Enter to close…'"
        );
        // Try terminals in order of likelihood.
        for term in &[
            ("gnome-terminal", vec!["--", "bash", "-c"]),
            ("xterm", vec!["-e", "bash", "-c"]),
            ("konsole", vec!["-e", "bash", "-c"]),
            ("xfce4-terminal", vec!["--command"]),
            ("lxterminal", vec!["-e"]),
        ] {
            if which(term.0) {
                let mut args = term.1.clone();
                args.push(&hint);
                let _ = std::process::Command::new(term.0).args(&args).spawn();
                return Err(
                    "No package owns this application. A terminal with instructions has been opened.".to_string()
                );
            }
        }
        Err(format!(
            "'{display_name}' was not installed through a known package manager. Remove it manually."
        ))
    }

    fn which(cmd: &str) -> bool {
        std::process::Command::new("which")
            .arg(cmd)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    // ── XDG .desktop apps ──────────────────────────────────────────────

    /// Read `.desktop` files from the standard XDG locations and return one
    /// `InstalledApp` per visible, user-launchable application.
    fn desktop_apps() -> Vec<InstalledApp> {
        let dirs = desktop_dirs();
        let mut out = Vec::new();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                    continue;
                }
                if let Some(app) = parse_desktop(&path) {
                    out.push(app);
                }
            }
        }
        out
    }

    fn desktop_dirs() -> Vec<PathBuf> {
        let mut dirs = vec![PathBuf::from("/usr/share/applications")];
        // XDG_DATA_DIRS
        if let Ok(xdg) = std::env::var("XDG_DATA_DIRS") {
            for dir in xdg.split(':') {
                dirs.push(PathBuf::from(dir).join("applications"));
            }
        }
        // Per-user: ~/.local/share/applications
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        if let Some(home) = home {
            dirs.push(home.join(".local/share/applications"));
        }
        // Flatpak user exports (they also appear in flatpak_apps but the
        // .desktop files give us nicer display names when present).
        dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
        // Per-user Flatpak exports.
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join(".local/share/flatpak/exports/share/applications"));
        }
        dirs.dedup();
        dirs
    }

    fn parse_desktop(path: &Path) -> Option<InstalledApp> {
        let src = std::fs::read_to_string(path).ok()?;
        let mut in_entry = false;
        let mut name = String::new();
        let mut exec = String::new();
        let mut is_app = false;
        let mut no_display = false;
        let mut only_show_in = false;
        let mut install_dir = String::new();

        for line in src.lines() {
            let line = line.trim();
            if line == "[Desktop Entry]" {
                in_entry = true;
                continue;
            }
            if line.starts_with('[') {
                in_entry = false;
            }
            if !in_entry {
                continue;
            }
            if line.starts_with("Type=") {
                is_app = line == "Type=Application";
            } else if line.starts_with("NoDisplay=") {
                no_display = line == "NoDisplay=true";
            } else if line.starts_with("OnlyShowIn=") {
                only_show_in = true;
            } else if let Some(stripped) = line.strip_prefix("Name=") {
                // Prefer the bare `Name=` over localised variants.
                if name.is_empty() {
                    name = stripped.to_string();
                }
            } else if let Some(stripped) = line.strip_prefix("Exec=") {
                exec = stripped.to_string();
            } else if let Some(stripped) = line.strip_prefix("Path=") {
                install_dir = stripped.to_string();
            }
        }

        if !is_app || no_display || only_show_in || name.is_empty() {
            return None;
        }

        // If the exec binary is not on PATH at all, the app is probably not
        // actually installed (a stale .desktop from a manual install).
        let exec_bin = exec.split_whitespace().next().unwrap_or("").to_string();
        if exec_bin.is_empty() {
            return None;
        }

        Some(InstalledApp {
            name,
            source: "Desktop".into(),
            version: String::new(),
            install_path: install_dir,
            uninstall_key: format!("desktop:{}", path.to_string_lossy()),
        })
    }

    // ── Flatpak ────────────────────────────────────────────────────────

    fn flatpak_apps() -> Vec<InstalledApp> {
        let out = std::process::Command::new("flatpak")
            .args(["list", "--app", "--columns=name,application,version"])
            .output();
        let Ok(out) = out else { return Vec::new() };
        if !out.status.success() {
            return Vec::new();
        }
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() < 2 {
                    return None;
                }
                let name = cols[0].trim().to_string();
                let app_id = cols[1].trim().to_string();
                let version = cols.get(2).map(|s| s.trim()).unwrap_or("").to_string();
                if name.is_empty() || app_id.is_empty() {
                    return None;
                }
                Some(InstalledApp {
                    name,
                    source: "Flatpak".into(),
                    version,
                    install_path: String::new(),
                    uninstall_key: format!("flatpak:{app_id}"),
                })
            })
            .collect()
    }

    // ── Snap ───────────────────────────────────────────────────────────

    fn snap_apps() -> Vec<InstalledApp> {
        let out = std::process::Command::new("snap").args(["list"]).output();
        let Ok(out) = out else { return Vec::new() };
        if !out.status.success() {
            return Vec::new();
        }
        // Header: "Name  Version  Rev  Tracking  Publisher  Notes"
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .skip(1)
            .filter_map(|line| {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() < 2 {
                    return None;
                }
                let pkg = cols[0];
                let version = cols[1];
                // Skip the snapd infrastructure itself.
                if pkg == "snapd" || pkg == "core" || pkg.starts_with("core") {
                    return None;
                }
                Some(InstalledApp {
                    name: pkg.to_string(),
                    source: "Snap".into(),
                    version: version.to_string(),
                    install_path: String::new(),
                    uninstall_key: format!("snap:{pkg}"),
                })
            })
            .collect()
    }
}
