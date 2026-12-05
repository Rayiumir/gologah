// "Games" page: installed (and database) games against this system.

use super::{page, scroller};
use crate::style::{BODY, BODY_STRONG, H2, Pal, SMALL, SMALL_STRONG, button, card, pill};
use crate::{GameFilter, GameRow, State, empty_note};
use gologah_core::analyze::Component;
use gologah_core::benchmark::FpsQuery;
use gologah_core::games::installed::InstalledGame;
use gologah_core::games::{Evaluation, Status};
use gologah_core::hw::SystemInfo;
use gologah_core::hw::gib;
use gologah_core::i18n::t;
use gologah_core::tf;
use rune::{Direction, El, col, el, row, text};

pub fn view(s: &State, sys: &SystemInfo, p: &Pal) -> El {
    let installed_count = s.games.iter().filter(|g| g.installed.is_some()).count();
    let rows: Vec<&GameRow> = s
        .games
        .iter()
        .filter(|g| s.filter == GameFilter::All || g.installed.is_some())
        .collect();

    let chip = |key: &'static str, label: String, which: GameFilter| {
        let on = s.filter == which;
        el().key(key)
            .role("tab")
            .label(label.clone())
            .focusable(true)
            .px(12.0)
            .py(5.0)
            .radius(14.0)
            .fill(if on { p.accent_soft } else { p.card })
            .border(1.0, if on { p.accent } else { p.border })
            .child(
                text(label)
                    .font(SMALL_STRONG)
                    .color(if on { p.accent } else { p.text }),
            )
            .on_press(move |s: &mut State| s.filter = which)
    };

    let count = |st: &[Status]| rows.iter().filter(|r| st.contains(&r.eval.verdict)).count();
    let summary = row()
        .gap(8.0)
        .center_y()
        .child(pill(
            &tf!(
                "{} اجرا می‌شود",
                "{} run well",
                count(&[Status::Recommended, Status::Exceeds])
            ),
            p.ok,
        ))
        .child(pill(
            &tf!(
                "{} با تنظیمات پایین",
                "{} on low settings",
                count(&[Status::Minimum])
            ),
            p.warn,
        ))
        .child(pill(
            &tf!(
                "{} زیر حداقل",
                "{} below minimum",
                count(&[Status::BelowMinimum])
            ),
            p.crit,
        ));

    let toolbar = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(chip(
            "filter-installed",
            tf!("نصب‌شده ({})", "Installed ({})", installed_count),
            GameFilter::Installed,
        ))
        .child(chip(
            "filter-all",
            tf!("همه ({})", "All ({})", s.games.len()),
            GameFilter::All,
        ))
        .child(rune::spacer())
        .child(summary);

    let gpu = if sys.gpus.is_empty() {
        t("GPU شناسایی نشد", "No GPU detected").to_string()
    } else {
        sys.gpus
            .iter()
            .map(|gpu| gpu.name.as_str())
            .collect::<Vec<_>>()
            .join(" + ")
    };
    let sys_line = text(format!(
        "{} · {} · {:.0} GB RAM",
        sys.cpu.brand,
        gpu,
        sys.ram_gb()
    ))
    .font(SMALL)
    .color(p.muted)
    .dir(Direction::Ltr);

    let list: El = if rows.is_empty() {
        empty_note(
            p,
            t(
                "هیچ بازی نصب‌شده‌ای از پایگاه‌داده در Steam یا Epic پیدا نشد. «همه» را بزنید تا وضعیت سیستم برای همه‌ی بازی‌ها را ببینید.",
                "No installed Steam/Epic games from the database were found. Choose “All” to see every game.",
            ),
        )
    } else {
        col()
            .w_full()
            .gap(10.0)
            .children(rows.iter().map(|r| game_card(s, r, sys, p)))
    };

    let mut content = page("games-page")
        .child(toolbar)
        .child(sys_line)
        .child(list);
    if !s.unknown_installed.is_empty() {
        content = content
            .child(
                text(t(
                    "بازی‌های نصب‌شده بدون اطلاعات سیستم مورد نیاز",
                    "Installed games without requirement data",
                ))
                .font(H2)
                .color(p.text),
            )
            .child(
                card(p)
                    .w_full()
                    .children(s.unknown_installed.iter().map(|g| {
                        row()
                            .gap(8.0)
                            .child(text(&g.name).font(BODY).color(p.text).dir(Direction::Auto))
                            .child(text(g.source).font(SMALL).color(p.muted))
                    })),
            );
    }
    scroller("games-scroll", content)
}

