// Release builds on Windows use the GUI subsystem, so no console window
// opens next to the app.
// Two background threads feed the UI: one runs the (slow-ish) hardware scan
// and game discovery once, the other samples live load every second. Both
// hand results over a channel and wake the window; `poll` drains them.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod demo;
mod pages;
mod settings;
mod steam_ui;
mod style;
mod update_ui;

use gologah::analyze::{self, Analysis};
use gologah::games::{self, Evaluation, Game, installed::InstalledGame};
use gologah::hw::{self, SystemInfo};
use gologah::i18n::{self, Lang, t};
use gologah::monitor::{self, Diagnosis, Sample, Sampler};
use gologah::storage::{MonitorSession, Storage};
use gologah::tf;
use gologah::usage;
use rune::{
    AppSpec, Cx, Direction, El, Image, ImageCache, SurfaceFit, TextEdit, Tx, Waker, col, el, row,
    spacer, text,
};
use rune_kit::{Kit, Select, SelectAppearance};
use settings::Settings;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use style::{BODY, H1, SMALL, SMALL_STRONG, pal};

const FONTS: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/Vazirmatn-Regular.ttf"),
    include_bytes!("../../assets/fonts/Vazirmatn-Medium.ttf"),
    include_bytes!("../../assets/fonts/Vazirmatn-SemiBold.ttf"),
    include_bytes!("../../assets/fonts/Vazirmatn-Bold.ttf"),
];

// Samples kept for the charts (one per second).
pub const HISTORY: usize = 90;
// Samples the live diagnosis looks at.
pub const DIAG_WINDOW: usize = 30;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    System,
    Monitor,
    Games,
    Steam,
    Settings,
    Software,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GameFilter {
    Installed,
    All,
}

pub struct GameRow {
    pub eval: Evaluation,
    pub installed: Option<InstalledGame>,
}

pub struct Scan {
    sys: SystemInfo,
    db: Vec<Game>,
    installed: Vec<InstalledGame>,
    // The extra games file couldn't be read; the built-in list is used.
    db_error: Option<String>,
}

// One-line message under the header (report saved, settings error, …).
pub struct Notice {
    pub ok: bool,
    pub text: String,
    /// A file the message offers to open.
    pub open: Option<PathBuf>,
}

pub struct State {
    pub english: bool,
    pub tab: Tab,
    pub filter: GameFilter,
    pub expanded: Option<String>,
    pub sys: Option<SystemInfo>,
    pub analysis: Option<Analysis>,
    pub db: Vec<Game>,
    pub installed: Vec<InstalledGame>,
    pub games: Vec<GameRow>,
    pub unknown_installed: Vec<InstalledGame>,
    pub history: VecDeque<Sample>,
    pub diagnoses: Vec<Diagnosis>,
    // Snapshot scenes fill fixed data and keep the worker threads off.
    pub demo: bool,
    pub lang_open: bool,
    pub search: TextEdit,
    pub steam: steam_ui::SteamUi,
    pub steam_cache_fetched_at: Option<String>,
    pub steam_cache_stale: bool,
    pub waker: Option<Waker>,
    pub logo_cache: Option<ImageCache>,
    pub logo: Option<Image>,
    pub settings: Settings,
    pub cpu_field: TextEdit,
    pub gpu_field: TextEdit,
    pub scanning: bool,
    pub db_error: Option<String>,
    pub notice: Option<Notice>,
    pub update: update_ui::UpdateUi,
    pub storage: Option<Storage>,
    pub monitor_sessions: Vec<MonitorSession>,
    pub active_session: Option<i64>,
    pub selected_session: Option<i64>,
    monitor_gpu_signal: Arc<Mutex<Option<String>>>,
    scan_rx: Option<Receiver<Scan>>,
    sample_rx: Option<Receiver<Sample>>,
    // Software management page
    pub installed_apps: Vec<gologah::software::InstalledApp>,
    pub apps_loading: bool,
    pub software_error: Option<String>,
    pub sw_search: TextEdit,
    apps_rx: Option<Receiver<Result<Vec<gologah::software::InstalledApp>, String>>>,
    uninstall_rx: Option<Receiver<(String, Result<(), String>)>>,
}

