//! Records what single programs and microphones play, and makes sounds of its own.

mod capture;
mod devices;
mod effects;

pub use capture::{Capture, RATE, Source, VISIT};
pub use devices::{Device, microphones, programs};
pub use effects::{SoundEffect, play, quiet, samples, sound_effects};
