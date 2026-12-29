use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Won,
    Lost,
    Draw,
}

/// A game the recorder knows by name, or any other program that was recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Game {
    CounterStrike2,
    RainbowSixSiege,
    Fortnite,
    Other(String),
}

impl Game {
    pub fn name(&self) -> &str {
        match self {
            Self::CounterStrike2 => "Counter-Strike 2",
            Self::RainbowSixSiege => "Rainbow Six Siege",
            Self::Fortnite => "Fortnite",
            Self::Other(name) => name,
        }
    }

    /// What people type when they look for it.
    pub(crate) fn nicknames(&self) -> &str {
        match self {
            Self::CounterStrike2 => "cs2 cs csgo counterstrike",
            Self::RainbowSixSiege => "r6 r6s siege",
            Self::Fortnite => "fort fn",
            Self::Other(_) => "",
        }
    }

    pub(crate) fn key(&self) -> &str {
        match self {
            Self::CounterStrike2 => "cs2",
            Self::RainbowSixSiege => "siege",
            Self::Fortnite => "fortnite",
            Self::Other(name) => name,
        }
    }

    pub(crate) fn from_key(key: &str) -> Self {
        match key {
            "cs2" => Self::CounterStrike2,
            "siege" => Self::RainbowSixSiege,
            "fortnite" => Self::Fortnite,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// One match, or one play session for games that don't report matches.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub id: i64,
    pub game: Game,
    pub map: Option<String>,
    pub outcome: Option<Outcome>,
    /// Own score first.
    pub score: Option<(u32, u32)>,
    /// Seconds since 1970, in UTC.
    pub started: i64,
    pub clips: Vec<Clip>,
}

impl Match {
    /// The line above the clips: the map if there is one, else the game.
    pub fn heading(&self) -> &str {
        self.map.as_deref().unwrap_or(self.game.name())
    }

    /// For example "Won 13–9".
    pub fn result(&self) -> Option<String> {
        let word = match self.outcome? {
            Outcome::Won => "Won",
            Outcome::Lost => "Lost",
            Outcome::Draw => "Draw",
        };
        Some(match self.score {
            Some((own, other)) => format!("{word} {own}–{other}"),
            None => word.to_owned(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub id: i64,
    pub title: String,
    /// Where in the match it happened, for example "round 14".
    pub detail: Option<String>,
    pub weapon: Option<String>,
    pub file: PathBuf,
    pub length_ms: u32,
    pub size: (u32, u32),
    pub favorite: bool,
    /// The part the user kept, in milliseconds from the start of the file.
    pub trim: Option<(u32, u32)>,
    pub markers: Vec<Marker>,
    pub tracks: Vec<Track>,
}

impl Clip {
    pub fn kept(&self) -> (u32, u32) {
        self.trim.unwrap_or((0, self.length_ms))
    }

    /// Length of the part that is kept.
    pub fn kept_ms(&self) -> u32 {
        let (from, to) = self.kept();
        to.saturating_sub(from)
    }
}

/// Something that happened during a clip, such as a kill.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub at_ms: u32,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    /// Everything together, for players that only know one track.
    Mix,
    Game,
    Voice,
    Mic,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub kind: TrackKind,
    /// Shown next to its waveform, for example "Discord".
    pub name: String,
    /// Position among the file's audio streams.
    pub stream: u32,
    pub muted: bool,
}
