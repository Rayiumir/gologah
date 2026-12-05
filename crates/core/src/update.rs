// Self-update from GitHub releases: find a newer release, download the
// installer for this system, check it, then hand over to a small helper that
// waits for the app to exit, runs the installer and starts the app again.
//
// Everything here is UI-free. The desktop app drives it from `src/app/update_ui.rs`.
//
// Which file counts as "the installer" (by extension, for the running OS):
// - Windows: `.msi` (preferred) or `.exe`
// - Linux:   `.deb`
//
// Downloads must come from this repository's release page over HTTPS. When
// GitHub publishes a SHA-256 digest for the file it is checked as well.

use anyhow::{Context, Result, anyhow, bail};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const REPO: &str = "Rayiumir/gologah";
pub const RELEASES_URL: &str = "https://github.com/Rayiumir/gologah/releases";

// Ed25519 public key (hex) of the release signing key. While empty, updates
// rely on the HTTPS origin plus the SHA-256 digest GitHub publishes for every
// asset. Once releases carry `<asset>.sig` sidecars and this key is set,
// unsigned installers are refused outright.
pub const RELEASE_SIGNING_PUBKEY: &str = "";

// Switches for a `.exe` installer. Empty shows the installer's own wizard.
// Use `&["/S"]` for NSIS or `&["/VERYSILENT", "/NORESTART"]` for Inno Setup
// to install without any window. (`.msi` files always install passively.)
pub const WINDOWS_EXE_ARGS: &[&str] = &[];

const SCRATCH_DIR: &str = "gologah-update";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    // Lower-case hex SHA-256, when GitHub provides one.
    pub sha256: Option<String>,
    // Download URL of a detached Ed25519 signature sidecar, when published.
    pub signature_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    // `1.1.0`, without the `v` of the tag.
    pub version: String,
    pub page_url: String,
    // Release notes, flattened to plain lines.
    pub notes: String,
    // The installer for this system; `None` when the release has none.
    pub asset: Option<Asset>,
}

// ---------- Versions ----------

// `v1.2.3`, `v.1.2.3` and `1.2` all parse; anything after the digits of a
// part (`3-rc1`) is ignored.
fn parse_version(tag: &str) -> Option<Vec<u64>> {
    let digits = tag.trim().trim_start_matches(|c: char| !c.is_ascii_digit());
    let parts: Vec<u64> = digits
        .split('.')
        .map_while(|p| {
            let n: String = p.chars().take_while(char::is_ascii_digit).collect();
            n.parse().ok()
        })
        .collect();
    (!parts.is_empty()).then_some(parts)
}

pub fn clean_version(tag: &str) -> String {
    parse_version(tag).map_or_else(
        || tag.trim().to_string(),
        |v| v.iter().map(u64::to_string).collect::<Vec<_>>().join("."),
    )
}

// True when `candidate` is a higher version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let (Some(mut a), Some(mut b)) = (parse_version(candidate), parse_version(current)) else {
        return false;
    };
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    a > b
}

// ---------- Release lookup ----------

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

// Is this file built for another CPU than `arch` (as in `std::env::consts::ARCH`)?
fn other_arch(name: &str, arch: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let arm = ["aarch64", "arm64", "armv7", "armhf"]
        .iter()
        .any(|t| name.contains(t));
    let x86 = ["x86_64", "amd64", "x64", "win64"]
        .iter()
        .any(|t| name.contains(t));
    match arch {
        "x86_64" => arm,
        "aarch64" => x86,
        _ => false,
    }
}

// Lower is better; `None` means "not an installer for this system".
fn installer_rank(name: &str, os: &str, arch: &str) -> Option<u8> {
    let lower = name.to_ascii_lowercase();
    if other_arch(&lower, arch) {
        return None;
    }
    match os {
        "windows" if lower.ends_with(".msi") => Some(0),
        "windows" if lower.ends_with(".exe") => Some(1),
        "linux" if lower.ends_with(".deb") => Some(0),
        _ => None,
    }
}

fn is_release_url(url: &str) -> bool {
    url.starts_with(&format!("https://github.com/{REPO}/releases/download/"))
}

