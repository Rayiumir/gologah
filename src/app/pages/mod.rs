pub mod games;
pub mod monitor;
pub mod settings;
pub mod software;
pub mod steam;
pub mod system;

use rune::{El, ScrollSpec, col};

// Scrolling page body with the standard gutter.
pub fn page(key: &'static str) -> El {
    col().key(key).w_full().padding(20.0).gap(14.0)
}

pub fn scroller(key: &'static str, content: El) -> El {
    col()
        .key(key)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(content)
}