fn init() -> State {
    let settings = settings::load();
    let monitor_gpu_signal = Arc::new(Mutex::new(settings.monitor_gpu_identity.clone()));
    i18n::set_lang(if settings.english { Lang::En } else { Lang::Fa });
    State {
        english: settings.english,
        tab: Tab::System,
        filter: GameFilter::Installed,
        expanded: None,
        sys: None,
        analysis: None,
        db: Vec::new(),
        installed: Vec::new(),
        games: Vec::new(),
        unknown_installed: Vec::new(),
        history: VecDeque::with_capacity(HISTORY),
        diagnoses: Vec::new(),
        demo: false,
        lang_open: false,
        search: TextEdit::new(""),
        steam: steam_ui::SteamUi::default(),
        steam_cache_fetched_at: None,
        steam_cache_stale: false,
        waker: None,
        logo_cache: None,
        logo: None,
        cpu_field: TextEdit::new(settings.cpu.as_deref().unwrap_or("")),
        gpu_field: TextEdit::new(settings.gpu.as_deref().unwrap_or("")),
        settings,
        scanning: false,
        db_error: None,
        notice: None,
        update: update_ui::UpdateUi::default(),
        storage: None,
        monitor_sessions: Vec::new(),
        active_session: None,
        selected_session: None,
        monitor_gpu_signal,
        scan_rx: None,
        sample_rx: None,
        installed_apps: Vec::new(),
        apps_loading: false,
        software_error: None,
        sw_search: TextEdit::new(""),
        apps_rx: None,
        uninstall_rx: None,
    }
}

fn setup(s: &mut State, wake: Waker) {
    let logo_cache = ImageCache::new(wake.clone());
    s.logo = Some(logo_cache.load(include_bytes!("../../logo/logo.png").to_vec()));
    s.logo_cache = Some(logo_cache);
    if s.demo {
        return;
    }
    match Storage::open_default() {
        Ok(storage) => {
            // Close what an earlier run left open first, so retention sees it.
            let tidy = storage
                .close_orphaned_monitor_sessions()
                .and_then(|_| storage.prune_monitor_sessions(s.settings.monitor_retention_days));
            if let Err(e) = tidy {
                s.notice = Some(Notice {
                    ok: false,
                    text: e.to_string(),
                    open: None,
                });
            }
            s.monitor_sessions = storage.monitor_sessions(500).unwrap_or_default();
            s.storage = Some(storage);
        }
        Err(e) => {
            s.notice = Some(Notice {
                ok: false,
                text: tf!(
                    "باز کردن پایگاه داده ممکن نشد: {}",
                    "Could not open local database: {}",
                    e
                ),
                open: None,
            })
        }
    }
    s.waker = Some(wake.clone());
    start_scan(s);
    start_apps_scan(s);
    std::thread::spawn(gologah::update::clean_scratch); // installer left by the last update
    update_ui::start_check(s, false);
    start_usage_ping(s);
    let (sample_tx, sample_rx) = channel();
    let monitor_gpu_signal = s.monitor_gpu_signal.clone();
    std::thread::spawn(move || {
        let mut sampler = Sampler::new();
        std::thread::sleep(Duration::from_millis(400));
        sampler.sample(); // baseline for CPU deltas
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let selected_gpu = monitor_gpu_signal
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            sampler.set_selected_gpu(selected_gpu);
            if sample_tx.send(sampler.sample()).is_err() {
                break; // window closed
            }
            wake();
        }
    });
    s.sample_rx = Some(sample_rx);
}

/// (Re)detect hardware and games with the current settings in the background.
pub fn start_scan(s: &mut State) {
    let Some(wake) = s.waker.clone() else { return };
    let overrides = s.settings.overrides();
    let games_file = s.settings.games_file.clone();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let sys = hw::detect(&overrides);
        let (db, db_error) = match games::load(games_file.as_deref()) {
            Ok(db) => (db, None),
            Err(e) => (
                games::load(None).unwrap_or_default(),
                Some(format!("{e:#}")),
            ),
        };
        let installed = games::installed::discover();
        if tx
            .send(Scan {
                sys,
                db,
                installed,
                db_error,
            })
            .is_ok()
        {
            wake();
        }
    });
    s.scan_rx = Some(rx); // a newer scan replaces any still running
    s.scanning = true;
}

/// Store the settings and rescan so overrides and the games file apply.
pub fn apply_settings(s: &mut State) {
    let field = |e: &TextEdit| Some(e.text.trim().to_string()).filter(|t| !t.is_empty());
    s.settings.cpu = field(&s.cpu_field);
    s.settings.gpu = field(&s.gpu_field);
    persist(s);
    start_scan(s);
}

