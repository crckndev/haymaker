//! Finds out what happens in a match, without touching the game: Counter-Strike 2 reports it
//! itself, Rainbow Six Siege and Fortnite write replays, and in every other game the sound tells
//! when something is going on.

pub mod cs2;
pub mod fortnite;
pub mod loud;
pub mod places;
mod rules;
pub mod siege;

pub use rules::{Highlight, Rules, highlights};

use link::Outcome;
use serde::{Deserialize, Serialize};

/// One second, in the units of the performance counter that all times here have.
pub const SECOND: i64 = 10_000_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum What {
    Kill {
        headshot: bool,
        weapon: Option<String>,
    },
    /// Down, but not out yet.
    Knock {
        weapon: Option<String>,
    },
    Death,
    /// Best player of the round.
    Mvp,
    Victory,
    Loud,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Happening {
    pub time: i64,
    pub what: What,
}

/// What is known about a match, for the clips from it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MatchInfo {
    pub map: Option<String>,
    /// The own team first.
    pub score: Option<(u32, u32)>,
    pub outcome: Option<Outcome>,
    pub round: Option<u32>,
    /// The place at the end, and how many started.
    pub place: Option<(u32, u32)>,
}

/// What a replay file tells about the one who recorded it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Replay {
    /// The same for all files of a match.
    pub id: String,
    pub info: MatchInfo,
    /// When the file's clock showed 0, by the clock of the PC, in seconds since 1970. It can be
    /// off by some seconds.
    pub zero: f64,
    /// Seconds on the file's clock.
    pub happened: Vec<(f64, What)>,
    /// What the timer on the screen showed, in whole seconds, and when, on the file's clock.
    /// With it, the exact time can be found in the pictures.
    pub timer: Vec<(u32, f64)>,
    pub length: f64,
}

/// Turns "de_dust2" into "Dust II".
pub fn map_name(raw: &str) -> String {
    let raw = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let known = match raw {
        "de_dust2" => "Dust II",
        "cs_office" => "Office",
        "cs_italy" => "Italy",
        "de_boulder" => "Boulder",
        "ar_shoots" => "Shoots",
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    let plain = ["de_", "cs_", "ar_", "dz_", "gd_", "aim_", "awp_", "fy_"]
        .iter()
        .find_map(|start| raw.strip_prefix(start))
        .unwrap_or(raw);
    let words = plain.split(['_', ' ']).filter(|w| !w.is_empty()).map(|w| {
        let mut letters = w.chars();
        letters.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(letters).collect()
        })
    });
    words.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::map_name;

    #[test]
    fn names_maps_the_way_players_do() {
        assert_eq!(map_name("de_dust2"), "Dust II");
        assert_eq!(map_name("de_mirage"), "Mirage");
        assert_eq!(map_name("workshop/3070923343/aim_redline_fp"), "Redline Fp");
        assert_eq!(map_name("cs_agency"), "Agency");
    }
}
