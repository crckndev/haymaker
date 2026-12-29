//! The list of matches and clips.

mod model;
mod search;
mod store;

pub use model::{Clip, Game, Marker, Match, Outcome, Track, TrackKind};
pub use search::filter;
pub use store::{Library, NewClip, NewMatch};

pub type Error = rusqlite::Error;
pub type Result<T> = std::result::Result<T, Error>;
