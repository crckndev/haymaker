//! Sources of game frames, and the clock that decides when to take one.

mod screen;
mod ticker;
mod window;

pub use screen::ScreenCapture;
pub use ticker::{Tick, Ticker, clock_now};
pub use window::{Limit, WindowCapture};

use gpu::Result;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

/// A captured image that stays valid until the source is asked to release it.
pub struct Frame {
    pub texture: ID3D11Texture2D,
    /// The part of the texture that holds the picture, from the top left.
    pub width: u32,
    pub height: u32,
    /// When Windows showed it, in 100 ns units of the performance counter.
    pub time: i64,
}

pub trait Source {
    /// Returns the newest image since the last call, or `None` when nothing changed.
    fn next(&mut self) -> Result<Option<Frame>>;

    /// Gives the image back once the GPU commands that read it are queued.
    fn release(&mut self);

    /// Whether an image may be kept while the next one is taken. Using two at once interrupts the
    /// game's own work on the GPU only half as often.
    fn holds_two(&self) -> bool {
        false
    }

    /// Whether other windows in front of the game are in the image, too.
    fn sees_everything(&self) -> bool {
        false
    }
}
