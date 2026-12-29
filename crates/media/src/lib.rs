//! Reading, showing and summarizing recorded video.

mod aac;
mod audio;
mod decode;
mod picture;
mod player;
mod preview;
mod scale;

pub use aac::Aac;
pub use audio::{AudioReader, RATE};
pub use decode::{Decoded, VideoReader};
pub use picture::PictureChain;
pub use player::{Event, Player, PlayerOptions};
pub use preview::{Preview, STRIP_FRAMES, STRIP_SIZE, WAVE_RATE, make_preview, read_waves};

/// Media times count in 100 ns units, like Windows does.
pub const MS: i64 = 10_000;
