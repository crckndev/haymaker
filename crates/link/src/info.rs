//! Everything known about a clip. It is stored next to the video, so that a library can be put
//! together again from the files alone.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// How a clip came to be.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Saved,
    Auto,
    Recording,
    Whole,
    Screenshot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Won,
    Lost,
    Draw,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    #[default]
    Mix,
    Game,
    Voice,
    Mic,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackInfo {
    pub kind: TrackKind,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MarkInfo {
    pub at_ms: u32,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipInfo {
    /// Relative to the library's folder.
    pub file: PathBuf,
    pub kind: Kind,
    /// Short name of the game: "cs2", "siege", "fortnite", or its full name.
    pub game: String,
    pub title: String,
    pub detail: Option<String>,
    pub weapon: Option<String>,
    pub map: Option<String>,
    pub outcome: Option<Outcome>,
    pub score: Option<(u32, u32)>,
    /// Clips with the same session belong to the same match.
    pub session: String,
    /// Seconds since 1970, in UTC.
    pub session_started: i64,
    pub created: i64,
    pub length_ms: u32,
    pub size: (u32, u32),
    pub fps: u32,
    pub markers: Vec<MarkInfo>,
    /// In the order in which they are in the file.
    pub tracks: Vec<TrackInfo>,
}

impl ClipInfo {
    /// Where the description of a clip is.
    pub fn beside(video: &Path) -> PathBuf {
        video.with_extension("json")
    }

    pub fn load(video: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(Self::beside(video)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save(&self, video: &Path) -> std::io::Result<()> {
        std::fs::write(Self::beside(video), serde_json::to_string_pretty(self)?)
    }
}