fn game_card(s: &State, r: &GameRow, sys: &SystemInfo, p: &Pal) -> El {
    let open = s.expanded.as_deref() == Some(r.eval.game.as_str());
    let name = r.eval.game.clone();
    let mut body = evaluation_card(&r.eval, r.installed.as_ref(), open, p);
    if open {
        body = body.child(fps_panel(s, sys, &r.eval.game, p));
    }
    body.key(format!("game-{name}"))
        .role("button")
        .label(name.clone())
        .focusable(true)
        .hover_fill(p.accent_soft)
        .on_press(move |s: &mut State| {
            s.expanded = if s.expanded.as_deref() == Some(name.as_str()) {
                None
            } else {
                Some(name.clone())
            };
        })
}

fn fps_panel(s: &State, sys: &SystemInfo, game: &str, p: &Pal) -> El {
    let profile = &s.settings;
    let selected_identity = s
        .storage
        .as_ref()
        .and_then(|storage| storage.game_gpu_identity(game).ok().flatten());
    let selected_gpu = match selected_identity.as_deref() {
        Some(identity) => sys.gpus.iter().find(|gpu| gpu.identity == identity),
        None => sys.primary_gpu(),
    };
    let gpu = selected_gpu.map(|gpu| gpu.name.as_str()).unwrap_or("");
    let query = FpsQuery {
        game_id: game,
        cpu_model: &sys.cpu.brand,
        gpu_model: gpu,
        resolution_width: profile.resolution_width,
        resolution_height: profile.resolution_height,
        preset: &profile.quality_preset,
        upscaler: &profile.upscaler,
        upscaler_mode: &profile.upscaler_mode,
    };
    let result = s
        .storage
        .as_ref()
        .and_then(|storage| storage.estimate_fps(&query).ok().flatten());
    let profile_label = tf!(
        "{}×{} · {} · {} {}",
        "{}×{} · {} · {} {}",
        profile.resolution_width,
        profile.resolution_height,
        profile.quality_preset,
        profile.upscaler,
        profile.upscaler_mode
    );
    let mut card = card(p)
        .w_full()
        .child(
            text(t(
                "برآورد FPS از بنچمارک‌های ثبت‌شده",
                "FPS estimate from recorded benchmarks",
            ))
            .font(H2)
            .color(p.text),
        )
        .child(gpu_profile_picker(
            sys,
            game,
            selected_identity.as_deref(),
            p,
        ))
        .child(
            text(profile_label)
                .font(SMALL)
                .color(p.muted)
                .dir(Direction::Ltr),
        );
    if selected_identity.is_some() && selected_gpu.is_none() {
        card = card.child(
            text(t(
                "GPU انتخاب‌شده دیگر متصل نیست؛ برای این پروفایل تخمین نمایش داده نمی‌شود.",
                "The selected GPU is no longer detected, so this profile has no estimate.",
            ))
            .font(SMALL)
            .color(p.warn)
            .wrap(),
        );
    }
    if let Some(result) = result {
        card = card
            .child(
                text(tf!(
                    "{}–{} FPS · معمولاً {} FPS",
                    "{}–{} FPS · typical {} FPS",
                    result.low.round(),
                    result.high.round(),
                    result.typical.round()
                ))
                .font(BODY_STRONG)
                .color(p.accent)
                .dir(Direction::Ltr),
            )
            .child(
                text(tf!(
                    "اطمینان {}٪ · {} نمونه · منبع {} · تاریخ {} تا {}",
                    "Confidence {}% · {} observations · source {} · {} to {}",
                    result.confidence,
                    result.sample_count,
                    result.sources.join(", "),
                    result.captured_from,
                    result.captured_to
                ))
                .font(SMALL)
                .color(p.muted)
                .wrap()
                .dir(Direction::Ltr),
            )
            .children(
                result
                    .confidence_reasons
                    .iter()
                    .map(|reason| text(reason).font(SMALL).color(p.muted).wrap()),
            );
    } else {
        card = card.child(text(t(
            "برای این بازی، سخت‌افزار و تنظیمات، داده‌ی FPS منطبق پیدا نشد. بنچمارک‌هایی با همین ترکیب وارد کنید تا تخمین نمایش داده شود.",
            "No matching FPS observations for this game, hardware, and profile. Import matching benchmarks to see an estimate.",
        )).font(SMALL).color(p.muted).wrap());
    }
    card
}

