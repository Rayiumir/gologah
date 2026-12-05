// Terminal presentation helpers: colors, bars, headings.

use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};

static COLOR: AtomicBool = AtomicBool::new(false);

pub fn init_color(disabled_by_flag: bool) {
    let enabled = !disabled_by_flag
        && std::env::var_os("NO_COLOR").is_none()
        && std::io::stdout().is_terminal()
        && ansi_supported();
    COLOR.store(enabled, Ordering::Relaxed);
}

#[cfg(windows)]
fn ansi_supported() -> bool {
    // Windows Terminal, VS Code and most modern hosts set one of these.
    std::env::var_os("WT_SESSION").is_some()
        || std::env::var_os("TERM_PROGRAM").is_some()
        || std::env::var_os("ANSICON").is_some()
}

#[cfg(not(windows))]
fn ansi_supported() -> bool {
    std::env::var("TERM").map(|t| t != "dumb").unwrap_or(true)
}

fn paint(code: &str, s: &str) -> String {
    if COLOR.load(Ordering::Relaxed) {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

pub fn bold(s: &str) -> String {
    paint("1", s)
}
pub fn dim(s: &str) -> String {
    paint("2", s)
}
pub fn red(s: &str) -> String {
    paint("31", s)
}
pub fn green(s: &str) -> String {
    paint("32", s)
}
pub fn yellow(s: &str) -> String {
    paint("33", s)
}
pub fn cyan(s: &str) -> String {
    paint("36", s)
}

pub fn heading(s: &str) {
    println!();
    println!("{}", bold(&cyan(&format!("━━ {s} ━━"))));
}

// Color a percentage by load: green < warn <= yellow < crit <= red.
pub fn by_load(pct: f32, warn: f32, crit: f32, text: &str) -> String {
    if pct >= crit {
        red(text)
    } else if pct >= warn {
        yellow(text)
    } else {
        green(text)
    }
}

/// A fixed-width usage bar such as `[██████░░░░]`.
pub fn bar(pct: f32, width: usize) -> String {
    let pct = pct.clamp(0.0, 100.0);
    let filled = ((pct / 100.0) * width as f32).round() as usize;
    let s = format!("{}{}", "█".repeat(filled), "░".repeat(width - filled));
    by_load(pct, 75.0, 92.0, &s)
}

pub fn gib(bytes: u64) -> f64 {
    bytes as f64 / 1024f64.powi(3)
}
