//! Commands by voice: a name, and what to do. The speech recognition is the one that is part of
//! Windows. Nothing that is said leaves the PC, and nothing is stored.

mod recognize;
mod speech;

pub use recognize::{Heard, Recognizer, is_there};
pub use speech::{Cutter, HERTZ, Utterance};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    /// The usual length, or so many seconds.
    Clip(Option<u32>),
    Mark,
    Screenshot,
    Record(bool),
    Mute(bool),
}

/// What can be said after the name.
pub const PHRASES: &[(&str, Command)] = &[
    ("clip that", Command::Clip(None)),
    ("clip it", Command::Clip(None)),
    ("save that", Command::Clip(None)),
    ("clip the last ten seconds", Command::Clip(Some(10))),
    ("clip the last fifteen seconds", Command::Clip(Some(15))),
    ("clip the last thirty seconds", Command::Clip(Some(30))),
    ("clip the last forty five seconds", Command::Clip(Some(45))),
    ("clip the last minute", Command::Clip(Some(60))),
    ("save the last minute", Command::Clip(Some(60))),
    ("clip the last two minutes", Command::Clip(Some(120))),
    ("clip the last three minutes", Command::Clip(Some(180))),
    ("clip the last five minutes", Command::Clip(Some(300))),
    ("mark that", Command::Mark),
    ("mark this", Command::Mark),
    ("bookmark that", Command::Mark),
    ("take a screenshot", Command::Screenshot),
    ("screenshot that", Command::Screenshot),
    ("start recording", Command::Record(true)),
    ("stop recording", Command::Record(false)),
    ("mute me", Command::Mute(true)),
    ("unmute me", Command::Mute(false)),
];

#[cfg(test)]
mod tests {
    use super::PHRASES;

    #[test]
    fn every_phrase_is_there_once_and_can_be_heard() {
        for (at, (phrase, _)) in PHRASES.iter().enumerate() {
            assert!(!PHRASES[..at].iter().any(|p| p.0 == *phrase), "{phrase}");
            // What is heard comes in small letters without signs.
            assert!(
                phrase.chars().all(|c| c.is_ascii_lowercase() || c == ' '),
                "{phrase}"
            );
        }
    }
}
