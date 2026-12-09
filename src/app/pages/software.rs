// "Software" page – lists user-facing installed applications and lets the
// user search them or delete an entry (which also clears its stored history).
use super::{page, scroller};
use crate::style::{BODY, BODY_STRONG, H2, Pal, SMALL, SMALL_STRONG, banner, card};
use crate::State;
use gologah::i18n::t;
use gologah::software::InstalledApp;
use rune::{Color, Direction, El, col, el, row, text};
use rune_kit::{Kit, TextField};

pub fn view(s: &State, p: &Pal, kit: &Kit) -> El {
    let header = col()
        .w_full()
        .gap(4.0)
        .child(
            text(t("مدیریت نرم‌افزار", "Software Management"))
                .font(H2)
                .color(p.text),
        )
        .child(
            text(t(
                "برنامه‌های نصب‌شده‌ی قابل حذف روی این سیستم. دکمه‌ی «حذف» حذف‌کننده‌ی خود برنامه را اجرا می‌کند و داده‌های ذخیره‌شده را نیز پاک می‌کند.",
                "Uninstallable applications on this system. Delete launches the app's own uninstaller and clears its stored history.",
            ))
            .font(SMALL)
            .color(p.muted)
            .wrap(),
        );

    // ── search bar ───────────────────────────────────────────────────
    let search_field = TextField::new(t("جستجو…", "Search…"), &s.sw_search)
        .hide_label()
        .on_edit(|s: &mut State| &mut s.sw_search)
        .build(kit);

    let search_bar = card(p)
        .w_full()
        .child(search_field);

    // ── body ─────────────────────────────────────────────────────────
    let query = s.sw_search.text.trim().to_lowercase();

    let visible: Vec<&InstalledApp> = s
        .installed_apps
        .iter()
        .filter(|a| {
            query.is_empty()
                || a.name.to_lowercase().contains(&query)
                || a.source.to_lowercase().contains(&query)
                || a.version.to_lowercase().contains(&query)
        })
        .collect();

    let body = if s.apps_loading {
        col().w_full().child(
            text(t("در حال بارگذاری…", "Loading…"))
                .font(BODY)
                .color(p.muted),
        )
    } else if s.installed_apps.is_empty() {
        col().w_full().child(
            text(t(
                "هیچ نرم‌افزاری پیدا نشد.",
                "No installed software found.",
            ))
            .font(BODY)
            .color(p.muted),
        )
    } else if visible.is_empty() {
        col().w_full().child(
            text(t(
                "نتیجه‌ای برای این جستجو نیست.",
                "No results match your search.",
            ))
            .font(BODY)
            .color(p.muted),
        )
    } else {
        let mut list = col().w_full().gap(6.0);
        for (idx, app) in visible.into_iter().enumerate() {
            list = list.child(app_row(app, idx, p));
        }
        list
    };

    let mut content = page("software-page")
        .child(header)
        .child(search_bar);

    if let Some(err) = &s.software_error {
        content = content.child(banner(
            p,
            p.crit,
            t("خطا در بارگذاری نرم‌افزارها", "Error loading software list"),
            err,
        ));
    }

    content = content.child(body);

    scroller("software-scroll", content)
}

// ── one row ──────────────────────────────────────────────────────────

fn source_color(source: &str, p: &Pal) -> Color {
    match source {
        "Flatpak" => p.ok,
        "Snap"    => p.warn,
        "Windows" => p.accent,
        _         => p.info,   // "Desktop" and anything else
    }
}

fn app_row(app: &InstalledApp, idx: usize, p: &Pal) -> El {
    let name  = app.name.clone();
    let name2 = name.clone();
    let ver   = app.version.clone();
    let path  = app.install_path.clone();

    // Rune element keys must be `&'static str`; Box::leak is intentional here –
    // the strings are small and live for the program's lifetime.
    let key_s: &'static str  = Box::leak(format!("sw-row-{idx}").into_boxed_str());
    let del_s: &'static str  = Box::leak(format!("sw-del-{idx}").into_boxed_str());

    let badge_color = source_color(&app.source, p);

    let name_col = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(
                    text(&name)
                        .font(BODY_STRONG)
                        .color(p.text)
                        .dir(Direction::Auto),
                )
                .child(
                    // Source badge
                    el()
                        .px(7.0)
                        .py(1.0)
                        .radius(8.0)
                        .fill(Color { a: 0.15, ..badge_color })
                        .border(1.0, Color { a: 0.5, ..badge_color })
                        .child(
                            text(&app.source)
                                .font(SMALL_STRONG)
                                .color(badge_color),
                        ),
                )
                .children((!ver.is_empty()).then(|| {
                    text(format!("v{ver}"))
                        .font(SMALL)
                        .color(p.muted)
                        .dir(Direction::Ltr)
                })),
        )
        .children((!path.is_empty()).then(|| {
            text(&path)
                .font(SMALL)
                .color(p.muted)
                .dir(Direction::Ltr)
                .wrap()
        }));

    let delete_btn = el()
        .key(del_s)
        .role("button")
        .label(t("حذف", "Delete").to_string())
        .focusable(true)
        .px(16.0)
        .py(7.0)
        .radius(8.0)
        .fill(p.card)
        .border(1.0, p.crit)
        .hover_fill(Color { a: 0.10, ..p.crit })
        .child(
            text(t("حذف", "Delete"))
                .font(SMALL_STRONG)
                .color(p.crit),
        )
        .on_press(move |s: &mut State| {
            crate::delete_installed_app(s, name2.clone());
        });

    card(p)
        .key(key_s)
        .w_full()
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(name_col)
                .child(delete_btn),
        )
}
