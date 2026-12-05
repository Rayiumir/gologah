// "Steam search" page: find any game on the Steam store and see how this
// system stacks up against its published requirements.

use super::games::evaluation_card;
use super::{page, scroller};
use crate::State;
use crate::steam_ui::Phase;
use crate::style::{BODY, BODY_STRONG, H2, Pal, SMALL, SMALL_STRONG, banner, button, card};
use gologah_core::i18n::t;
use gologah_core::steam::RawLevel;
use gologah_core::tf;
use rune::{Direction, El, Tx, col, row, text};
use rune_kit::{Kit, TextField};

pub fn view(s: &State, p: &Pal, kit: &Kit) -> El {
    let field = TextField::new(t("نام بازی", "Game name"), &s.search)
        .hide_label()
        .placeholder(t(
            "نام بازی را بنویسید (ترجیحاً انگلیسی)، مثلاً Elden Ring",
            "Type a game name, e.g. Elden Ring",
        ))
        .on_edit(|s: &mut State| &mut s.search)
        .on_submit(|s: &mut State, _tx: &mut Tx| run_search(s))
        .build(kit)
        .grow(1.0)
        .min_w(0.0);

    let search_bar = card(p)
        .w_full()
        .child(text(t("جستجو در فروشگاه استیم", "Search the Steam store")).font(H2).color(p.text))
        .child(
            text(t(
                "سیستم مورد نیاز رسمی هر بازی از استیم گرفته می‌شود و با سخت‌افزار شما مقایسه می‌شود.",
                "Each game's official requirements are fetched from Steam and compared with your hardware.",
            ))
            .font(SMALL)
            .color(p.muted)
            .wrap(),
        )
        .child(row().w_full().gap(10.0).center_y().child(field).child(button(p, "steam-go", t("جستجو", "Search"), true).on_press(run_search)));

    let body: El = match &s.steam.phase {
        Phase::Idle => hint(
            p,
            t("نام یک بازی را جستجو کنید.", "Search for a game to begin."),
        ),
        Phase::Searching => hint(p, t("در حال جستجو در استیم…", "Searching Steam…")),
        Phase::Failed(msg) if s.steam.game.is_some() => col()
            .w_full()
            .gap(10.0)
            .child(banner(
                p,
                p.warn,
                t("به‌روزرسانی ناموفق بود", "Refresh failed"),
                msg,
            ))
            .child(loaded(s, p)),
        Phase::Failed(msg) => banner(p, p.crit, t("خطا", "Error"), msg),
        Phase::Results => results(s, p),
        Phase::Loading { name, .. } => hint(
            p,
            &tf!(
                "در حال دریافت سیستم مورد نیاز «{}»…",
                "Fetching requirements for “{}”…",
                name
            ),
        ),
        Phase::Loaded => loaded(s, p),
    };

    scroller(
        "steam-scroll",
        page("steam-page").child(search_bar).child(body),
    )
}

fn run_search(s: &mut State) {
    let q = s.search.text.clone();
    let w = s.waker.clone();
    s.steam.search(&q, w);
}

fn hint(p: &Pal, msg: &str) -> El {
    card(p)
        .w_full()
        .child(text(msg).font(BODY).color(p.muted).wrap())
}

fn results(s: &State, p: &Pal) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(
            text(tf!(
                "{} نتیجه — روی یک بازی بزنید",
                "{} results — choose a game",
                s.steam.hits.len()
            ))
            .font(SMALL)
            .color(p.muted),
        )
        .children(s.steam.hits.iter().map(|h| {
            let (id, name) = (h.id, h.name.clone());
            row()
                .key(format!("hit-{id}"))
                .role("button")
                .label(h.name.clone())
                .focusable(true)
                .w_full()
                .px(14.0)
                .py(10.0)
                .gap(10.0)
                .center_y()
                .radius(10.0)
                .fill(p.card)
                .border(1.0, p.border)
                .hover_fill(p.accent_soft)
                .child(
                    text(&h.name)
                        .font(BODY_STRONG)
                        .color(p.text)
                        .dir(Direction::Auto),
                )
                .child(rune::spacer())
                .child(
                    text(format!("appid {id}"))
                        .font(SMALL)
                        .color(p.muted)
                        .dir(Direction::Ltr),
                )
                .on_press(move |s: &mut State| {
                    crate::open_steam_game(s, id, name.clone(), false);
                })
        }))
}

