// "Settings" page: hardware overrides, an extra games file and app info.
// Everything here is saved between runs (see `settings.rs`).

use super::{page, scroller};
use crate::style::{BODY, H2, Pal, SMALL, SMALL_STRONG, banner, button, card};
use crate::{State, apply_settings, settings, start_scan, update_ui};
use gologah::i18n::{ltr, t};
use gologah::tf;
use rune::{Direction, El, FileDialogOptions, Tx, col, row, text};
use rune_kit::{Kit, TextField};

pub fn view(s: &State, p: &Pal, kit: &Kit) -> El {
    scroller(
        "settings-scroll",
        page("settings-page")
            .child(hardware(s, p, kit))
            .child(games_file(s, p))
            .child(fps_profile(s, p))
            .child(benchmark_data(s, p))
            .child(monitor_retention(s, p))
            .child(updates(s, p))
            .child(usage_ping(s, p))
            .child(about(p)),
    )
}

fn fps_profile(s: &State, p: &Pal) -> El {
    let resolutions = [
        (1920, 1080, "1080p"),
        (2560, 1440, "1440p"),
        (3840, 2160, "4K"),
    ];
    let resolution_controls =
        row()
            .w_full()
            .gap(8.0)
            .flex_wrap()
            .children(resolutions.into_iter().map(|(width, height, label)| {
                button(
                    p,
                    match width {
                        1920 => "fps-1080p",
                        2560 => "fps-1440p",
                        _ => "fps-4k",
                    },
                    label,
                    s.settings.resolution_width == width && s.settings.resolution_height == height,
                )
                .on_press(move |s: &mut State| crate::set_fps_resolution(s, width, height))
            }));
    let presets = ["Low", "Medium", "High", "Ultra"];
    let preset_controls = row()
        .w_full()
        .gap(8.0)
        .flex_wrap()
        .children(presets.into_iter().map(|preset| {
            button(
                p,
                match preset {
                    "Low" => "fps-low",
                    "Medium" => "fps-medium",
                    "High" => "fps-high",
                    _ => "fps-ultra",
                },
                preset,
                s.settings.quality_preset == preset,
            )
            .on_press(move |s: &mut State| crate::set_fps_quality(s, preset))
        }));
    let upscalers = [
        ("Off", "Native"),
        ("DLSS", "Quality"),
        ("FSR", "Quality"),
        ("XeSS", "Quality"),
    ];
    let upscaler_controls =
        row()
            .w_full()
            .gap(8.0)
            .flex_wrap()
            .children(upscalers.into_iter().map(|(upscaler, mode)| {
                button(
                    p,
                    match upscaler {
                        "Off" => "upscaler-off",
                        "DLSS" => "upscaler-dlss",
                        "FSR" => "upscaler-fsr",
                        _ => "upscaler-xess",
                    },
                    upscaler,
                    s.settings.upscaler == upscaler,
                )
                .on_press(move |s: &mut State| crate::set_fps_upscaler(s, upscaler, mode))
            }));
    let modes = ["Quality", "Balanced", "Performance"];
    let active_upscaler = match s.settings.upscaler.as_str() {
        "FSR" => "FSR",
        "XeSS" => "XeSS",
        "Off" => "DLSS",
        _ => "DLSS",
    };
    let mode_controls = row()
        .w_full()
        .gap(8.0)
        .flex_wrap()
        .children(modes.into_iter().map(|mode| {
            button(
                p,
                match mode {
                    "Quality" => "upscale-quality",
                    "Balanced" => "upscale-balanced",
                    _ => "upscale-performance",
                },
                mode,
                s.settings.upscaler_mode == mode,
            )
            .on_press(move |s: &mut State| crate::set_fps_upscaler(s, active_upscaler, mode))
        }));
    card(p)
        .w_full()
        .child(title(
            p,
            t("پروفایل برآورد FPS", "FPS estimate profile"),
            t(
                "تنظیمات اینجا برای تطبیق دقیق با بنچمارک‌ها استفاده می‌شود.",
                "These settings must match imported benchmark observations exactly.",
            ),
        ))
        .child(
            text(t("رزولوشن", "Resolution"))
                .font(SMALL_STRONG)
                .color(p.muted),
        )
        .child(resolution_controls)
        .child(
            text(t("کیفیت", "Quality preset"))
                .font(SMALL_STRONG)
                .color(p.muted),
        )
        .child(preset_controls)
        .child(
            text(t("فناوری افزایش وضوح", "Upscaler"))
                .font(SMALL_STRONG)
                .color(p.muted),
        )
        .child(upscaler_controls)
        .child(
            text(t("حالت ارتقای وضوح", "Upscaler mode"))
                .font(SMALL_STRONG)
                .color(p.muted),
        )
        .child(mode_controls)
}