/// Send the anonymous "still installed" ping when the user allowed it and a
/// day has passed. The time is recorded before sending, so a failed ping is
/// retried tomorrow instead of on every start.
pub fn start_usage_ping(s: &mut State) {
    if s.demo || s.settings.usage_ping != Some(true) {
        return;
    }
    let now = usage::unix_now();
    if !usage::due(s.settings.usage_ping_last, now) {
        return;
    }
    let id = match s.settings.install_id.clone() {
        Some(id) if usage::is_valid_id(&id) => id,
        _ => usage::new_install_id(),
    };
    s.settings.install_id = Some(id.clone());
    s.settings.usage_ping_last = now;
    persist(s);
    std::thread::spawn(move || {
        let _ = usage::send(&id); // best effort; never bothers the user
    });
}

/// The user's answer to the ping question. "No" also forgets the install id.
pub fn set_usage_ping(s: &mut State, allow: bool) {
    s.settings.usage_ping = Some(allow);
    if allow {
        persist(s);
        start_usage_ping(s);
    } else {
        s.settings.install_id = None;
        s.settings.usage_ping_last = 0;
        persist(s);
    }
}

pub fn persist(s: &mut State) {
    if s.demo {
        return;
    }
    if let Err(e) = settings::save(&s.settings) {
        s.notice = Some(Notice {
            ok: false,
            text: tf!(
                "ذخیره تنظیمات ناموفق بود: {}",
                "Couldn't save settings: {}",
                e
            ),
            open: None,
        });
    }
}

/// Write the HTML report (hardware, findings, live result, all games).
pub fn save_report(s: &State, path: &Path) -> std::io::Result<()> {
    let (Some(sys), Some(analysis)) = (&s.sys, &s.analysis) else {
        return Err(std::io::Error::other(t(
            "هنوز سخت‌افزار شناسایی نشده است",
            "Hardware detection hasn't finished",
        )));
    };
    let evaluations: Vec<_> = s
        .games
        .iter()
        .map(|g| (g.eval.clone(), g.installed.as_ref()))
        .collect();
    let unknown: Vec<&InstalledGame> = s.unknown_installed.iter().collect();
    let samples: Vec<Sample> = s.history.iter().cloned().collect();
    let summary = (samples.len() >= 3).then(|| monitor::summarize(&samples));
    let html = gologah::report::render(&gologah::report::ReportInput {
        sys,
        analysis,
        evaluations: &evaluations,
        unknown_installed: &unknown,
        monitor: summary.as_ref(),
        monitor_samples: &samples,
    });
    std::fs::write(path, html)
}

fn poll(s: &mut State, _t: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(scan) = s.scan_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        s.sys = Some(scan.sys);
        s.db = scan.db;
        s.installed = scan.installed;
        s.db_error = scan.db_error;
        s.scanning = false;
        if s.installed.is_empty() {
            s.filter = GameFilter::All;
        }
        s.scan_rx = None;
        recompute(s);
        tx.instant();
        changed = true;
    }
    let (steam_changed, steam_loaded) = s.steam.drain();
    if steam_loaded {
        if let (Some(storage), Some(game)) = (&s.storage, &s.steam.game) {
            match storage.save_steam_game(game) {
                Ok(fetched_at) => {
                    s.steam_cache_fetched_at = Some(fetched_at);
                    s.steam_cache_stale = false;
                }
                Err(e) => {
                    s.notice = Some(Notice {
                        ok: false,
                        text: e.to_string(),
                        open: None,
                    })
                }
            }
        }
        evaluate_steam(s);
    }
    changed |= steam_changed;
    changed |= update_ui::drain(s, tx);
    let samples: Vec<Sample> = s
        .sample_rx
        .as_ref()
        .map(|rx| rx.try_iter().collect())
        .unwrap_or_default();
    if !samples.is_empty() {
        let mut got = false;
        for sample in samples {
            let viewing_saved_session = s.active_session.is_none() && s.selected_session.is_some();
            let mut stop_recording = false;
            if let (Some(storage), Some(session_id)) = (&s.storage, s.active_session)
                && let Err(e) = storage.record_monitor_sample(session_id, &sample)
            {
                s.notice = Some(Notice {
                    ok: false,
                    text: tf!(
                        "ذخیره‌ی پایش ناموفق بود: {}",
                        "Could not save monitor sample: {}",
                        e
                    ),
                    open: None,
                });
                stop_recording = true;
            }
            if stop_recording {
                stop_monitor_recording(s);
            }
            if !viewing_saved_session {
                if s.history.len() == HISTORY {
                    s.history.pop_front();
                }
                s.history.push_back(sample);
            }
            got = true;
        }
        if got {
            if s.active_session.is_some() {
                refresh_monitor_sessions(s);
            }
            refresh_diagnoses(s);
            tx.instant();
            changed = true;
        }
    }
    // Drain the software-discovery background thread.
    if let Some(result) = s.apps_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        s.apps_loading = false;
        s.apps_rx = None;
        match result {
            Ok(apps) => s.installed_apps = apps,
            Err(e) => s.software_error = Some(e),
        }
        changed = true;
    }
    // Drain the uninstall background thread.
    if let Some((name, result)) = s.uninstall_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        s.uninstall_rx = None;
        match result {
            Ok(()) => {
                s.installed_apps.retain(|a| a.name != name);
                s.notice = Some(Notice {
                    ok: true,
                    text: tf!(
                        "«{}» با موفقیت حذف شد.",
                        "'{}' was successfully removed.",
                        name
                    ),
                    open: None,
                });
                start_scan(s);
            }
            Err(err) => {
                s.notice = Some(Notice {
                    ok: false,
                    text: tf!(
                        "حذف «{}» ناموفق بود: {}",
                        "Failed to remove '{}': {}",
                        name,
                        err
                    ),
                    open: None,
                });
            }
        }
        changed = true;
    }
    changed
}