// Release notes as a few plain lines: no headings, bullets or emphasis marks.
fn plain_notes(markdown: &str) -> String {
    let lines: Vec<String> = markdown
        .lines()
        .map(|l| {
            let l = l.trim().trim_start_matches('#').trim();
            let l = l.strip_prefix(['-', '*', '+']).map_or(l, str::trim);
            l.replace(['`', '*', '_'], "")
        })
        .filter(|l| !l.is_empty())
        .take(8)
        .collect();
    let text = lines.join("\n");
    if text.chars().count() > 600 {
        text.chars().take(600).collect::<String>() + "…"
    } else {
        text
    }
}

// Read GitHub's "latest release" JSON. Returns `None` when it isn't newer than
// `current`, or is a draft or pre-release.
pub fn release_from_json(
    json: &str,
    current: &str,
    os: &str,
    arch: &str,
) -> Result<Option<Release>> {
    let r: ApiRelease = serde_json::from_str(json).context("unexpected GitHub release response")?;
    if r.draft || r.prerelease || !is_newer(&r.tag_name, current) {
        return Ok(None);
    }
    let installer_name = r
        .assets
        .iter()
        .filter(|a| is_release_url(&a.browser_download_url))
        .filter_map(|a| installer_rank(&a.name, os, arch).map(|rank| (rank, a.name.clone())))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, name)| name);
    let sidecar = installer_name.as_ref().and_then(|name| {
        r.assets
            .iter()
            .find(|s| s.name == format!("{name}.sig"))
            .map(|s| s.browser_download_url.clone())
    });
    let asset = r
        .assets
        .into_iter()
        .filter(|a| is_release_url(&a.browser_download_url))
        .filter_map(|a| installer_rank(&a.name, os, arch).map(|rank| (rank, a)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, a)| Asset {
            sha256: a
                .digest
                .as_deref()
                .and_then(|d| d.strip_prefix("sha256:"))
                .map(str::to_ascii_lowercase),
            name: a.name.clone(),
            url: a.browser_download_url,
            size: a.size,
            // The signature sidecar, if the release ships one for this file.
            signature_url: sidecar,
        });
    Ok(Some(Release {
        version: clean_version(&r.tag_name),
        page_url: r.html_url,
        notes: plain_notes(r.body.as_deref().unwrap_or("")),
        asset,
    }))
}

