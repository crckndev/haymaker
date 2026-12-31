use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// A key with the keys held down next to it. Written like "Ctrl+Shift+F9".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Hotkey {
    /// Windows' virtual key code.
    pub key: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
}

/// Keys with names. Letters, digits and F1 to F24 are worked out.
const NAMED: [(u16, &str); 48] = [
    (0x05, "Mouse 4"),
    (0x06, "Mouse 5"),
    (0x04, "Middle mouse"),
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0d, "Enter"),
    (0x13, "Pause"),
    (0x14, "Caps Lock"),
    (0x1b, "Esc"),
    (0x20, "Space"),
    (0x21, "Page Up"),
    (0x22, "Page Down"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2c, "Print Screen"),
    (0x2d, "Insert"),
    (0x2e, "Delete"),
    (0x60, "Num 0"),
    (0x61, "Num 1"),
    (0x62, "Num 2"),
    (0x63, "Num 3"),
    (0x64, "Num 4"),
    (0x65, "Num 5"),
    (0x66, "Num 6"),
    (0x67, "Num 7"),
    (0x68, "Num 8"),
    (0x69, "Num 9"),
    (0x6a, "Num *"),
    (0x6b, "Num Plus"),
    (0x6d, "Num -"),
    (0x6e, "Num ."),
    (0x6f, "Num /"),
    (0x91, "Scroll Lock"),
    (0xba, ";"),
    (0xbb, "="),
    (0xbc, ","),
    (0xbd, "-"),
    (0xbe, "."),
    (0xbf, "/"),
    (0xc0, "`"),
    (0xdb, "["),
    (0xdc, "\\"),
    (0xdd, "]"),
    (0xde, "'"),
];

impl Hotkey {
    pub fn plain(key: u16) -> Self {
        Self {
            key,
            ctrl: false,
            shift: false,
            alt: false,
            win: false,
        }
    }

    pub fn key_name(self) -> String {
        match self.key {
            0x30..=0x39 | 0x41..=0x5a => char::from(self.key as u8).to_string(),
            0x70..=0x87 => format!("F{}", self.key - 0x6f),
            key => NAMED
                .iter()
                .find(|named| named.0 == key)
                .map_or_else(|| format!("Key {key}"), |named| named.1.to_owned()),
        }
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let held = [
            (self.ctrl, "Ctrl+"),
            (self.shift, "Shift+"),
            (self.alt, "Alt+"),
            (self.win, "Win+"),
        ];
        for (_, name) in held.iter().filter(|(on, _)| *on) {
            f.write_str(name)?;
        }
        f.write_str(&self.key_name())
    }
}

impl FromStr for Hotkey {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let mut hotkey = Self::plain(0);
        let mut rest = text.trim();
        while let Some((held, after)) = rest.split_once('+').filter(|(_, after)| !after.is_empty())
        {
            match held.trim().to_ascii_lowercase().as_str() {
                "ctrl" => hotkey.ctrl = true,
                "shift" => hotkey.shift = true,
                "alt" => hotkey.alt = true,
                "win" => hotkey.win = true,
                _ => return Err(format!("unknown key \"{held}\"")),
            }
            rest = after.trim();
        }
        let number = |prefix: &str| rest.strip_prefix(prefix)?.parse::<u16>().ok();
        let named = NAMED
            .iter()
            .find(|named| named.1.eq_ignore_ascii_case(rest));
        hotkey.key = if let Some(named) = named {
            named.0
        } else if let [letter] = rest.as_bytes()
            && letter.is_ascii_alphanumeric()
        {
            u16::from(letter.to_ascii_uppercase())
        } else if let Some(number) = number("F").filter(|n| (1..=24).contains(n)) {
            0x6f + number
        } else if let Some(key) = number("Key ") {
            key
        } else {
            return Err(format!("unknown key \"{rest}\""));
        };
        Ok(hotkey)
    }
}

impl TryFrom<String> for Hotkey {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<Hotkey> for String {
    fn from(hotkey: Hotkey) -> Self {
        hotkey.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        for text in [
            "F9",
            "Ctrl+Shift+F12",
            "Alt+S",
            "Win+Num Plus",
            "Ctrl+-",
            "Mouse 4",
            "7",
            "Key 250",
            "Ctrl+[",
            "'",
        ] {
            let hotkey: Hotkey = text.parse().unwrap();
            assert_eq!(hotkey.to_string(), text);
        }
        assert_eq!("F9".parse::<Hotkey>().unwrap().key, 0x78);
        assert_eq!("ctrl + a".parse::<Hotkey>().unwrap().to_string(), "Ctrl+A");
        for wrong in ["", "F25", "Hyper+A", "Ctrl+"] {
            assert!(wrong.parse::<Hotkey>().is_err(), "{wrong}");
        }
    }
}
