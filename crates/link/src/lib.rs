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
    /// Records nothing for so many milliseconds, and then goes on.
    Rest(u32),
    /// Shows a title and a line of text over the game.
    Note(String, String),
    /// Ends a test of what the recorder costs.
    CancelImpact,
    /// Listens for commands for a moment, also without a game, and only says what it hears.
    TryVoice,
    /// Finishes clips that are still waiting, also while a game runs.
    Finish,
    Quit,
}

/// How far a test of the recorder's cost is, and what it has found out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Impact {
    pub stage: Stage,
    pub game: String,
    /// Stretches of time that were measured, and how many there will be.
    pub done: u32,
    pub all: u32,
    /// When it was finished, in seconds since 1970.
    pub when: i64,
    /// Pictures per second with and without the recorder.
    pub with: f32,
    pub without: f32,
    /// The change in percent, and both ends of the range in which it lies with 95% certainty: for
    /// all pictures, and for the slowest hundredth.
    pub average: (f32, f32, f32),
    pub lows: (f32, f32, f32),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Stage {
    /// Until a game has been in front for a while.
    #[default]
    Waiting,
    Running,
    Done,
    Failed(String),
}

/// From the recorder to the window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    Status(Status),
    Saved(Box<ClipInfo>),
    Failed(String),
    Marked,
    CancelImpact,
    /// Something that was said, how sure that is, and whether it counts as a command.
    Heard(String, f32, bool),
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
    /// It is the desktop, and not a game.
    pub desktop: bool,
    /// File name of the game's program.
    pub program: Option<String>,
    /// The number that Windows has given the game, or 0.
    pub process: u32,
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
