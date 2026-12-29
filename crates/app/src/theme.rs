//! Every color, size and movement in one place.

use gpui::{BoxShadow, FontFeatures, Hsla, Pixels, hsla, point, px, rgb, rgba};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

macro_rules! colors {
    ($($(#[$about:meta])* $name:ident = $hex:literal;)*) => {
        $($(#[$about])* pub fn $name() -> Hsla { rgb($hex).into() })*
    };
}

colors! {
    /// The window's frame: icon rail, top bar and everything behind the pages.
    back = 0x0b0c0e;
    page = 0x111215;
    /// Panels, cards and lists on a page.
    panel = 0x17181c;
    control = 0x202227;
    control_hover = 0x2a2d34;
    control_down = 0x343841;
    line = 0x24262c;
    line_strong = 0x383c45;
    text = 0xf4f5f7;
    text_muted = 0xa4a9b4;
    text_faint = 0x6f7480;
    red = 0xff5257;
    green = 0x45d483;
    blue = 0x5b9dff;

    wave_kept = 0xd3d6dc;
    wave_muted = 0x30333a;

    // Blocks on the editor's timeline, by what they are.
    block_video = 0x2b3a55;
    block_text = 0x2456c4;
    block_caption = 0xa95a12;
    block_shape = 0xb03a6d;
    block_sound = 0x15795a;
    block_music = 0x6a3fc0;
    block_effect = 0x9a3fb5;
}

static ACCENT: AtomicU32 = AtomicU32::new(0xffd21f);
static STILL: AtomicBool = AtomicBool::new(false);

/// Main buttons, progress, and whatever is switched on. The user picks it.
pub fn accent() -> Hsla {
    rgb(ACCENT.load(Ordering::Relaxed)).into()
}

pub fn accent_hover() -> Hsla {
    let mut color = accent();
    color.l = (color.l + 0.07).min(0.95);
    color
}

/// Text on top of the accent color: black or white, whichever is readable.
pub fn on_accent() -> Hsla {
    let hex = ACCENT.load(Ordering::Relaxed);
    let part = |shift: u32| f64::from((hex >> shift) & 0xff) / 255.;
    let light = 0.299 * part(16) + 0.587 * part(8) + 0.114 * part(0);
    rgb(if light > 0.55 { 0x111215 } else { 0xffffff }).into()
}

pub fn set_accent(hex: u32) {
    ACCENT.store(hex, Ordering::Relaxed);
}

/// The colors to choose from in the settings.
pub const ACCENTS: [(u32, &str); 10] = [
    (0xffd21f, "Yellow"),
    (0xff9838, "Orange"),
    (0xff5a5f, "Red"),
    (0xff6fae, "Pink"),
    (0xa98bff, "Violet"),
    (0x5b9dff, "Blue"),
    (0x38d5e8, "Cyan"),
    (0x3fdc97, "Green"),
    (0xb8f13c, "Lime"),
    (0xf2f3f5, "White"),
];

/// Behind symbols and labels on top of footage.
pub fn shade() -> Hsla {
    rgba(0x000000a8).into()
}

pub fn glass() -> Hsla {
    rgba(0x0e0f12d9).into()
}

pub const RAIL: f32 = 78.;
pub const TOP_BAR: f32 = 56.;
pub const GUTTER: f32 = 28.;
/// Lists start this far left of their content, so nothing beside the first card is cut off.
pub const BLEED: f32 = 12.;

pub const CARD_CORNER: Pixels = px(12.);
pub const PANEL_CORNER: Pixels = px(12.);
pub const CONTROL_CORNER: Pixels = px(8.);
pub const SMALL_CORNER: Pixels = px(6.);

/// Under menus, dialogs and notes.
pub fn shadow() -> Vec<BoxShadow> {
    let part = |y: f32, blur: f32, strength: f32| BoxShadow {
        color: hsla(0., 0., 0., strength),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    vec![part(12., 32., 0.45), part(2., 6., 0.3)]
}

/// Under a card that comes closer, from 0 to 1.
pub fn lift(strength: f32) -> Vec<BoxShadow> {
    let part = |color: Hsla, y: f32, blur: f32| BoxShadow {
        color: color.opacity(strength.clamp(0., 1.)),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    vec![
        part(hsla(0., 0., 0., 0.55), 14., 34.),
        part(accent().opacity(0.2), 2., 24.),
    ]
}

/// Light that falls from something in the accent color, from 0 to 1.
pub fn glow(strength: f32) -> Vec<BoxShadow> {
    let part = |y: f32, blur: f32, part: f32| BoxShadow {
        color: accent().opacity(part * strength.clamp(0., 1.)),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    vec![part(4., 22., 0.42), part(0., 5., 0.2)]
}

/// Around whatever the keyboard is on.
pub fn ring() -> Vec<BoxShadow> {
    let part = |color, spread| BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(spread),
        inset: false,
    };
    vec![part(text(), 4.), part(page(), 2.)]
}

/// Digits of equal width, so times do not wobble while they count.
pub fn steady_digits() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// The best system font this Windows version has.
pub fn text_font(installed: &[String]) -> &'static str {
    pick(installed, "Segoe UI Variable Text", "Segoe UI")
}

/// Windows' own symbols for the window buttons.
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

/// How long a clip takes to grow into the player.
pub const GROW: Duration = Duration::from_millis(280);
/// Pictures that finish loading, and pages that replace each other.
pub const FADE: Duration = Duration::from_millis(160);

pub fn set_still(still: bool) {
    STILL.store(still, Ordering::Relaxed);
}

/// Whether the user or Windows wants no animations.
pub fn is_still() -> bool {
    STILL.load(Ordering::Relaxed)
}

/// How far a movement has come, from 0 to 1. Starts fast and lands softly.
pub fn progress(since: Instant, length: Duration) -> f32 {
    if is_still() {
        return 1.;
    }
    let time = (since.elapsed().as_secs_f32() / length.as_secs_f32().max(0.001)).min(1.);
    1. - (1. - time).powi(4)
}

pub fn between(from: f32, to: f32, progress: f32) -> f32 {
    from + (to - from) * progress
}

/// A color between two others.
pub fn mix(from: Hsla, to: Hsla, part: f32) -> Hsla {
    let (a, b) = (gpui::Rgba::from(from), gpui::Rgba::from(to));
    let part = part.clamp(0., 1.);
    gpui::Rgba {
        r: between(a.r, b.r, part),
        g: between(a.g, b.g, part),
        b: between(a.b, b.b, part),
        a: between(a.a, b.a, part),
    }
    .into()
}
