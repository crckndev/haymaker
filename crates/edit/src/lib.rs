//! Edits: what they are made of, how they look and sound, and how they become a video file.

mod copy;
mod export;
mod files;
pub mod model;
mod montage;
mod ops;
mod preview;
mod render;
mod sound;
mod source;
mod speech;
mod text;

pub use ::sound::{SoundEffect, samples as effect_samples, sound_effects};
pub use copy::untouched;
pub use export::{ExportReport, ExportSettings, Limit, export, fitting, original_rate};
pub use files::{Beats, FileInfo, filmstrip, find_beats, find_speech, probe, waveform};
pub use montage::{MontageOptions, Pace, montage};
pub use ops::SHORTEST;
pub use preview::{Preview, PreviewEvent, PreviewOptions};
pub use render::{Canvas, Renderer, still};
pub use sound::Mixer;
pub use speech::{can_transcribe, lines, read_subtitles, transcribe, write_subtitles};
pub use text::fonts;
