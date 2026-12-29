//! Edits: what they are made of, how they look and sound, and how they become a video file.

mod effects;
mod export;
mod files;
pub mod model;
mod ops;
mod preview;
mod render;
mod sound;
mod source;
mod text;

pub use effects::{SoundEffect, sound_effects};
pub use export::{ExportReport, ExportSettings, Limit, export, fitting};
pub use files::{Beats, FileInfo, filmstrip, find_beats, find_speech, probe, waveform};
pub use ops::SHORTEST;
pub use preview::{Preview, PreviewEvent, PreviewOptions};
pub use render::{Canvas, Renderer, still};
pub use sound::Mixer;
pub use text::fonts;