fn loaded(s: &State, p: &Pal) -> El {
    let (Some(g), Some(e)) = (&s.steam.game, &s.steam.eval) else {
        return hint(
            p,
            t(
                "در انتظار شناسایی سخت‌افزار…",
                "Waiting for hardware detection…",
            ),
        );
    };
    let appid = g.appid;
    let game_name = g.name.clone();
    let mut out = col()
        .w_full()
        .gap(12.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(tf!(
                        "نتیجه برای {} (appid {})",
                        "Result for {} (appid {})",
                        g.name,
                        g.appid
                    ))
                    .font(SMALL)
                    .color(p.muted)
                    .dir(Direction::Auto),
                )
                .child(rune::spacer())
                .child(
                    row()
                        .gap(8.0)
                        .child(
                            button(
                                p,
                                "steam-refresh",
                                t("به‌روزرسانی مشخصات", "Refresh requirements"),
                                false,
                            )
                            .on_press(move |s: &mut State| {
                                crate::open_steam_game(s, appid, game_name.clone(), true)
                            }),
                        )
                        .child(
                            button(p, "steam-store", t("صفحه در استیم", "Open in Steam"), false)
                                .on_press_tx(move |_: &mut State, tx: &mut Tx| {
                                    let _ = tx.open_url(&format!(
                                        "https://store.steampowered.com/app/{appid}/"
                                    ));
                                }),
                        )
                        .child(
                            button(
                                p,
                                "steam-back",
                                t("بازگشت به نتایج", "Back to results"),
                                false,
                            )
                            .on_press(|s: &mut State| s.steam.back()),
                        ),
                ),
        )
        .children(cache_status(s, p))
        .child(evaluation_card(e, None, true, p));

    if !g.unmatched.is_empty() {
        out = out.child(
            card(p)
                .w_full()
                .child(
                    text(t(
                        "این قطعه‌ها در پایگاه‌داده نیستند؛ آن بخش «نامشخص» نشان داده می‌شود:",
                        "These parts aren't in the database; that part shows as Unknown:",
                    ))
                    .font(SMALL_STRONG)
                    .color(p.warn)
                    .wrap(),
                )
                .children(g.unmatched.iter().map(|u| {
                    text(format!("• {u}"))
                        .font(SMALL)
                        .color(p.text)
                        .dir(Direction::Ltr)
                        .wrap()
                })),
        );
    }
    out.child(
        text(t(
            "سیستم مورد نیاز اعلام‌شده در استیم",
            "Requirements as listed on Steam",
        ))
        .font(H2)
        .color(p.text),
    )
    .child(
        row()
            .w_full()
            .gap(14.0)
            .items_start()
            .child(raw_level(p, t("حداقل", "Minimum"), &g.minimum))
            .child(match &g.recommended {
                Some(r) => raw_level(p, t("پیشنهادی", "Recommended"), r),
                None => card(p).grow(1.0).min_w(0.0).child(
                    text(t(
                        "ناشر سیستم پیشنهادی اعلام نکرده است.",
                        "No recommended specs listed.",
                    ))
                    .font(SMALL)
                    .color(p.muted),
                ),
            }),
    )
}

fn cache_status(s: &State, p: &Pal) -> Option<El> {
    let fetched_at = s.steam_cache_fetched_at.as_ref()?;
    let freshness = if s.steam_cache_stale {
        t(
            "کش بیش از ۷ روز قدیمی است",
            "Cached data is older than 7 days",
        )
    } else {
        t("کش به‌روز است", "Cache is current")
    };
    Some(
        text(tf!(
            "{} · آخرین دریافت: {}",
            "{} · Last fetched: {}",
            freshness,
            fetched_at
        ))
        .font(SMALL)
        .color(p.muted)
        .dir(Direction::Ltr),
    )
}

// The publisher's own lines, shown verbatim (English, left-to-right).
fn raw_level(p: &Pal, title: &str, l: &RawLevel) -> El {
    card(p)
        .grow(1.0)
        .min_w(0.0)
        .child(text(title).font(SMALL_STRONG).color(p.muted))
        .children(l.lines.iter().map(|(k, v)| {
            col()
                .w_full()
                .gap(0.0)
                .dir(Direction::Ltr)
                .child(text(k).font(SMALL).color(p.muted))
                .child(text(v).font(SMALL).color(p.text).wrap())
        }))
}
