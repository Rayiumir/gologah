// Update pop-up. At start-up a background thread asks GitHub for the latest
// release; if it's newer the dialog offers three choices:
//
// - Update now:      download, close the app, install, start it again
// - Remind me later: stay quiet for a day
// - Don't show again: stay quiet until a newer version than this one appears
//
// "Check for updates" on the Settings page always shows the dialog, even for a
// version that was skipped or snoozed. The work itself lives in `gologah_core::update`.

use crate::State;
use crate::style::{BODY, Pal, SMALL, SMALL_STRONG, button, meter};
use gologah_core::i18n::{ltr, t};
use gologah_core::tf;
use gologah_core::update::{self, Release};
use rune::{Direction, El, Tx, col, row, text};
use rune_kit::{Dialog, Kit};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const REMIND_AFTER_SECS: u64 = 24 * 60 * 60;

pub enum Stage {
    Idle,
    // The dialog offers `UpdateUi::release`.
    Available,
    Downloading { done: u64, total: u64 },
    // The helper is waiting for this process to exit.
    Installing,
    Failed(String),
}

// Outcome of the last check, for the line on the Settings page.
pub enum Check {
    Idle,
    Running,
    UpToDate,
    Error(String),
}

enum Msg {
    Checked {
        manual: bool,
        result: Result<Option<Release>, String>,
    },
    Progress(u64, u64),
    Downloaded(Result<Option<PathBuf>, String>),
}

pub struct UpdateUi {
    pub stage: Stage,
    pub check: Check,
    pub release: Option<Release>,
    cancel: Arc<AtomicBool>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl Default for UpdateUi {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            stage: Stage::Idle,
            check: Check::Idle,
            release: None,
            cancel: Arc::default(),
            tx,
            rx,
        }
    }
}

impl UpdateUi {
    // For snapshot scenes: show the dialog without any network.
    pub fn show_demo(&mut self, release: Release, stage: Stage) {
        self.release = Some(release);
        self.stage = stage;
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// Ask GitHub in the background. A start-up check is silent unless there's
// something new; a manual one also reports "up to date" and errors.
pub fn start_check(s: &mut State, manual: bool) {
    let Some(wake) = s.waker.clone() else { return };
    if matches!(s.update.check, Check::Running) {
        return;
    }
    s.update.check = Check::Running;
    let tx = s.update.tx.clone();
    std::thread::spawn(move || {
        let result = update::check(env!("CARGO_PKG_VERSION")).map_err(|e| format!("{e:#}"));
        if tx.send(Msg::Checked { manual, result }).is_ok() {
            wake();
        }
    });
}

// Handle answers from the background threads. Returns true if anything changed.
pub fn drain(s: &mut State, tx: &mut Tx) -> bool {
    let msgs: Vec<Msg> = s.update.rx.try_iter().collect();
    let changed = !msgs.is_empty();
    for msg in msgs {
        match msg {
            Msg::Checked { manual, result } => {
                s.update.check = Check::Idle;
                match result {
                    Ok(Some(release)) => {
                        let skipped = s.settings.update_skipped_version.as_deref()
                            == Some(release.version.as_str());
                        let snoozed = s.settings.update_remind_after > now();
                        if manual || !(skipped || snoozed) {
                            s.update.release = Some(release);
                            s.update.stage = Stage::Available;
                        }
                    }
                    Ok(None) if manual => s.update.check = Check::UpToDate,
                    Err(e) if manual => s.update.check = Check::Error(e),
                    _ => {}
                }
            }
            Msg::Progress(done, total) => {
                if let Stage::Downloading { done: d, total: t } = &mut s.update.stage {
                    (*d, *t) = (done, total);
                }
            }
            Msg::Downloaded(result) => {
                if !matches!(s.update.stage, Stage::Downloading { .. }) {
                    continue; // cancelled meanwhile
                }
                match result {
                    Ok(Some(path)) => install(s, &path),
                    Ok(None) => s.update.stage = Stage::Idle,
                    Err(e) => s.update.stage = Stage::Failed(e),
                }
            }
        }
    }
    if changed {
        tx.instant();
    }
    changed
}

pub fn update_now(s: &mut State) {
    let Some(wake) = s.waker.clone() else { return };
    let Some(asset) = s.update.release.as_ref().and_then(|r| r.asset.clone()) else {
        return;
    };
    s.update.cancel = Arc::new(AtomicBool::new(false)); // a fresh flag, so an old thread can't see it reset
    let cancel = s.update.cancel.clone();
    s.update.stage = Stage::Downloading {
        done: 0,
        total: asset.size,
    };
    let tx = s.update.tx.clone();
    std::thread::spawn(move || {
        let (progress_tx, progress_wake) = (tx.clone(), wake.clone());
        let result = update::download(&asset, &update::scratch_dir(), &cancel, |done, total| {
            if progress_tx.send(Msg::Progress(done, total)).is_ok() {
                progress_wake();
            }
        })
        .map_err(|e| format!("{e:#}"));
        if tx.send(Msg::Downloaded(result)).is_ok() {
            wake();
        }
    });
}

// Hand over to the helper, then close. The short delay lets the window show
// the "installing" message before it disappears.
fn install(s: &mut State, installer: &std::path::Path) {
    let plan = update::current_exe().and_then(|exe| update::plan_for(installer, &exe));
    let plan = match plan {
        Ok(p) => p,
        Err(e) => return s.update.stage = Stage::Failed(format!("{e:#}")),
    };
    if let Err(e) = update::spawn_helper(&plan, std::process::id()) {
        return s.update.stage = Stage::Failed(e.to_string());
    }
    crate::stop_monitor_recording(s); // close the open session cleanly
    s.update.stage = Stage::Installing;
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(1500));
        std::process::exit(0);
    });
}