pub fn start_monitor_recording(s: &mut State) {
    let Some(storage) = &s.storage else {
        s.notice = Some(Notice {
            ok: false,
            text: t("پایگاه داده در دسترس نیست", "Local database is unavailable").into(),
            open: None,
        });
        return;
    };
    match storage.start_monitor_session() {
        Ok(id) => {
            s.active_session = Some(id);
            s.selected_session = Some(id);
            s.history.clear();
            s.diagnoses.clear();
            refresh_monitor_sessions(s);
            s.notice = Some(Notice {
                ok: true,
                text: t("ضبط پایش شروع شد", "Monitor recording started").into(),
                open: None,
            });
        }
        Err(e) => {
            s.notice = Some(Notice {
                ok: false,
                text: e.to_string(),
                open: None,
            })
        }
    }
}

pub fn stop_monitor_recording(s: &mut State) {
    let Some(id) = s.active_session.take() else {
        return;
    };
    if let Some(storage) = &s.storage
        && let Err(e) = storage.stop_monitor_session(id)
    {
        s.notice = Some(Notice {
            ok: false,
            text: e.to_string(),
            open: None,
        });
    }
    refresh_monitor_sessions(s);
}

pub fn load_monitor_session(s: &mut State, id: i64) {
    let Some(storage) = &s.storage else { return };
    match storage.monitor_samples(id) {
        Ok(samples) => {
            s.history = samples
                .into_iter()
                .rev()
                .take(HISTORY)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            s.selected_session = Some(id);
            refresh_diagnoses(s);
        }
        Err(e) => {
            s.notice = Some(Notice {
                ok: false,
                text: e.to_string(),
                open: None,
            })
        }
    }
}

pub fn export_monitor_session(s: &mut State, id: i64, path: &Path) {
    let Some(storage) = &s.storage else { return };
    match storage
        .monitor_csv(id)
        .and_then(|csv| std::fs::write(path, csv).map_err(Into::into))
    {
        Ok(()) => {
            s.notice = Some(Notice {
                ok: true,
                text: tf!("CSV ذخیره شد: {}", "CSV saved: {}", path.display()),
                open: Some(path.to_path_buf()),
            })
        }
        Err(e) => {
            s.notice = Some(Notice {
                ok: false,
                text: e.to_string(),
                open: None,
            })
        }
    }
}

pub fn delete_monitor_session(s: &mut State, id: i64) {
    if s.active_session == Some(id) {
        stop_monitor_recording(s);
    }
    if let Some(storage) = &s.storage
        && let Err(e) = storage.delete_monitor_session(id)
    {
        s.notice = Some(Notice {
            ok: false,
            text: e.to_string(),
            open: None,
        });
        return;
    }
    if s.selected_session == Some(id) {
        s.selected_session = None;
        s.history.clear();
        s.diagnoses.clear();
    }
    refresh_monitor_sessions(s);
}

