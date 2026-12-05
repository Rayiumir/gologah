// Shared look: palette, type scale and small building blocks (cards, pills,
// bars, sparklines).

use gologah_core::analyze::Severity;
use gologah_core::games::Status;
use rune::{Color, El, Shape, TextStyle, canvas, col, el, oklch, oklcha, row, text, tok};

pub const H1: TextStyle = TextStyle::new(22.0, 700.0);
pub const H2: TextStyle = TextStyle::new(15.0, 600.0);
pub const BODY: TextStyle = TextStyle::new(13.5, 400.0);
pub const BODY_STRONG: TextStyle = TextStyle::new(13.5, 600.0);
pub const SMALL: TextStyle = TextStyle::new(12.0, 400.0);
pub const SMALL_STRONG: TextStyle = TextStyle::new(12.0, 600.0);
pub const NUMBER: TextStyle = TextStyle::new(28.0, 700.0);

// Colours for one appearance.
#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Color,
    pub card: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub track: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub ok: Color,
    pub warn: Color,
    pub crit: Color,
    pub info: Color,
}

pub fn pal(dark: bool) -> Pal {
    let t = tok::theme(dark);
    let l = if dark { 0.74 } else { 0.58 };
    Pal {
        bg: t.bg,
        card: t.card,
        border: t.card_border,
        text: t.text,
        muted: t.text_secondary,
        track: t.control_track,
        accent: oklch(l, 0.15, 265.0),
        accent_soft: oklcha(l, 0.15, 265.0, if dark { 0.22 } else { 0.14 }),
        ok: oklch(l, 0.15, 150.0),
        warn: oklch(l + 0.08, 0.15, 75.0),
        crit: oklch(l, 0.19, 25.0),
        info: oklch(l, 0.12, 240.0),
    }
}

impl Pal {
    pub fn severity(&self, s: Severity) -> Color {
        match s {
            Severity::Critical => self.crit,
            Severity::Warn => self.warn,
            Severity::Info => self.info,
            Severity::Ok => self.ok,
        }
    }

    pub fn status(&self, s: Status) -> Color {
        match s {
            Status::BelowMinimum => self.crit,
            Status::Minimum => self.warn,
            Status::Recommended | Status::Exceeds => self.ok,
            Status::Unknown => self.muted,
        }
    }

    // Green below `warn`, amber up to `crit`, red above.
    pub fn load(&self, pct: f32, warn: f32, crit: f32) -> Color {
        if pct >= crit {
            self.crit
        } else if pct >= warn {
            self.warn
        } else {
            self.ok
        }
    }
}

pub fn card(p: &Pal) -> El {
    col()
        .padding(16.0)
        .gap(8.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.border)
}

// A rounded tag with a coloured outline and tinted fill.
pub fn pill(label: &str, c: Color) -> El {
    el().px(9.0)
        .py(2.0)
        .radius(10.0)
        .fill(Color { a: 0.14, ..c })
        .border(1.0, Color { a: 0.55, ..c })
        .child(text(label).font(SMALL_STRONG).color(c))
}

// A horizontal meter filled to `pct` (0–100).
pub fn meter(p: &Pal, pct: f32, color: Color) -> El {
    let frac = (pct / 100.0).clamp(0.0, 1.0);
    row()
        .w_full()
        .h(6.0)
        .radius(3.0)
        .fill(p.track)
        .child(el().h(6.0).w_frac(frac.max(0.001)).radius(3.0).fill(color))
}

// A 0–100 sparkline over `values`, oldest first.
pub fn sparkline(values: &[f32], color: Color, w: f32, h: f32) -> El {
    let n = values.len();
    let mut shape = Shape::new();
    if n >= 2 {
        let step = w / (n - 1) as f32;
        let pts: Vec<[f32; 2]> = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                [
                    i as f32 * step,
                    h - v.clamp(0.0, 100.0) / 100.0 * (h - 2.0) - 1.0,
                ]
            })
            .collect();
        let mut area = pts.clone();
        area.push([w, h]);
        area.push([0.0, h]);
        shape = shape
            .fill(area, Color { a: 0.18, ..color })
            .stroke(pts, 1.6, color);
    }
    canvas(shape.view_box(w, h)).w_full().h(h)
}

pub fn label_value(p: &Pal, label: &str, value: String) -> El {
    row()
        .w_full()
        .gap(8.0)
        .justify_between()
        .child(
            text(label)
                .font(SMALL)
                .color(p.muted)
                .dir(rune::Direction::Auto),
        )
        .child(
            text(value)
                .font(SMALL_STRONG)
                .color(p.text)
                .dir(rune::Direction::Auto),
        )
}

// Push button; the caller attaches `on_press` / `on_press_tx`.
pub fn button(p: &Pal, key: &'static str, label: &str, primary: bool) -> El {
    el().key(key)
        .role("button")
        .label(label.to_string())
        .focusable(true)
        .px(16.0)
        .py(7.0)
        .radius(8.0)
        .fill(if primary { p.accent } else { p.card })
        .border(1.0, if primary { p.accent } else { p.border })
        .hover_fill(if primary {
            Color {
                a: 0.85,
                ..p.accent
            }
        } else {
            p.accent_soft
        })
        .child(
            text(label)
                .font(SMALL_STRONG)
                .color(if primary { p.bg } else { p.text }),
        )
}

// Coloured side-bar message (errors, confirmations).
pub fn banner(p: &Pal, color: Color, title: &str, body: &str) -> El {
    row()
        .w_full()
        .radius(10.0)
        .fill(p.card)
        .border(1.0, p.border)
        .child(el().w(4.0).self_stretch().radius(2.0).fill(color))
        .child(
            col()
                .padding(12.0)
                .gap(4.0)
                .grow(1.0)
                .min_w(0.0)
                .child(text(title).font(SMALL_STRONG).color(color))
                .child(text(body).font(BODY).color(p.text).wrap()),
        )
}
