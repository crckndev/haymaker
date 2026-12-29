//! Hardware video encoders.

pub mod nvenc;

/// One encoded picture.
pub struct Packet<'a> {
    pub data: &'a [u8],
    /// Position on the constant frame rate grid.
    pub frame: u64,
    pub keyframe: bool,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Average and peak bits per second.
    pub bitrate: u32,
    pub max_bitrate: u32,
}