/// Launch a background thread to discover installed software and store the
/// result in `s.installed_apps`.  Safe to call from any state; a newer call
/// cancels the previous result.
pub fn start_apps_scan(s: &mut State) {
    let Some(wake) = s.waker.clone() else { return };
    s.apps_loading = true;
    s.software_error = None;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(gologah::software::discover)
            .map_err(|_| "Software discovery panicked".to_string());
        let _ = tx.send(result);
        wake();
    });
    s.apps_rx = Some(rx);
}

/// Uninstall a named application and clear its stored history.
///
/// History is cleared immediately (it is fast and non-blocking).
/// The actual OS uninstall runs on a background thread so the UI stays
/// responsive while pkexec waits for the user's password.  The result
/// is delivered back through `uninstall_rx` and shown as a notice.
pub fn delete_installed_app(s: &mut State, name: String) {
    // Clear stored history immediately.
    let steam_appid = s
        .installed
        .iter()
        .find(|g| g.name == name)
        .and_then(|g| g.steam_appid);

    if let Some(storage) = &s.storage
        && let Err(e) = storage.delete_app_history(&name, steam_appid)
    {
        s.notice = Some(Notice {
            ok: false,
            text: tf!(
                "پاک‌کردن داده‌ها ناموفق بود: {}",
                "Couldn't clear app history: {}",
                e
            ),
            open: None,
        });
        return;
    }

    let Some(app) = s.installed_apps.iter().find(|a| a.name == name).cloned() else {
        s.notice = Some(Notice {
            ok: false,
            text: tf!(
                "برنامه «{}» در فهرست پیدا نشد.",
                "App '{}' not found in the list.",
                name
            ),
            open: None,
        });
        return;
    };

    // Show "in progress" notice immediately.
    s.notice = Some(Notice {
        ok: true,
        text: tf!(
            "در حال حذف «{}»… لطفاً پنجره‌ی تأیید رمز عبور سیستم را تأیید کنید.",
            "Removing '{}'… confirm the system password prompt if one appears.",
            name
        ),
        open: None,
    });

    // Run the blocking uninstall on a background thread.
    let Some(wake) = s.waker.clone() else { return };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = gologah::software::uninstall(&app);
        let _ = tx.send((name, result));
        wake();
    });
    s.uninstall_rx = Some(rx);
}

pub fn set_monitor_retention(s: &mut State, days: u16) {
    s.settings.monitor_retention_days = days;
    persist(s);
    if let Some(storage) = &s.storage {
        match storage.prune_monitor_sessions(days) {
            Ok(_) => refresh_monitor_sessions(s),
            Err(e) => {
                s.notice = Some(Notice {
                    ok: false,
                    text: e.to_string(),
                    open: None,
                })
            }
        }
    }
}

pub fn set_fps_resolution(s: &mut State, width: u32, height: u32) {
    s.settings.resolution_width = width;
    s.settings.resolution_height = height;
    persist(s);
}

pub fn set_fps_quality(s: &mut State, preset: &'static str) {
    s.settings.quality_preset = preset.into();
    persist(s);
}

pub fn set_fps_upscaler(s: &mut State, upscaler: &'static str, mode: &'static str) {
    s.settings.upscaler = upscaler.into();
    s.settings.upscaler_mode = mode.into();
    persist(s);
}

pub fn set_monitor_gpu(s: &mut State, identity: Option<String>) {
    s.settings.monitor_gpu_identity = identity.clone();
    *s.monitor_gpu_signal
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = identity;
    persist(s);
}

pub fn set_game_gpu(s: &mut State, game_id: String, game_name: String, identity: Option<String>) {
    let result = s
        .storage
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("local database is unavailable"))
        .and_then(|storage| {
            storage.save_game_gpu_identity(&game_id, &game_name, identity.as_deref())
        });
    match result {
        Ok(()) => {
            s.notice = Some(Notice {
                ok: true,
                text: t("GPU پروفایل بازی ذخیره شد", "Game GPU profile saved").into(),
                open: None,
            })
        }
        Err(e) => {
            s.notice = Some(Notice {
                ok: false,
                text: e.to_string(),
                open: None,
            })
        }
    }
}

