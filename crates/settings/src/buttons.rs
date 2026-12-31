use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Buttons of a controller that are pressed together. Written like "View+RB".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Buttons(pub u16);

/// The bits are those of XInput, which has none for the triggers.
const NAMES: [(u16, &str); 16] = [
    (0x0020, "View"),
    (0x0010, "Menu"),
    (Buttons::LEFT_TRIGGER, "LT"),
    (Buttons::RIGHT_TRIGGER, "RT"),
    (0x0100, "LB"),
    (0x0200, "RB"),
    (0x0040, "Left stick"),
    (0x0080, "Right stick"),
    (0x0001, "Up"),
    (0x0002, "Down"),
    (0x0004, "Left"),
    (0x0008, "Right"),
    (0x1000, "A"),
    (0x2000, "B"),
    (0x4000, "X"),
    (0x8000, "Y"),
];

impl Buttons {
    pub const LEFT_TRIGGER: u16 = 0x0400;
    pub const RIGHT_TRIGGER: u16 = 0x0800;

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether all of the other buttons are among these.
    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl fmt::Display for Buttons {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = NAMES.iter().filter(|(bit, _)| self.0 & bit != 0);
        let names: Vec<_> = names.map(|(_, name)| *name).collect();
        f.write_str(&names.join("+"))
    }
}

impl FromStr for Buttons {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let mut buttons = Self::default();
        for part in text.split('+') {
            let named = NAMES
                .iter()
                .find(|(_, name)| name.eq_ignore_ascii_case(part.trim()));
            buttons.0 |= named.ok_or_else(|| format!("unknown button \"{part}\""))?.0;
        }
        Ok(buttons)
    }
}

impl TryFrom<String> for Buttons {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<Buttons> for String {
    fn from(buttons: Buttons) -> Self {
        buttons.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        for text in ["View+RB", "A", "LT+RT+Left stick"] {
            assert_eq!(text.parse::<Buttons>().unwrap().to_string(), text);
        }
        for wrong in ["", "View+", "Z"] {
            assert!(wrong.parse::<Buttons>().is_err(), "{wrong}");
        }
    }

    #[test]
    fn more_buttons_may_be_held() {
        let held: Buttons = "View+RB+A".parse().unwrap();
        assert!(held.contains("View+RB".parse().unwrap()));
        assert!(!held.contains("View+LB".parse().unwrap()));
    }
}