fn benchmark_data(s: &State, p: &Pal) -> El {
    let scores = s
        .storage
        .as_ref()
        .and_then(|storage| storage.component_benchmark_scores().ok())
        .unwrap_or_default();
    let controls = row()
        .w_full()
        .gap(8.0)
        .child(
            button(
                p,
                "benchmark-import",
                t("واردکردن بنچمارک JSON…", "Import benchmark JSON…"),
                true,
            )
            .on_press_tx(|_: &mut State, tx: &mut Tx| {
                let options = FileDialogOptions {
                    title: t("بسته‌ی بنچمارک", "Benchmark bundle").into(),
                    ..Default::default()
                }
                .filter("JSON", &["json"]);
                tx.open_file(options, |s: &mut State, result, _| match result {
                    Ok(Some(path)) => crate::import_benchmarks_file(s, &path),
                    Ok(None) => {}
                    Err(e) => {
                        s.notice = Some(crate::Notice {
                            ok: false,
                            text: e.to_string(),
                            open: None,
                        })
                    }
                });
            }),
        )
        .child(
            button(p, "benchmark-export", t("خروجی‌گرفتن…", "Export…"), false).on_press_tx(
                |_: &mut State, tx: &mut Tx| {
                    let options = FileDialogOptions {
                        title: t("خروجی بنچمارک", "Export benchmarks").into(),
                        file_name: Some("gologah-benchmarks.json".into()),
                        ..Default::default()
                    }
                    .filter("JSON", &["json"]);
                    tx.save_file(options, |s: &mut State, result, _| match result {
                        Ok(Some(path)) => crate::export_benchmarks_file(s, &path),
                        Ok(None) => {}
                        Err(e) => {
                            s.notice = Some(crate::Notice {
                                ok: false,
                                text: e.to_string(),
                                open: None,
                            })
                        }
                    });
                },
            ),
        );
    let score_list = col()
        .w_full()
        .gap(4.0)
        .child(
            text(tf!(
                "{} امتیاز CPU/GPU ذخیره شده",
                "{} CPU/GPU score records",
                scores.len()
            ))
            .font(SMALL_STRONG)
            .color(p.text),
        )
        .children(scores.iter().take(10).map(|score| {
            row()
                .w_full()
                .gap(8.0)
                .child(
                    text(format!(
                        "{} · {} · {}",
                        score.component.to_uppercase(),
                        score.model,
                        score.benchmark_name
                    ))
                    .font(SMALL)
                    .color(p.text)
                    .grow(1.0)
                    .min_w(0.0)
                    .dir(Direction::Ltr),
                )
                .child(
                    text(format!("{} {}", score.score, score.unit))
                        .font(SMALL_STRONG)
                        .color(p.accent)
                        .dir(Direction::Ltr),
                )
                .child(
                    text(format!("{} · {}", score.source_name, score.captured_at))
                        .font(SMALL)
                        .color(p.muted)
                        .dir(Direction::Ltr),
                )
        }));
    card(p).w_full()
        .child(title(p, t("داده‌ی بنچمارک", "Benchmark data"),
            t("بنچمارک‌های دارای منبع را وارد کنید. داده‌ها فقط روی این دستگاه ذخیره می‌شوند و می‌توان آن‌ها را به‌صورت بسته‌ی JSON جابه‌جا کرد.", "Import sourced benchmarks. Data stays on this device and can be moved in a JSON bundle.")))
        .child(controls)
        .child(score_list)
}

fn monitor_retention(s: &State, p: &Pal) -> El {
    let choices = [
        (30, t("۳۰ روز", "30 days")),
        (90, t("۹۰ روز", "90 days")),
        (365, t("۳۶۵ روز", "365 days")),
        (0, t("همیشه", "Forever")),
    ];
    let controls = row()
        .w_full()
        .gap(8.0)
        .children(choices.into_iter().map(|(days, label)| {
            button(
                p,
                match days {
                    30 => "retention-30",
                    90 => "retention-90",
                    365 => "retention-365",
                    _ => "retention-forever",
                },
                label,
                s.settings.monitor_retention_days == days,
            )
            .on_press(move |s: &mut State| crate::set_monitor_retention(s, days))
        }));
    card(p)
        .w_full()
        .child(title(
            p,
            t("نگهداری تاریخچه‌ی پایش", "Monitor history retention"),
            t(
                "نشست‌های قدیمی هنگام اجرای برنامه پاک می‌شوند. نشست فعال حذف نمی‌شود.",
                "Old sessions are deleted when the app starts. Active sessions are kept.",
            ),
        ))
        .child(controls)
}