pub fn import_benchmarks_file(s: &mut State, path: &Path) {
    let result = std::fs::read_to_string(path)
        .map_err(anyhow::Error::from)
        .and_then(|json| gologah::benchmark::BenchmarkBundle::from_json(&json))
        .and_then(|bundle| {
            let Some(storage) = &s.storage else {
                anyhow::bail!("local database is unavailable");
            };
            storage.import_benchmarks(&bundle)
        });
    match result {
        Ok(count) => {
            s.notice = Some(Notice {
                ok: true,
                text: tf!(
                    "{} بنچمارک جدید وارد شد",
                    "Imported {} new benchmark(s)",
                    count
                ),
                open: None,
            })
        }
        Err(e) => {
            s.notice = Some(Notice {
                ok: false,
                text: e.to_string(),
                open: None,
            })
        }
    }
}

pub fn export_benchmarks_file(s: &mut State, path: &Path) {
    let result = s
        .storage
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("local database is unavailable"))
        .and_then(Storage::export_benchmarks)
        .and_then(|json| std::fs::write(path, json).map_err(Into::into));
    match result {
        Ok(()) => {
            s.notice = Some(Notice {
                ok: true,
                text: tf!(
                    "بنچمارک‌ها ذخیره شدند: {}",
                    "Benchmarks exported: {}",
                    path.display()
                ),
                open: Some(path.to_path_buf()),
            })
        }
        Err(e) => {
            s.notice = Some(Notice {
                ok: false,
                text: e.to_string(),
                open: None,
            })
        }
    }
}

fn refresh_monitor_sessions(s: &mut State) {
    if let Some(storage) = &s.storage {
        s.monitor_sessions = storage.monitor_sessions(500).unwrap_or_default();
    }
}

pub fn open_steam_game(s: &mut State, app_id: u32, name: String, refresh: bool) {
    s.steam_cache_fetched_at = None;
    s.steam_cache_stale = false;
    if !refresh {
        if let Some(storage) = &s.storage {
            match storage.cached_steam_game(app_id) {
                Ok(Some(cached)) => {
                    s.steam_cache_fetched_at = Some(cached.fetched_at);
                    s.steam_cache_stale = cached.is_stale;
                    s.steam.show(Vec::new(), Some(cached.game));
                    evaluate_steam(s);
                    return;
                }
                Ok(None) => {}
                Err(e) => {
                    s.notice = Some(Notice {
                        ok: false,
                        text: e.to_string(),
                        open: None,
                    })
                }
            }
        }
    } else if let Some(storage) = &s.storage
        && let Ok(Some(cached)) = storage.cached_steam_game(app_id)
    {
        s.steam_cache_fetched_at = Some(cached.fetched_at);
        s.steam_cache_stale = cached.is_stale;
    }
    let wake = s.waker.clone();
    s.steam.open(app_id, name, wake);
}

/// Rebuild everything derived from the scan (also after a language switch,
/// since findings and verdicts carry translated text).
pub fn recompute(s: &mut State) {
    let Some(sys) = &s.sys else { return };
    s.analysis = Some(analyze::analyze(sys));
    s.games.clear();
    s.unknown_installed.clear();
    let mut seen = std::collections::HashSet::new();
    for ig in &s.installed {
        match games::find(&s.db, ig.steam_appid, &ig.name) {
            Some(g) if seen.insert(g.name.clone()) => s.games.push(GameRow {
                eval: games::evaluate(g, sys),
                installed: Some(ig.clone()),
            }),
            Some(_) => {}
            None => s.unknown_installed.push(ig.clone()),
        }
    }
    for g in s.db.iter().filter(|g| !seen.contains(&g.name)) {
        s.games.push(GameRow {
            eval: games::evaluate(g, sys),
            installed: None,
        });
    }
    refresh_diagnoses(s);
    evaluate_steam(s);
}

/// (Re)evaluate the loaded Steam game against this system.
pub fn evaluate_steam(s: &mut State) {
    s.steam.eval = match (&s.sys, &s.steam.game) {
        (Some(sys), Some(g)) => Some(games::evaluate(&g.game, sys)),
        _ => None,
    };
}

pub fn refresh_diagnoses(s: &mut State) {
    let n = s.history.len();
    if n < 3 {
        s.diagnoses.clear();
        return;
    }
    let window: Vec<Sample> = s
        .history
        .iter()
        .skip(n.saturating_sub(DIAG_WINDOW))
        .cloned()
        .collect();
    s.diagnoses = monitor::summarize(&window).diagnoses;
}