// Honours `HTTPS_PROXY` / `ALL_PROXY` like the Steam client does.
fn agent(https_only: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(https_only)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .user_agent(concat!("gologah/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

// Ask GitHub for the latest release and return it when it's newer than this build.
pub fn check(current: &str) -> Result<Option<Release>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut resp = match agent(true)
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .call()
    {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(404)) => return Ok(None), // nothing published yet
        Err(e) => {
            return Err(anyhow!(e)).context(crate::i18n::t(
                "اتصال به گیت‌هاب برقرار نشد (اینترنت یا فیلترشکن را بررسی کنید)",
                "Could not reach GitHub (check your connection or proxy)",
            ));
        }
    };
    let json = resp
        .body_mut()
        .read_to_string()
        .context("unreadable GitHub response")?;
    release_from_json(&json, current, std::env::consts::OS, std::env::consts::ARCH)
}

// ---------- Download ----------

pub fn scratch_dir() -> PathBuf {
    std::env::temp_dir().join(SCRATCH_DIR)
}

// Remove installers left by an earlier update. Called at start-up, when the
// helper from that update has long finished.
pub fn clean_scratch() {
    let _ = std::fs::remove_dir_all(scratch_dir());
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// Download `asset` into `dir`, reporting `(done, total)` bytes. Returns `None`
// if `cancel` was set. The file is checked against the published size and
// SHA-256 before it is returned, and a bad file is deleted.
pub fn download(
    asset: &Asset,
    dir: &Path,
    cancel: &AtomicBool,
    on_progress: impl FnMut(u64, u64),
) -> Result<Option<PathBuf>> {
    download_with(&agent(true), asset, dir, cancel, on_progress)
}

fn download_with(
    agent: &ureq::Agent,
    asset: &Asset,
    dir: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<Option<PathBuf>> {
    // Never let a name from the network choose where the file goes.
    let name = Path::new(&asset.name)
        .file_name()
        .ok_or_else(|| anyhow!("invalid file name"))?;
    std::fs::create_dir_all(dir)?;
    let target = dir.join(name);
    let part = dir.join(format!("{}.part", name.to_string_lossy()));

    let mut response = agent.get(&asset.url).call().context(crate::i18n::t(
        "دانلود به‌روزرسانی ناموفق بود (اینترنت یا فیلترشکن را بررسی کنید)",
        "The update download failed (check your connection or proxy)",
    ))?;
    let total = response.body().content_length().unwrap_or(asset.size);
    let mut reader = response.body_mut().as_reader();
    let mut file = std::fs::File::create(&part)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let (mut done, mut last_report) = (0u64, Instant::now());
    on_progress(0, total);

    let result = (|| -> Result<bool> {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let n = reader
                .read(&mut buf)
                .context("the download was interrupted")?;
            if n == 0 {
                return Ok(true);
            }
            file.write_all(&buf[..n])?;
            hasher.update(&buf[..n]);
            done += n as u64;
            if last_report.elapsed() >= Duration::from_millis(80) {
                on_progress(done, total);
                last_report = Instant::now();
            }
        }
    })();
    drop(file);
    let finished = match result {
        Ok(f) => f,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    if !finished {
        let _ = std::fs::remove_file(&part);
        return Ok(None);
    }
    on_progress(done, total.max(done));

    let verdict = verify(asset, done, &hex(&hasher.finalize()));
    if let Err(e) = verdict {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    // Release signature (Ed25519), when the project publishes one. A missing
    // sidecar fails the install once the signing key is configured.
    if let Err(e) = check_signature(agent, asset, &part) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    let _ = std::fs::remove_file(&target);
    std::fs::rename(&part, &target)?;
    Ok(Some(target))
}

// Download and check the `.sig` sidecar, if one is published and a signing
// key is configured.
fn check_signature(agent: &ureq::Agent, asset: &Asset, file: &Path) -> Result<()> {
    let key = signing_key()?;
    let Some(key) = key else {
        return Ok(()); // no key published yet; HTTPS + digest still apply
    };
    let Some(url) = &asset.signature_url else {
        bail!(crate::i18n::t(
            "این انتشار امضای جداگانه ندارد و نصب خودکار متوقف شد",
            "This release ships no signature sidecar; the automatic install was stopped",
        ));
    };
    let mut response = agent
        .get(url)
        .call()
        .context("the signature sidecar could not be downloaded")?;
    let mut sidecar = Vec::new();
    response
        .body_mut()
        .as_reader()
        .read_to_end(&mut sidecar)
        .context("the signature sidecar could not be read")?;
    let message = std::fs::read(file).context("the downloaded file could not be re-read")?;
    verify_signature(&message, &sidecar, &key)
}

fn verify(asset: &Asset, size: u64, sha256: &str) -> Result<()> {
    if asset.size != 0 && size != asset.size {
        bail!(crate::tf!(
            "فایل دانلودشده کامل نیست ({} از {} بایت)",
            "The downloaded file is incomplete ({} of {} bytes)",
            size,
            asset.size
        ));
    }
    if let Some(expected) = &asset.sha256
        && !expected.eq_ignore_ascii_case(sha256)
    {
        bail!(crate::i18n::t(
            "امضای SHA-256 فایل دانلودشده با انتشار گیت‌هاب نمی‌خواند؛ نصب انجام نشد",
            "The downloaded file doesn't match the SHA-256 published on GitHub; it was not installed",
        ));
    }
    Ok(())
}

// The configured release-signing key, if any. An empty constant means the
// project has not published signatures yet; a malformed constant is a build
// configuration error and is reported as one.
fn signing_key() -> Result<Option<VerifyingKey>> {
    if RELEASE_SIGNING_PUBKEY.is_empty() {
        return Ok(None);
    }
    let bytes =
        hex_decode(RELEASE_SIGNING_PUBKEY).context("RELEASE_SIGNING_PUBKEY is not valid hex")?;
    if bytes.len() != 32 {
        bail!("RELEASE_SIGNING_PUBKEY must be 32 bytes of hex");
    }
    let key = VerifyingKey::from_bytes(&bytes.try_into().expect("32 bytes"))
        .context("RELEASE_SIGNING_PUBKEY is not a valid Ed25519 key")?;
    Ok(Some(key))
}

// Verify a detached Ed25519 signature over `message`. The sidecar may be raw
// 64 bytes, hex or base64 of the signature, or an armored PEM-style block.
fn verify_signature(message: &[u8], sidecar: &[u8], key: &VerifyingKey) -> Result<()> {
    let bytes: Vec<u8> = if sidecar.starts_with(b"-----BEGIN") {
        base64_armored(sidecar)
    } else if sidecar.len() == 64 {
        sidecar.to_vec()
    } else {
        let text = String::from_utf8_lossy(sidecar);
        let trimmed = text.trim();
        hex_decode(trimmed)
            .or_else(|| base64_decode(trimmed))
            .with_context(|| "signature sidecar is neither hex, base64, nor raw bytes")?
    };
    if bytes.len() != 64 {
        bail!("signature sidecar is not an Ed25519 signature (expected 64 bytes)");
    }
    let signature = Signature::from_slice(&bytes).context("malformed Ed25519 signature")?;
    key.verify(message, &signature).map_err(|_| {
        anyhow!(crate::i18n::t(
            "امضای فایل به‌روزرسانی معتبر نیست؛ نصب انجام نشد",
            "The update file's signature is invalid; it was not installed",
        ))
    })
}

fn base64_armored(sidecar: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(sidecar);
    let body: String = text
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect::<Vec<_>>()
        .join("");
    base64_decode(&body).unwrap_or_default()
}

// Standard base64 with or without padding, RFC 4648.
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let stripped: Vec<u8> = text
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    let mut out = Vec::with_capacity(stripped.len() * 3 / 4 + 3);
    for chunk in stripped.chunks(4) {
        let mut values = [0u32; 4];
        for (i, &b) in chunk.iter().enumerate() {
            values[i] = T.iter().position(|&c| c == b)? as u32;
        }
        let n = (values[0] << 18) | (values[1] << 12) | (values[2] << 6) | values[3];
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        // 4 symbols decode to 3 bytes, 3 to 2, 2 to 1.
        out.extend_from_slice(&bytes[..chunk.len() * 3 / 4]);
    }
    Some(out)
}

fn hex_decode(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks(2) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

// ---------- Install and restart ----------

// What to run once the app has exited, and what to start afterwards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub install: Vec<String>,
    // Windows only: the installer needs administrator rights (`.msi`).
    pub elevate: bool,
    pub relaunch: PathBuf,
}

#[cfg(unix)]
fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

// The command that installs `installer` on this system.
pub fn plan_for(installer: &Path, exe: &Path) -> Result<Plan> {
    let file = installer.to_string_lossy().into_owned();
    let ext = installer
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let relaunch = exe.to_path_buf();
    match (std::env::consts::OS, ext.as_str()) {
        ("windows", "msi") => Ok(Plan {
            install: ["msiexec", "/i", &file, "/passive", "/norestart"]
                .map(String::from)
                .to_vec(),
            elevate: true,
            relaunch,
        }),
        ("windows", "exe") => {
            let mut install = vec![file];
            install.extend(WINDOWS_EXE_ARGS.iter().map(|a| a.to_string()));
            Ok(Plan {
                install,
                elevate: false,
                relaunch,
            })
        }
        #[cfg(unix)]
        ("linux", "deb") => {
            if !on_path("pkexec") {
                bail!(crate::i18n::t(
                    "برای نصب خودکار به pkexec (polkit) نیاز است؛ فایل را دستی نصب کنید",
                    "Automatic install needs pkexec (polkit); install the file by hand instead",
                ));
            }
            // apt resolves dependencies; the polkit dialog asks for the password.
            let install = [
                "pkexec",
                "env",
                "DEBIAN_FRONTEND=noninteractive",
                "apt-get",
                "install",
                "-y",
                &file,
            ];
            Ok(Plan {
                install: install.map(String::from).to_vec(),
                elevate: false,
                relaunch,
            })
        }
        _ => bail!(crate::i18n::t(
            "این نوع فایل روی این سیستم خودکار نصب نمی‌شود",
            "This kind of file can't be installed automatically on this system",
        )),
    }
}

// The path to start again after the update. A binary that was replaced while
// running shows up as "… (deleted)" on Linux.
pub fn current_exe() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let s = exe.to_string_lossy();
    Ok(PathBuf::from(s.strip_suffix(" (deleted)").unwrap_or(&s)))
}

// Start a detached helper that waits for process `pid` to exit, runs the
// installer, and then starts the app again (also when the install failed, so
// the user is never left without the app).
#[cfg(unix)]
pub fn spawn_helper(plan: &Plan, pid: u32) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let script = r#"pid=$1; relaunch=$2; shift 2
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
"$@"
exec "$relaunch""#;
    Command::new("sh")
        .args(["-c", script, "sh", &pid.to_string()])
        .arg(&plan.relaunch)
        .args(&plan.install)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0) // outlives this process
        .spawn()
        .map(drop)
}