fn title(p: &Pal, title: &str, hint: &str) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(text(title).font(H2).color(p.text))
        .child(text(hint).font(SMALL).color(p.muted).wrap())
}

fn hardware(s: &State, p: &Pal, kit: &Kit) -> El {
    let detected_cpu = s
        .sys
        .as_ref()
        .map(|x| x.cpu.brand.clone())
        .unwrap_or_default();
    let detected_gpu = s
        .sys
        .as_ref()
        .and_then(|x| x.primary_gpu())
        .map(|g| g.name.clone())
        .unwrap_or_default();
    let field = |label: &str,
                 edit: &rune::TextEdit,
                 placeholder: String,
                 which: fn(&mut State) -> &mut rune::TextEdit| {
        col()
            .gap(4.0)
            .grow(1.0)
            .min_w(0.0)
            .dir(Direction::Auto)
            .child(text(label).font(SMALL_STRONG).color(p.muted))
            .child(
                TextField::new(label, edit)
                    .hide_label()
                    .placeholder(&placeholder)
                    .on_edit(which)
                    .on_submit(|s: &mut State, _: &mut Tx| apply_settings(s))
                    .build(kit),
            )
    };
    let status = if s.scanning {
        text(t("در حال شناسایی دوباره…", "Detecting again…"))
            .font(SMALL)
            .color(p.muted)
    } else if s.settings.cpu.is_some() || s.settings.gpu.is_some() {
        text(t("مدل دستی فعال است.", "Manual model in use."))
            .font(SMALL)
            .color(p.warn)
    } else {
        text(t("شناسایی خودکار", "Automatic detection"))
            .font(SMALL)
            .color(p.muted)
    };

    card(p).w_full()
        .child(title(
            p,
            t("شناسایی سخت‌افزار", "Hardware detection"),
            t(
                "اگر مدل پردازنده یا کارت گرافیک اشتباه شناسایی شده، نام مدل را بنویسید (مثلاً i5-12400 یا RTX 3060). خالی بگذارید تا خودکار شناسایی شود.",
                "If the CPU or GPU was detected wrongly, type the model (e.g. i5-12400 or RTX 3060). Leave empty for automatic detection.",
            ),
        ))
        .child(
            row().w_full().gap(12.0)
                .child(field(t("پردازنده", "CPU"), &s.cpu_field, detected_cpu, |s| &mut s.cpu_field))
                .child(field(t("کارت گرافیک", "GPU"), &s.gpu_field, detected_gpu, |s| &mut s.gpu_field)),
        )
        .child(
            row().w_full().gap(8.0).center_y()
                .child(button(p, "hw-apply", t("اعمال و شناسایی دوباره", "Apply and detect again"), true).on_press(apply_settings))
                .child(button(p, "hw-auto", t("بازگشت به حالت خودکار", "Back to automatic"), false).on_press(|s: &mut State| {
                    s.cpu_field = rune::TextEdit::new("");
                    s.gpu_field = rune::TextEdit::new("");
                    apply_settings(s);
                }))
                .child(rune::spacer())
                .child(status),
        )
}

