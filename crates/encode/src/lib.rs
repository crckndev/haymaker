//! Video encoders: the one on NVIDIA cards directly, and everything else through Windows.

pub mod nvenc;
mod system;

use gpu::{Gpu, Nv12Texture, Result};
use nvenc::Nvenc;
use system::System;

pub use nvenc::pictures;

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

/// Receives every finished picture, between two frames, so it has to be quick.
pub type Sink = Box<dyn FnMut(Packet)>;

/// Everything is called from the thread that records.
pub trait Encoder {
    /// The next picture to draw into, or `None` while all of them are in use. `beside` was given
    /// out before and is still being drawn.
    fn acquire(&mut self, beside: Option<usize>) -> Result<Option<usize>>;
    fn picture(&self, index: usize) -> &Nv12Texture;
    /// Encodes a picture as this frame.
    fn submit(&mut self, index: usize, frame: u64) -> Result<()>;
    /// Encodes the last picture once more.
    fn repeat(&mut self, frame: u64) -> Result<()>;
    /// Counts a frame that was left out.
    fn skip(&mut self);
    /// How many frames were left out so far.
    fn skipped(&self) -> u64;
    /// Hands over everything that is still on its way.
    fn finish(&mut self) -> Result<()>;
    fn name(&self) -> String;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// NVIDIA's video chip.
    Nvidia,
    /// Whatever video chip Windows knows: AMD, Intel, and also NVIDIA.
    Windows,
    /// The processor.
    Software,
}

/// What to try, best first. A wish comes before everything else, but if it does not work here
/// the others do.
pub fn order(auto: bool, wish: Kind) -> Vec<Kind> {
    let mut all = vec![Kind::Nvidia, Kind::Windows, Kind::Software];
    if !auto {
        all.retain(|kind| *kind != wish);
        all.insert(0, wish);
    }
    all
}

pub fn open(
    kind: Kind,
    gpu: &Gpu,
    settings: &Settings,
    pictures: Vec<Nv12Texture>,
    sink: Sink,
) -> Result<Box<dyn Encoder>> {
    Ok(match kind {
        Kind::Nvidia => Box::new(Nvenc::new(gpu, settings, 4, pictures, sink)?),
        Kind::Windows => Box::new(System::new(gpu, settings, pictures, sink, true)?),
        Kind::Software => Box::new(System::new(gpu, settings, pictures, sink, false)?),
    })
}