pub fn cancel_download(s: &mut State) {
    s.update.cancel.store(true, Ordering::Relaxed);
    s.update.stage = Stage::Idle;
}

pub fn remind_later(s: &mut State) {
    s.settings.update_remind_after = now() + REMIND_AFTER_SECS;
    crate::persist(s);
    s.update.stage = Stage::Idle;
}

pub fn skip_version(s: &mut State) {
    s.settings.update_skipped_version = s.update.release.as_ref().map(|r| r.version.clone());
    crate::persist(s);
    s.update.stage = Stage::Idle;
}

fn close(s: &mut State) {
    s.update.stage = Stage::Idle;
}

fn open_release_page(s: &mut State) {
    let url = s
        .update
        .release
        .as_ref()
        .map_or(update::RELEASES_URL, |r| r.page_url.as_str());
    if let Err(e) = crate::settings::open_path(std::path::Path::new(url)) {
        s.update.stage = Stage::Failed(e.to_string());
    }
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

pub fn dialog(s: &State, p: &Pal, kit: &Kit, layer: &mut Vec<El>) {
    let u = &s.update;
    if matches!(u.stage, Stage::Idle) {
        return;
    }
    let version = u
        .release
        .as_ref()
        .map(|r| r.version.as_str())
        .unwrap_or_default();
    let versions = tf!(
        "نسخه‌ی {} منتشر شده است (نسخه‌ی شما {})",
        "Version {} is out (you have {})",
        ltr(version),
        ltr(env!("CARGO_PKG_VERSION"))
    );
    let body = col().w_full().padding(16.0).gap(12.0).dir(if s.english {
        Direction::Ltr
    } else {
        Direction::Rtl
    });
    let buttons = || row().w_full().gap(8.0).flex_wrap();
    let note = |msg: &str, color| {
        text(msg)
            .font(SMALL)
            .color(color)
            .wrap()
            .w_full()
            .dir(Direction::Auto)
    };

    let (title, description, body, closable): (&str, String, El, bool) = match &u.stage {
        Stage::Available => {
            let release = u.release.as_ref();
            let mut body = body;
            if let Some(r) = release.filter(|r| !r.notes.is_empty()) {
                body = body.child(
                    col()
                        .w_full()
                        .gap(6.0)
                        .padding(12.0)
                        .radius(8.0)
                        .fill(p.bg)
                        .border(1.0, p.border)
                        .child(
                            text(t("تغییرات این نسخه", "What's new"))
                                .font(SMALL_STRONG)
                                .color(p.muted),
                        )
                        .child(
                            text(&r.notes)
                                .font(SMALL)
                                .color(p.text)
                                .wrap()
                                .w_full()
                                .dir(Direction::Auto),
                        ),
                );
            }
            let asset = release.and_then(|r| r.asset.as_ref());
            let actions = match asset {
                Some(a) => {
                    body = body.child(note(
                        &tf!("حجم دانلود: {}", "Download size: {}", ltr(&mb(a.size))),
                        p.muted,
                    ));
                    buttons().child(
                        button(p, "update-now", t("به‌روزرسانی و نصب", "Update now"), true)
                            .on_press(update_now),
                    )
                }
                None => {
                    body = body.child(note(
                        t(
                            "برای این سیستم فایل نصب خودکاری در این انتشار نیست. صفحه‌ی انتشار را باز کنید و دستی نصب کنید.",
                            "This release has no installer this app can run on your system. Open the release page to install it by hand.",
                        ),
                        p.warn,
                    ));
                    buttons().child(
                        button(
                            p,
                            "update-page",
                            t("باز کردن صفحه‌ی انتشار", "Open release page"),
                            true,
                        )
                        .on_press(open_release_page),
                    )
                }
            };
            let actions = actions
                .child(
                    button(
                        p,
                        "update-later",
                        t("بعداً یادآوری کن", "Remind me later"),
                        false,
                    )
                    .on_press(remind_later),
                )
                .child(
                    button(
                        p,
                        "update-skip",
                        t("دیگر نشان نده", "Don't show again"),
                        false,
                    )
                    .on_press(skip_version),
                );
            (
                t(
                    "نسخه‌ی جدید گلوگاه آماده است",
                    "A new version of Gologah is ready",
                ),
                versions,
                body.child(actions),
                true,
            )
        }
        Stage::Downloading { done, total } => {
            let pct = if *total > 0 {
                (*done as f32 / *total as f32 * 100.0).min(100.0)
            } else {
                0.0
            };
            let size = if *total > 0 {
                format!("{} / {}  ·  {:.0}%", mb(*done), mb(*total), pct)
            } else {
                mb(*done)
            };
            let body = body
                .child(meter(p, pct, p.accent))
                .child(text(size).font(SMALL_STRONG).color(p.text).dir(Direction::Ltr))
                .child(note(
                    t(
                        "پس از دانلود، برنامه بسته می‌شود، نسخه‌ی جدید نصب می‌شود و برنامه دوباره باز می‌شود.",
                        "When the download finishes, Gologah closes, installs the new version and opens again.",
                    ),
                    p.muted,
                ))
                .child(buttons().child(button(p, "update-cancel", t("لغو", "Cancel"), false).on_press(cancel_download)));
            (
                t("در حال دانلود به‌روزرسانی…", "Downloading the update…"),
                versions,
                body,
                false,
            )
        }
        Stage::Installing => {
            let body = body.child(meter(p, 100.0, p.accent)).child(note(
                t(
                    "گلوگاه همین حالا بسته می‌شود و پس از نصب خودکار دوباره باز می‌شود. اگر درخواست تأیید یا رمز مدیر سیستم نمایش داده شد، آن را تأیید کنید.",
                    "Gologah is closing now and will open again once the install is done. If you're asked to confirm or enter an administrator password, do so.",
                ),
                p.muted,
            ));
            (t("در حال نصب…", "Installing…"), versions, body, false)
        }
        Stage::Failed(error) => {
            let mut actions = buttons();
            if u.release.as_ref().is_some_and(|r| r.asset.is_some()) {
                actions = actions.child(
                    button(p, "update-retry", t("تلاش دوباره", "Try again"), true)
                        .on_press(update_now),
                );
            }
            let actions = actions
                .child(
                    button(
                        p,
                        "update-page",
                        t("باز کردن صفحه‌ی انتشار", "Open release page"),
                        false,
                    )
                    .on_press(open_release_page),
                )
                .child(button(p, "update-close", t("بستن", "Close"), false).on_press(close));
            (
                t("به‌روزرسانی انجام نشد", "The update didn't finish"),
                versions,
                body.child(note(error, p.crit)).child(actions),
                true,
            )
        }
        Stage::Idle => return,
    };

    let mut d = Dialog::new("update", title)
        .open(true)
        .description(description)
        .width(480.0)
        .fit()
        .close_label(t("بستن", "Close"))
        .child(body);
    if closable {
        // Closing with Esc or the cross counts as "remind me later" for a new
        // version, and just closes an error.
        d = if matches!(u.stage, Stage::Available) {
            d.on_close(remind_later)
        } else {
            d.on_close(close)
        };
    }
    d.build(kit, layer);
}

// The "Updates" card on the Settings page.
pub fn status_line(s: &State, p: &Pal) -> El {
    let (msg, color) = match &s.update.check {
        Check::Idle => (String::new(), p.muted),
        Check::Running => (t("در حال بررسی…", "Checking…").to_string(), p.muted),
        Check::UpToDate => (
            tf!(
                "نسخه‌ی شما ({}) به‌روز است.",
                "You're up to date ({}).",
                ltr(env!("CARGO_PKG_VERSION"))
            ),
            p.ok,
        ),
        Check::Error(e) => (e.clone(), p.crit),
    };
    text(msg)
        .font(BODY)
        .color(color)
        .wrap()
        .dir(Direction::Auto)
}