#[cfg(windows)]
pub fn spawn_helper(plan: &Plan, pid: u32) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    let q = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let (program, args) = plan.install.split_first().expect("install command");
    let mut start = format!("Start-Process -FilePath {} -Wait", q(program));
    if !args.is_empty() {
        let list: Vec<String> = args.iter().map(|a| q(a)).collect();
        start += &format!(" -ArgumentList {}", list.join(","));
    }
    if plan.elevate {
        start += " -Verb RunAs";
    }
    let script = format!(
        "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; {start}; Start-Process -FilePath {}",
        q(&plan.relaunch.to_string_lossy())
    );
    Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
        .spawn()
        .map(drop)
}

#[cfg(not(any(unix, windows)))]
pub fn spawn_helper(_: &Plan, _: u32) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "automatic updates are not supported on this system",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    const DL: &str = "https://github.com/Rayiumir/gologah/releases/download";

    // GitHub's "latest release" JSON; `extra` is one more asset (a JSON value) to add.
    fn payload(tag: &str, extra: Option<serde_json::Value>) -> String {
        let asset = |name: &str, size: u64| serde_json::json!({ "name": name, "size": size, "browser_download_url": format!("{DL}/{tag}/{name}") });
        let mut first = asset("gologah_1.1.0_amd64.deb", 9_420_000);
        first["digest"] = "sha256:ABCDEF".into();
        let mut assets = vec![
            first,
            asset("gologah_1.1.0_arm64.deb", 9_000_000),
            asset("gologah-setup.exe", 8_800_000),
            asset("gologah.msi", 8_700_000),
            asset("SHA256SUMS.txt", 300),
        ];
        assets.extend(extra);
        serde_json::json!({
            "tag_name": tag,
            "html_url": format!("https://github.com/Rayiumir/gologah/releases/tag/{tag}"),
            "draft": false,
            "prerelease": false,
            "body": "## What's new\r\n- **Faster** scan\r\n- `Steam` search fix\r\n\r\n",
            "assets": assets,
        })
        .to_string()
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("v1.1.0", "1.0.0"));
        assert!(is_newer("v.1.0.1", "1.0.0")); // the odd tag style of v.1.0.0
        assert!(is_newer("1.10.0", "1.9.9")); // not a string comparison
        assert!(is_newer("2", "1.9"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("1.0", "1.0.0"));
        assert!(!is_newer("0.9.9", "1.0.0"));
        assert!(!is_newer("nightly", "1.0.0"));
        assert_eq!(clean_version("v.1.2.3-rc1"), "1.2.3");
    }

    #[test]
    fn picks_the_installer_for_each_system() {
        let json = payload("v1.1.0", None);
        let pick = |os, arch| {
            release_from_json(&json, "1.0.0", os, arch)
                .unwrap()
                .unwrap()
                .asset
                .map(|a| a.name)
        };
        assert_eq!(
            pick("linux", "x86_64").as_deref(),
            Some("gologah_1.1.0_amd64.deb")
        );
        assert_eq!(
            pick("linux", "aarch64").as_deref(),
            Some("gologah_1.1.0_arm64.deb")
        );
        assert_eq!(pick("windows", "x86_64").as_deref(), Some("gologah.msi")); // .msi before .exe
        assert_eq!(pick("macos", "aarch64"), None);
    }

    #[test]
    fn release_details_are_read() {
        let r = release_from_json(&payload("v1.1.0", None), "1.0.0", "linux", "x86_64")
            .unwrap()
            .unwrap();
        assert_eq!(r.version, "1.1.0");
        assert_eq!(r.notes, "What's new\nFaster scan\nSteam search fix");
        let a = r.asset.unwrap();
        assert_eq!((a.size, a.sha256.as_deref()), (9_420_000, Some("abcdef")));
    }

    #[test]
    fn nothing_to_offer_when_not_newer_or_not_final() {
        assert!(
            release_from_json(&payload("v1.0.0", None), "1.0.0", "linux", "x86_64")
                .unwrap()
                .is_none()
        );
        let pre = payload("v2.0.0", None).replace(r#""prerelease":false"#, r#""prerelease":true"#);
        assert!(
            release_from_json(&pre, "1.0.0", "linux", "x86_64")
                .unwrap()
                .is_none()
        );
        assert!(release_from_json("not json", "1.0.0", "linux", "x86_64").is_err());
    }

    #[test]
    fn files_from_other_places_are_never_offered() {
        let evil = serde_json::json!({ "name": "gologah_9.deb", "size": 1,
            "browser_download_url": "https://evil.example/gologah_9.deb" });
        let json = payload("v1.1.0", Some(evil)).replace("gologah_1.1.0_amd64.deb", "x.txt");
        let r = release_from_json(&json, "1.0.0", "linux", "x86_64")
            .unwrap()
            .unwrap();
        assert!(
            r.asset.is_none(),
            "an installer from another host was accepted"
        );
    }

    // A one-shot HTTP server on localhost that sends `body`.
    fn serve(body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/gologah.deb", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut req = [0u8; 2048];
            let _ = sock.read(&mut req);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            sock.write_all(head.as_bytes()).unwrap();
            for chunk in body.chunks(32 * 1024) {
                let _ = sock.write_all(chunk);
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        url
    }

    fn local_agent() -> ureq::Agent {
        ureq::Agent::config_builder()
            .https_only(false)
            .proxy(None)
            .build()
            .into()
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gologah-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn asset_for(body: &[u8], url: String) -> Asset {
        Asset {
            name: "gologah.deb".into(),
            url,
            size: body.len() as u64,
            sha256: Some(hex(&Sha256::digest(body))),
            signature_url: None,
        }
    }

    #[test]
    fn downloads_reports_progress_and_verifies() {
        let body: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let asset = asset_for(&body, serve(body.clone()));
        let dir = temp("ok");
        let mut seen = Vec::new();
        let path = download_with(
            &local_agent(),
            &asset,
            &dir,
            &AtomicBool::new(false),
            |d, t| seen.push((d, t)),
        )
        .unwrap()
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert!(!dir.join("gologah.deb.part").exists());
        assert_eq!(seen.first(), Some(&(0, 300_000)));
        assert_eq!(seen.last(), Some(&(300_000, 300_000)));
        assert!(
            seen.windows(2).all(|w| w[0].0 <= w[1].0),
            "progress went backwards"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_tampered_file_is_rejected_and_deleted() {
        let body = vec![7u8; 50_000];
        let mut asset = asset_for(&body, serve(body.clone()));
        asset.sha256 = Some("0".repeat(64));
        let dir = temp("bad");
        let err = download_with(
            &local_agent(),
            &asset,
            &dir,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("SHA-256"), "{err}");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "a rejected file was left behind"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_short_file_is_rejected() {
        let body = vec![1u8; 10_000];
        let mut asset = asset_for(&body, serve(body.clone()));
        asset.size = 20_000;
        let dir = temp("short");
        assert!(
            download_with(
                &local_agent(),
                &asset,
                &dir,
                &AtomicBool::new(false),
                |_, _| {}
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cancelling_stops_and_cleans_up() {
        let body = vec![3u8; 3_000_000]; // slow enough for a progress report mid-way
        let asset = asset_for(&body, serve(body.clone()));
        let dir = temp("cancel");
        let cancel = AtomicBool::new(false);
        let out = download_with(&local_agent(), &asset, &dir, &cancel, |d, _| {
            if d > 0 {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();
        assert!(out.is_none());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_name_cannot_escape_the_download_folder() {
        let body = vec![1u8; 1000];
        let mut asset = asset_for(&body, serve(body.clone()));
        asset.name = "../../escaped.deb".into();
        let dir = temp("escape");
        let path = download_with(
            &local_agent(),
            &asset,
            &dir,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap()
        .unwrap();
        assert_eq!(path, dir.join("escaped.deb"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn helper_waits_installs_then_starts_the_app_again() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp("helper");
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("log");
        let script = |name: &str, line: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{line}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let installer = script(
            "install.sh",
            &format!("echo installed:$1 >> {}", log.display()),
        );
        let app = script("app.sh", &format!("echo started >> {}", log.display()));
        // Stands in for the running app: the helper must wait until it is gone.
        let mut running = std::process::Command::new("sleep")
            .arg("1")
            .spawn()
            .unwrap();
        let plan = Plan {
            install: vec![installer.to_string_lossy().into(), "pkg.deb".into()],
            elevate: false,
            relaunch: app,
        };
        let began = Instant::now();
        spawn_helper(&plan, running.id()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !log.exists(),
            "the installer ran while the app was still running"
        );
        running.wait().unwrap();
        for _ in 0..50 {
            if std::fs::read_to_string(&log).is_ok_and(|s| s.contains("started")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "installed:pkg.deb\nstarted\n"
        );
        assert!(began.elapsed() >= Duration::from_millis(900));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn helper_starts_the_app_even_when_the_install_fails() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp("helper-fail");
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("started");
        let app = dir.join("app.sh");
        std::fs::write(&app, format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
        let plan = Plan {
            install: vec!["false".into()],
            elevate: false,
            relaunch: app,
        };
        spawn_helper(&plan, 0x7fff_fff0).unwrap(); // no such process: starts at once
        for _ in 0..50 {
            if marker.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(marker.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn deb_install_goes_through_polkit_and_apt() {
        let plan = plan_for(
            Path::new("/tmp/gologah-update/gologah.deb"),
            Path::new("/usr/bin/gologah"),
        );
        match plan {
            Ok(p) => {
                assert_eq!(p.install[0], "pkexec");
                assert!(p.install.contains(&"apt-get".to_string()));
                assert_eq!(p.install.last().unwrap(), "/tmp/gologah-update/gologah.deb");
            }
            Err(e) => assert!(e.to_string().contains("pkexec"), "{e}"), // polkit not installed here
        }
        assert!(plan_for(Path::new("/tmp/x.rpm"), Path::new("/usr/bin/gologah")).is_err());
    }

    #[test]
    fn signatures_verify_or_reject_tampering() {
        use ed25519_dalek::{Signer, SigningKey};
        // Fixed test key, not a real one.
        let seed = [7u8; 32];
        let signing = SigningKey::from_bytes(&seed);
        let verifying = signing.verifying_key();
        let message = b"gologah installer bytes";
        let signature = signing.sign(message);

        assert!(super::verify_signature(message, &signature.to_bytes(), &verifying).is_ok());
        // Hex sidecar.
        let hex: String = signature
            .to_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert!(super::verify_signature(message, hex.as_bytes(), &verifying).is_ok());
        // Tampered message fails.
        assert!(super::verify_signature(b"tampered", &signature.to_bytes(), &verifying).is_err());
        // Wrong length fails.
        assert!(super::verify_signature(message, &signature.to_bytes()[..32], &verifying).is_err());
    }

    #[test]
    fn base64_decode_matches_rfc4648() {
        assert_eq!(super::base64_decode("Zg==").unwrap(), b"f");
        assert_eq!(super::base64_decode("Zm8=").unwrap(), b"fo");
        assert_eq!(super::base64_decode("Zm9v").unwrap(), b"foo");
        assert_eq!(super::base64_decode("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(super::base64_decode("not base64!"), None);
    }

    #[test]
    fn hex_decode_round_trips() {
        assert_eq!(super::hex_decode("0aFF").unwrap(), vec![0x0a, 0xff]);
        assert_eq!(super::hex_decode("abc"), None);
        assert_eq!(super::hex_decode("zz"), None);
    }
}
