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
            Self::Other(name) => match name.as_str() {
                "Valorant" => "val valo",
                "Overwatch 2" => "ow ow2",
                "Call of Duty" => "cod",
                "Escape from Tarkov" => "eft",
                "Team Fortress 2" => "tf2",
                "Counter-Strike: Global Offensive" => "csgo cs",
                "League of Legends" => "lol",
                "Rocket League" => "rl",
                "Grand Theft Auto V" => "gta gta5 gtav",
                "Red Dead Redemption 2" => "rdr rdr2",
                "Dead by Daylight" => "dbd",
                "World of Warcraft" => "wow",
                "Minecraft" => "mc",
                "Baldur's Gate 3" => "bg3",
                "Path of Exile" => "poe",
                "Path of Exile 2" => "poe poe2",
                "Helldivers 2" => "hd2",
                "Sea of Thieves" => "sot",
                "Final Fantasy XIV" => "ffxiv ff14",
                "The Elder Scrolls Online" => "eso",
                "Cyberpunk 2077" => "cp cp2077",
                "Left 4 Dead 2" => "l4d l4d2",
                _ => "",
            },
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

    /// The other way round. Anything unknown is the name of a game.
    pub fn from_key(key: &str) -> Self {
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

/// Where a clip came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Saved with the clip key.
    #[default]
    Saved,
    /// Found by the program.
    Auto,
    /// Started and stopped by hand.
    Recording,
    /// A whole match.
    Whole,
    Screenshot,
    Imported,
    /// Made with the editor.
    Edited,
}

impl Kind {
    pub const ALL: [Self; 7] = [
        Self::Saved,
        Self::Auto,
        Self::Recording,
        Self::Whole,
        Self::Screenshot,
        Self::Imported,
        Self::Edited,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Saved => "Saved clip",
            Self::Auto => "Auto clip",
            Self::Recording => "Recording",
            Self::Whole => "Whole match",
            Self::Screenshot => "Screenshot",
            Self::Imported => "Imported",
            Self::Edited => "Edit",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Saved => "saved",
            Self::Auto => "auto",
            Self::Recording => "recording",
            Self::Whole => "whole",
            Self::Screenshot => "screenshot",
            Self::Imported => "imported",
            Self::Edited => "edited",
        }
    }

    pub(crate) fn from_key(key: &str) -> Self {
        let mut all = Self::ALL.into_iter();
        all.find(|kind| kind.key() == key).unwrap_or_default()
    }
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
    pub kind: Kind,
    /// Seconds since 1970, in UTC.
    pub created: i64,
    pub fps: u32,
    /// Size of the file.
    pub bytes: u64,
    /// How often it has been watched.
    pub views: u32,
    pub tags: Vec<String>,
}

impl Clip {
    /// How many kills happened in it, and how many of them were headshots.
    pub fn kills(&self) -> (usize, usize) {
        let headshots = self.markers.iter().filter(|m| m.is_headshot()).count();
        let kills = self.markers.iter().filter(|m| m.is_kill()).count();
        (kills, headshots)
    }

    /// A rough guess at how good a clip is, to rank them.
    pub fn score(&self) -> u32 {
        let (kills, headshots) = self.kills();
        let title = self.title.to_lowercase();
        let special = [
            ("ace", 30),
            ("clutch", 25),
            ("final", 25),
            ("knife", 20),
            ("zeus", 18),
        ];
        let has = |wanted: &str| {
            title
                .split(|c: char| !c.is_alphanumeric())
                .any(|w| w == wanted)
        };
        let special = special.iter().filter(|(word, _)| has(word));
        let bonus: u32 = special.map(|(_, points)| points).sum();
        let own = 12 * u32::from(self.favorite) + 2 * self.views.min(5);
        kills as u32 * 10 + headshots as u32 * 4 + bonus + own
    }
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

impl Marker {
    pub fn is_headshot(&self) -> bool {
        self.label.eq_ignore_ascii_case("headshot")
    }

    pub fn is_kill(&self) -> bool {
        let label = self.label.to_lowercase();
        label.contains("kill") || label.contains("elimination") || label.contains("headshot")
    }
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
    /// 1 is unchanged, 2 is twice as loud.
    pub volume: f32,
}

/// Clips the user put together. The first one is the cover.
#[derive(Clone, Debug, PartialEq)]
pub struct Album {
    pub id: i64,
    pub name: String,
    pub created: i64,
    pub clips: Vec<i64>,
}

/// A saved edit. Its content is loaded only when it is opened.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub id: i64,
    pub name: String,
    pub created: i64,
    pub changed: i64,
    pub length_ms: u32,
    pub size: (u32, u32),
}

/// A video file that was made from a clip or an edit.
#[derive(Clone, Debug, PartialEq)]
pub struct Export {
    pub id: i64,
    pub name: String,
    pub file: PathBuf,
    pub created: i64,
    pub length_ms: u32,
    pub bytes: u64,
}
