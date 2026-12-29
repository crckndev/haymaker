//! Reading and showing recorded video.

mod decode;
mod picture;

pub use decode::{Decoded, VideoReader};
pub use picture::PictureChain;