fn set_english(s: &mut State, english: bool) {
    s.english = english;
    i18n::set_lang(if english { Lang::En } else { Lang::Fa });
    s.settings.english = english;
    persist(s);
    recompute(s);
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let p = pal(dark);
    let kit = Kit::neutral(dark);
    let mut layer: Vec<El> = Vec::new();
    let body = match (&s.sys, &s.analysis) {
        _ if s.tab == Tab::Software => pages::software::view(s, &p, &kit),
        (Some(sys), Some(a)) => match s.tab {
            Tab::System => pages::system::view(s, sys, a, &p),
            Tab::Monitor => pages::monitor::view(s, &p),
            Tab::Games => pages::games::view(s, sys, &p),
            Tab::Steam => pages::steam::view(s, &p, &kit),
            Tab::Settings => pages::settings::view(s, &p, &kit),
            Tab::Software => unreachable!(),
        },
        _ => col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(8.0)
            .child(
                text(t("در حال شناسایی سخت‌افزار…", "Detecting hardware…"))
                    .font(style::H2)
                    .color(p.text),
            )
            .child(
                text(t("چند لحظه صبر کنید", "One moment"))
                    .font(SMALL)
                    .color(p.muted),
            ),
    };

    let base = col()
        .key("root")
        .dir(if s.english {
            Direction::Ltr
        } else {
            Direction::Rtl
        })
        .w_full()
        .h_full()
        .fill(p.bg)
        .child(header(s, &p, &kit, &mut layer))
        .children(s.notice.as_ref().map(|n| notice(n, &p)))
        .children((!s.demo && s.settings.usage_ping.is_none()).then(|| usage_question(&p)))
        .child(body.shrink().min_h(0.0));
    update_ui::dialog(s, &p, &kit, &mut layer);
    rune_kit::root(base, layer)
}

/// Languages offered in the dropdown, each shown in its own script.
const LANGUAGES: [&str; 2] = ["فارسی", "English"];

fn header(s: &State, p: &style::Pal, kit: &Kit, layer: &mut Vec<El>) -> El {
    let tab = |key: &'static str, label: &str, which: Tab| {
        let on = s.tab == which;
        rune::el()
            .key(key)
            .role("tab")
            .label(label.to_string())
            .focusable(true)
            .px(14.0)
            .py(6.0)
            .radius(8.0)
            .fill(if on {
                p.accent_soft
            } else {
                rune::Color { a: 0.0, ..p.bg }
            })
            .hover_fill(p.accent_soft)
            .child(
                text(label)
                    .font(if on { SMALL_STRONG } else { style::SMALL })
                    .color(if on { p.accent } else { p.text }),
            )
            .on_press(move |s: &mut State| s.tab = which)
    };
    let lang = Select::new("lang", &LANGUAGES)
        .label(t("زبان", "Language"))
        .appearance(SelectAppearance::Field)
        .width(130.0)
        .current(Some(LANGUAGES[usize::from(s.english)]))
        .open(s.lang_open)
        .on_toggle(|s: &mut State| s.lang_open = !s.lang_open)
        .on_close(|s: &mut State| s.lang_open = false)
        .on_choose(|s: &mut State, v: &str, _tx: &mut Tx| {
            s.lang_open = false;
            set_english(s, v == "English");
        })
        .build(kit, layer);

    row()
        .key("header")
        .w_full()
        .px(20.0)
        .py(12.0)
        .gap(16.0)
        .center_y()
        .fill(p.card)
        .border(1.0, p.border)
        .child(
            row()
                .gap(10.0)
                .center_y()
                .children(s.logo.as_ref().map(|logo| {
                    el().key("logo")
                        .size(48.0, 48.0)
                        .pixels_fit(logo.pixels(), SurfaceFit::Fit)
                }))
                .child(
                    col()
                        .gap(0.0)
                        .child(text(t("گلوگاه", "Gologah")).font(H1).color(p.text))
                        .child(
                            text(t(
                                "شناسایی گلوگاه سیستم و محدودیت بازی‌ها",
                                "System bottlenecks & game limits",
                            ))
                            .font(SMALL)
                            .color(p.muted),
                        ),
                ),
        )
        .child(spacer())
        .child(
            row()
                .role("tablist")
                .gap(4.0)
                .child(tab("tab-system", t("سیستم", "System"), Tab::System))
                .child(tab(
                    "tab-monitor",
                    t("پایش زنده", "Live monitor"),
                    Tab::Monitor,
                ))
                .child(tab("tab-games", t("بازی‌ها", "Games"), Tab::Games))
                .child(tab(
                    "tab-steam",
                    t("جستجو در استیم", "Steam search"),
                    Tab::Steam,
                ))
                .child(tab("tab-settings", t("تنظیمات", "Settings"), Tab::Settings))
                .child({
                    let on = s.tab == Tab::Software;
                    rune::el()
                        .key("tab-software")
                        .role("tab")
                        .label(t("نرم‌افزار", "Software").to_string())
                        .focusable(true)
                        .px(14.0)
                        .py(6.0)
                        .radius(8.0)
                        .fill(if on {
                            p.accent_soft
                        } else {
                            rune::Color { a: 0.0, ..p.bg }
                        })
                        .hover_fill(p.accent_soft)
                        .child(
                            text(t("نرم‌افزار", "Software"))
                                .font(if on { SMALL_STRONG } else { style::SMALL })
                                .color(if on { p.accent } else { p.text }),
                        )
                        .on_press(|s: &mut State| {
                            s.tab = Tab::Software;
                            if s.installed_apps.is_empty() && !s.apps_loading {
                                start_apps_scan(s);
                            }
                        })
                }),
        )
        .child(lang)
}

