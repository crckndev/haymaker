//! What the recorder and the window tell each other, one line of JSON per message, over a pipe
//! that only programs of the same user can open.

mod info;
mod pipe;

pub use info::{ClipInfo, Kind, MarkInfo, Outcome, TrackInfo, TrackKind};
pub use pipe::{Client, Server};

use serde::{Deserialize, Serialize};

/// From the window to the recorder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Request {
    /// Asks for the current status. It comes again by itself whenever it changes.
    Hello,
    /// The settings file has changed.
    Reload,
    SaveClip {
        seconds: u32,
    },
    Bookmark,
    StartRecording,
    StopRecording,
    Screenshot,
    Pause(bool),
    MuteMic(bool),
    /// Finishes clips that are still waiting, also while a game runs.
    Finish,
    Quit,
}

/// From the recorder to the window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    Status(Status),
    Saved(Box<ClipInfo>),
    Failed(String),
    Marked,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    /// No game is running.
    #[default]
    Waiting,
    /// The last minutes are kept and can be saved.
    Replay,
    Paused,
    /// A game runs, but recording it does not work. `Status::trouble` says why.
    Trouble,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub state: State,
    pub game: Option<String>,
    /// File name of the game's program.
    pub program: Option<String>,
    pub trouble: Option<String>,
    /// How much can be saved right now.
    pub kept_ms: u64,
    /// Since when a recording without a set length runs.
    pub recording_ms: Option<u64>,
    pub size: (u32, u32),
    pub fps: u32,
    /// Pictures that could not be taken in time.
    pub dropped: u64,
    pub encoder: String,
    /// Share of the whole processor, in percent, and memory in megabytes.
    pub processor: f32,
    pub memory: f32,
    /// Names of the sounds that are being recorded.
    pub sounds: Vec<String>,
    pub mic_muted: bool,
    /// Clips that are saved but not finished yet.
    pub waiting: u32,
    /// Whether Counter-Strike 2 has reported something since it started.
    pub cs2: bool,
}