fn games_file(s: &State, p: &Pal) -> El {
    let current = match &s.settings.games_file {
        Some(path) => text(ltr(&path.display().to_string()))
            .font(BODY)
            .color(p.text)
            .wrap(),
        None => text(t(
            "فایلی انتخاب نشده؛ فقط فهرست داخلی برنامه استفاده می‌شود.",
            "No file chosen; only the built-in list is used.",
        ))
        .font(BODY)
        .color(p.muted)
        .wrap(),
    };
    let mut c = card(p).w_full()
        .child(title(
            p,
            t("فهرست بازی‌های بیشتر", "More games"),
            t(
                "یک فایل JSON با همان قالب data/games.json انتخاب کنید تا بازی‌هایش به صفحه‌ی «بازی‌ها» اضافه شود. بازی هم‌نام جایگزین نسخه‌ی داخلی می‌شود.",
                "Choose a JSON file in the same format as data/games.json to add its games to the Games page. A game with the same name replaces the built-in entry.",
            ),
        ))
        .child(current);
    if let Some(e) = &s.db_error {
        c = c.child(banner(
            p,
            p.crit,
            t("خواندن فایل ناموفق بود", "Couldn't read the file"),
            e,
        ));
    }
    let mut buttons = row().w_full().gap(8.0).child(
        button(p, "games-pick", t("انتخاب فایل…", "Choose file…"), true).on_press_tx(
            |_: &mut State, tx: &mut Tx| {
                let options = FileDialogOptions {
                    title: t("فایل بازی‌ها", "Games file").into(),
                    ..Default::default()
                }
                .filter("JSON", &["json"]);
                tx.open_file(options, |s: &mut State, result, _| match result {
                    Ok(Some(path)) => {
                        s.settings.games_file = Some(path);
                        crate::persist(s);
                        start_scan(s);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        s.notice = Some(crate::Notice {
                            ok: false,
                            text: e.to_string(),
                            open: None,
                        })
                    }
                });
            },
        ),
    );
    if s.settings.games_file.is_some() {
        buttons = buttons.child(
            button(p, "games-clear", t("حذف فایل", "Remove file"), false).on_press(
                |s: &mut State| {
                    s.settings.games_file = None;
                    crate::persist(s);
                    start_scan(s);
                },
            ),
        );
    }
    c.child(buttons)
}

fn updates(s: &State, p: &Pal) -> El {
    card(p)
        .w_full()
        .child(title(
            p,
            t("به‌روزرسانی", "Updates"),
            t(
                "گلوگاه هنگام باز شدن، نسخه‌ی جدید را از گیت‌هاب بررسی می‌کند.",
                "Gologah checks GitHub for a new version each time it starts.",
            ),
        ))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .flex_wrap()
                .child(
                    button(
                        p,
                        "update-check",
                        t("بررسی به‌روزرسانی", "Check for updates"),
                        false,
                    )
                    .on_press(|s: &mut State| update_ui::start_check(s, true)),
                )
                .child(update_ui::status_line(s, p)),
        )
}

fn usage_ping(s: &State, p: &Pal) -> El {
    let on = s.settings.usage_ping == Some(true);
    card(p)
        .w_full()
        .child(title(
            p,
            t("شمارش ناشناس نصب‌های فعال", "Anonymous active-install count"),
            t(
                "اگر روشن باشد، روزی یک‌بار یک پیام کوچک فرستاده می‌شود تا بدانیم برنامه هنوز نصب است. فقط یک شناسه‌ی تصادفی، نسخه‌ی برنامه و سیستم‌عامل ارسال می‌شود؛ هیچ اطلاعاتی از سخت‌افزار، بازی‌ها یا فایل‌های شما نه. با خاموش کردن، شناسه از این دستگاه پاک می‌شود.",
                "When on, one small message is sent per day so we know the app is still installed. Only a random id, the app version and the OS are sent; nothing about your hardware, games or files. Turning it off deletes the id from this device.",
            ),
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    button(p, "usage-ping-on", t("روشن", "On"), on)
                        .on_press(|s: &mut State| crate::set_usage_ping(s, true)),
                )
                .child(
                    button(p, "usage-ping-off", t("خاموش", "Off"), !on)
                        .on_press(|s: &mut State| crate::set_usage_ping(s, false)),
                ),
        )
}

fn about(p: &Pal) -> El {
    let path = settings::path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "—".into());
    card(p).w_full()
        .child(text(t("درباره", "About")).font(H2).color(p.text))
        .child(text(tf!("گلوگاه نسخه‌ی {}", "Gologah version {}", env!("CARGO_PKG_VERSION"))).font(BODY).color(p.text).dir(Direction::Auto))
        .child(text(tf!("محل ذخیره‌ی تنظیمات: {}", "Settings file: {}", ltr(&path))).font(SMALL).color(p.muted).wrap())
        .child(
            text(t(
                "متن‌باز با مجوز GPL-3.0. فونت وزیرمتن (Vazirmatn) با مجوز SIL OFL 1.1. اطلاعات بازی‌ها از فروشگاه استیم و اعلام رسمی ناشران است.",
                "Open source under GPL-3.0. Vazirmatn font under SIL OFL 1.1. Game data comes from the Steam store and publishers' official listings.",
            ))
            .font(SMALL)
            .color(p.muted)
            .wrap(),
        )
}
