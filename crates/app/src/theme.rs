//! Every color, size and movement in one place. The footage is the only thing with color.

use gpui::{FontFeatures, Hsla, Pixels, px, rgb, rgba};
use std::sync::Arc;
use std::time::{Duration, Instant};

macro_rules! colors {
    ($($(#[$about:meta])* $name:ident = $hex:literal;)*) => {
        $($(#[$about])* pub fn $name() -> Hsla { rgb($hex).into() })*
    };
}

colors! {
    window = 0x161616;
    /// Behind pictures that have not loaded yet.
    empty = 0x222222;
    control = 0x262626;
    control_hover = 0x303030;
    line = 0x2a2a2a;
    text = 0xededed;
    text_muted = 0x949494;
    text_faint = 0x6e6e6e;
    wave_kept = 0xcfcfcf;
    wave_cut = 0x4a4a4a;
    wave_muted = 0x333333;
}

/// Over footage, so white symbols stay readable.
pub fn shade() -> Hsla {
    rgba(0x0000008c).into()
}

pub const SIDEBAR: f32 = 184.;
pub const TOP_BAR: f32 = 52.;
pub const GUTTER: f32 = 28.;
/// Pages start this far left of their content, so nothing beside the first clip is cut off.
pub const BLEED: f32 = 12.;
pub const CLIP_CORNER: Pixels = px(10.);
pub const BUTTON_CORNER: Pixels = px(8.);

/// Digits of equal width, so times do not wobble while they count.
pub fn steady_digits() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// The best system font this Windows version has.
pub fn text_font(installed: &[String]) -> &'static str {
    pick(installed, "Segoe UI Variable Text", "Segoe UI")
}

/// Windows' own symbols, for buttons that have no text.
pub fn symbol_font(installed: &[String]) -> &'static str {
    pick(installed, "Segoe Fluent Icons", "Segoe MDL2 Assets")
}

fn pick(installed: &[String], wanted: &'static str, fallback: &'static str) -> &'static str {
    if installed.iter().any(|name| name == wanted) {
        wanted
    } else {
        fallback
    }
}

pub mod symbol {
    pub const SEARCH: &str = "\u{e721}";
    pub const CLEAR: &str = "\u{e711}";
    pub const PLAY: &str = "\u{f5b0}";
    pub const STAR: &str = "\u{e734}";
    pub const STAR_FILLED: &str = "\u{e735}";
    pub const MORE: &str = "\u{e712}";
    pub const MINIMIZE: &str = "\u{e921}";
    pub const MAXIMIZE: &str = "\u{e922}";
    pub const RESTORE: &str = "\u{e923}";
    pub const CLOSE: &str = "\u{e8bb}";
}

/// How long a clip takes to grow into the player.
pub const GROW: Duration = Duration::from_millis(280);
/// Pictures that finish loading, and pages that replace each other.
pub const FADE: Duration = Duration::from_millis(150);

/// How far a movement has come, from 0 to 1. Starts fast and lands softly.
pub fn progress(since: Instant, length: Duration) -> f32 {
    let time = (since.elapsed().as_secs_f32() / length.as_secs_f32().max(0.001)).min(1.);
    1. - (1. - time).powi(4)
}

pub fn between(from: f32, to: f32, progress: f32) -> f32 {
    from + (to - from) * progress
}
