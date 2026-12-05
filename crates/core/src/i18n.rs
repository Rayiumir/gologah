// Minimal bilingual (Persian / English) text selection.
// Every user-facing string in the app is written as a `(fa, en)` pair and
// chosen at runtime, so there is no lookup table to keep in sync.

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Fa,
    En,
}

pub fn set_lang(lang: Lang) {
    ENGLISH.store(lang == Lang::En, Ordering::Relaxed);
}

pub fn is_en() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

// Pick the Persian or English variant of a static string.
pub fn t(fa: &'static str, en: &'static str) -> &'static str {
    if is_en() { en } else { fa }
}

// Same as [`t`] but for owned/formatted strings.
pub fn ts(fa: String, en: String) -> String {
    if is_en() { en } else { fa }
}

// Format a value with `format!` in both languages and pick one.
#[macro_export]
macro_rules! tf {
    ($fa:expr, $en:expr $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_en() { format!($en $(, $arg)*) } else { format!($fa $(, $arg)*) }
    };
}

// Wrap a left-to-right fragment (a path, a model name) in Unicode
// directional isolates so it keeps its order inside Persian text.
pub fn ltr(s: &str) -> String {
    if is_en() {
        s.to_string()
    } else {
        format!("\u{2066}{s}\u{2069}")
    }
}