fn gpu_profile_picker(sys: &SystemInfo, game: &str, selected: Option<&str>, p: &Pal) -> El {
    let game_id = game.to_string();
    let game_name = game.to_string();
    let mut controls = row().w_full().gap(8.0).flex_wrap().child(
        button(p, "game-gpu-auto", t("خودکار", "Auto"), selected.is_none()).on_press(
            move |s: &mut State| crate::set_game_gpu(s, game_id.clone(), game_name.clone(), None),
        ),
    );
    for gpu in &sys.gpus {
        let identity = gpu.identity.clone();
        let game_id = game.to_string();
        let game_name = game.to_string();
        let label = format!("{} · {}", gpu.vendor, gpu.name);
        let active = selected == Some(identity.as_str());
        controls = controls.child(
            rune::el()
                .key(format!("game-gpu-{game}-{identity}"))
                .role("button")
                .label(label.clone())
                .focusable(true)
                .px(16.0)
                .py(7.0)
                .radius(8.0)
                .fill(if active { p.accent } else { p.card })
                .border(1.0, if active { p.accent } else { p.border })
                .hover_fill(if active { p.accent } else { p.accent_soft })
                .child(
                    text(label)
                        .font(SMALL_STRONG)
                        .color(if active { p.bg } else { p.text })
                        .dir(Direction::Ltr),
                )
                .on_press(move |s: &mut State| {
                    crate::set_game_gpu(
                        s,
                        game_id.clone(),
                        game_name.clone(),
                        Some(identity.clone()),
                    )
                }),
        );
    }
    col().w_full().gap(4.0)
        .child(text(t("GPU این پروفایل", "GPU for this profile")).font(SMALL_STRONG).color(p.muted))
        .child(text(t(
            "فقط برای تطبیق تخمین‌هاست؛ جابه‌جایی واقعی GPU را از تنظیمات درایور سیستم انجام دهید.",
            "This only selects benchmark matching. Change the actual game GPU in your system or driver settings.",
        )).font(SMALL).color(p.muted).wrap())
        .child(controls)
}

// One game's verdict, per-part status chips and, when `open`, the
// requirement table and notes.
pub fn evaluation_card(
    e: &Evaluation,
    installed: Option<&InstalledGame>,
    open: bool,
    p: &Pal,
) -> El {
    let mut title = row().w_full().gap(10.0).center_y().child(
        text(&e.game)
            .font(BODY_STRONG)
            .color(p.text)
            .dir(Direction::Auto),
    );
    if let Some(i) = installed {
        title = title.child(
            text(format!("✓ {} · {:.0} GB", i.source, gib(i.size_bytes)))
                .font(SMALL)
                .color(p.muted)
                .dir(Direction::Ltr),
        );
    }
    title = title
        .child(rune::spacer())
        .child(pill(e.verdict.label(), p.status(e.verdict)));

    let meta = row()
        .w_full()
        .gap(16.0)
        .child(kv(p, t("کیفیت قابل انتظار:", "Expected:"), &e.preset))
        .child(kv(
            p,
            t("محدودکننده:", "Limited by:"),
            e.limiting.map(Component::label).unwrap_or("—"),
        ));

    let chips = row()
        .gap(6.0)
        .flex_wrap()
        .children(e.checks.iter().map(|c| {
            let col_ = p.status(c.status);
            el().px(8.0)
                .py(2.0)
                .radius(6.0)
                .fill(rune::Color { a: 0.12, ..col_ })
                .child(
                    text(format!("{} · {}", c.component.label(), c.status.label()))
                        .font(SMALL)
                        .color(col_),
                )
        }));

    let mut body = card(p).w_full().child(title).child(meta).child(chips);
    if open {
        let header = detail_row(
            p,
            t("بخش", "Part"),
            t("سیستم شما", "Yours"),
            t("حداقل", "Minimum"),
            t("پیشنهادی", "Recommended"),
            true,
        );
        body = body
            .child(el().h(1.0).w_full().fill(p.border))
            .child(header)
            .children(e.checks.iter().map(|c| {
                detail_row(
                    p,
                    c.component.label(),
                    &c.have,
                    &c.need_min,
                    &c.need_rec,
                    false,
                )
            }));
        for n in &e.notes {
            body = body.child(text(format!("• {n}")).font(SMALL).color(p.muted).wrap());
        }
    }
    body
}

fn kv(p: &Pal, k: &str, v: &str) -> El {
    row()
        .gap(6.0)
        .child(text(k).font(SMALL).color(p.muted))
        .child(text(v).font(SMALL_STRONG).color(p.text))
}

fn detail_row(p: &Pal, a: &str, b: &str, c: &str, d: &str, head: bool) -> El {
    let font = if head { SMALL_STRONG } else { SMALL };
    let color = if head { p.muted } else { p.text };
    let cell = |s: &str, w: f32| text(s).font(font).color(color).w_frac(w).wrap();
    // Values like "16 GB" start with a digit, which takes the paragraph's RTL
    // direction and renders as "GB 16"; isolate them as left-to-right runs.
    let value = |s: &str, w: f32| {
        if head {
            cell(s, w)
        } else {
            cell(&gologah_core::i18n::ltr(s), w)
        }
    };
    row()
        .w_full()
        .gap(8.0)
        .child(cell(a, 0.16))
        .child(value(b, 0.24))
        .child(value(c, 0.28))
        .child(value(d, 0.28))
}