fn notice(n: &Notice, p: &style::Pal) -> El {
    let open = n.open.clone();
    row()
        .key("notice")
        .w_full()
        .px(20.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .fill(if n.ok {
            rune::Color { a: 0.12, ..p.ok }
        } else {
            rune::Color { a: 0.12, ..p.crit }
        })
        .child(
            text(&n.text)
                .font(SMALL)
                .color(p.text)
                .dir(Direction::Auto)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        )
        .children(open.map(|path| {
            style::button(p, "notice-open", t("باز کردن", "Open"), true).on_press(
                move |s: &mut State| {
                    if let Err(e) = settings::open_path(&path) {
                        s.notice = Some(Notice {
                            ok: false,
                            text: tf!(
                                "باز کردن فایل ممکن نشد: {}",
                                "Couldn't open the file: {}",
                                e
                            ),
                            open: None,
                        });
                    }
                },
            )
        }))
        .child(
            style::button(p, "notice-close", t("بستن", "Dismiss"), false)
                .on_press(|s: &mut State| s.notice = None),
        )
}

// One-time question under the header: may Gologah send the anonymous daily
// ping? Nothing is sent until the user answers "Allow".
fn usage_question(p: &style::Pal) -> El {
    row()
        .key("usage-question")
        .w_full()
        .px(20.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .flex_wrap()
        .fill(rune::Color { a: 0.12, ..p.accent })
        .child(
            text(t(
                "برای شمردن نصب‌های فعال، گلوگاه می‌تواند روزی یک‌بار یک پیام ناشناس بفرستد (فقط شناسه‌ی تصادفی، نسخه و سیستم‌عامل). اجازه می‌دهید؟ بعداً هم از تنظیمات قابل تغییر است.",
                "To count active installs, Gologah can send one anonymous message a day (only a random id, the version and the OS). Allow it? You can change this later in Settings.",
            ))
            .font(SMALL)
            .color(p.text)
            .dir(Direction::Auto)
            .wrap()
            .grow(1.0)
            .min_w(0.0),
        )
        .child(
            style::button(p, "usage-allow", t("اجازه می‌دهم", "Allow"), true)
                .on_press(|s: &mut State| set_usage_ping(s, true)),
        )
        .child(
            style::button(p, "usage-deny", t("نه، ممنون", "No thanks"), false)
                .on_press(|s: &mut State| set_usage_ping(s, false)),
        )
}

/// Text shown when there is nothing to list.
pub fn empty_note(p: &style::Pal, msg: &str) -> El {
    style::card(p)
        .w_full()
        .child(text(msg).font(BODY).color(p.muted).wrap())
}

fn main() {
    let _ = rune::set_app_icon(include_bytes!("../../logo/logo.png").to_vec());
    rune::run(AppSpec::<State> {
        min_size: Some((820.0, 560.0)),
        scenes: demo::SCENES,
        fonts: FONTS,
        families: ("Vazirmatn", "ui-monospace"),
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new("گلوگاه — Gologah", (1120.0, 760.0), init, view)
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn report_from_demo_state() {
        let mut s = super::init();
        let (_, fill) = super::demo::SCENES
            .iter()
            .find(|(n, _)| *n == "monitor")
            .unwrap();
        fill(&mut s);
        let path = std::env::temp_dir().join("gologah-report-test.html");
        super::save_report(&s, &path).unwrap();
        let html = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(html.contains("Cyberpunk 2077") && html.contains("@font-face"));
    }
}
