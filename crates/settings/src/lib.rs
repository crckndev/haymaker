//! Everything the user can change, stored as one readable JSON file. The recorder and the window
//! both use it.

mod buttons;
mod hotkey;

pub use buttons::Buttons;
pub use hotkey::Hotkey;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::{env, fs, io};

/// Used for folders and by Windows until the program has its final name.
pub const APP_NAME: &str = "Haymaker";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub recording: Recording,
    pub sound: Sound,
    pub keys: Keys,
    pub pad: PadKeys,
    pub voice: Voice,
    pub auto_clips: AutoClips,
    pub overlay: Overlay,
    pub storage: Storage,
    pub editor: Editor,
    pub window: Window,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recording {
    /// Keep the last minutes while a game runs, so they can be saved afterwards.
    pub replay: bool,
    /// Also record every match from start to end.
    pub whole_matches: bool,
    /// While no game runs, keep the last minutes of a screen.
    pub desktop: bool,
    /// Which screen, by Windows' name for it. Without one, it is the main screen.
    pub screen: Option<String>,
    pub quality: Quality,
    pub fps: u32,
    /// Megabits per second.
    pub bitrate: u32,
    pub encoder: Encoder,
    /// Length of a clip in seconds, for a tap on the clip key and for holding it down.
    pub clip: u32,
    pub long_clip: u32,
    /// How much is kept to clip from, in seconds.
    pub kept: u32,
    pub keep_in: KeepIn,
    pub cursor: bool,
    /// Programs the user added or changed, by the name of their file.
    pub games: Vec<GameRule>,
}

impl Default for Recording {
    fn default() -> Self {
        Self {
            replay: true,
            whole_matches: false,
            desktop: false,
            screen: None,
            quality: Quality::P1080,
            fps: 60,
            bitrate: 25,
            encoder: Encoder::Auto,
            clip: 30,
            long_clip: 120,
            kept: 300,
            keep_in: KeepIn::Drive,
            cursor: false,
            games: Vec::new(),
        }
    }
}

/// Height of the recorded picture. The width follows from the game's shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    Original,
    P2160,
    P1440,
    P1080,
    P720,
    P480,
}

impl Quality {
    pub const ALL: [Self; 6] = [
        Self::Original,
        Self::P2160,
        Self::P1440,
        Self::P1080,
        Self::P720,
        Self::P480,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Original => "Same as the game",
            Self::P2160 => "4K",
            Self::P1440 => "1440p",
            Self::P1080 => "1080p",
            Self::P720 => "720p",
            Self::P480 => "480p",
        }
    }

    /// `None` keeps the game's own size.
    pub fn height(self) -> Option<u32> {
        match self {
            Self::Original => None,
            Self::P2160 => Some(2160),
            Self::P1440 => Some(1440),
            Self::P1080 => Some(1080),
            Self::P720 => Some(720),
            Self::P480 => Some(480),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Encoder {
    /// The best one this PC has.
    Auto,
    Nvidia,
    /// Whatever video chip Windows finds: AMD, Intel or NVIDIA.
    Windows,
    /// On the processor. Works everywhere, and costs the most.
    Software,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeepIn {
    Drive,
    Memory,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameRule {
    /// File name of the program, such as "cs2.exe".
    pub program: String,
    pub name: String,
    pub record: bool,
    pub quality: Option<Quality>,
    pub fps: Option<u32>,
    pub bitrate: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    pub game: bool,
    pub game_volume: f32,
    pub voice: bool,
    pub voice_volume: f32,
    /// Programs that count as voice chat, by file name.
    pub voice_programs: Vec<String>,
    pub mic: bool,
    pub mic_volume: f32,
    /// Windows' id of the microphone. `None` follows the default one.
    pub mic_device: Option<String>,
    /// Keep each source on a track of its own, so it can be changed afterwards.
    pub separate: bool,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            game: true,
            game_volume: 1.,
            voice: true,
            voice_volume: 1.,
            voice_programs: vec!["Discord.exe".into(), "ts3client_win64.exe".into()],
            mic: true,
            mic_volume: 1.,
            mic_device: None,
            separate: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keys {
    /// A tap saves a clip, holding it down a long one.
    pub clip: Option<Hotkey>,
    pub bookmark: Option<Hotkey>,
    /// Starts and stops a recording without a set length.
    pub record: Option<Hotkey>,
    pub screenshot: Option<Hotkey>,
    pub mute_mic: Option<Hotkey>,
    /// Opens the panel over the game.
    pub panel: Option<Hotkey>,
}

impl Default for Keys {
    fn default() -> Self {
        let key = |text: &str| text.parse().ok();
        Self {
            clip: key("F9"),
            bookmark: key("F10"),
            record: key("Ctrl+F9"),
            screenshot: key("Ctrl+F10"),
            mute_mic: None,
            panel: key("Alt+F9"),
        }
    }
}

/// The same on a controller. Nothing is set at first, because games use every button.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PadKeys {
    pub clip: Option<Buttons>,
    pub bookmark: Option<Buttons>,
    pub record: Option<Buttons>,
    pub screenshot: Option<Buttons>,
    pub mute_mic: Option<Buttons>,
    pub panel: Option<Buttons>,
}

/// Commands that are spoken, such as "Haymaker, clip that".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voice {
    pub on: bool,
    /// The word that a command begins with. Empty is the program's own name.
    pub name: String,
    /// From 0 to 1. More means fewer false alarms, but some commands are not heard.
    pub strict: f32,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            on: false,
            name: String::new(),
            strict: 0.4,
        }
    }
}

impl Voice {
    pub fn called(&self) -> &str {
        let name = self.name.trim();
        if name.is_empty() { APP_NAME } else { name }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoClips {
    pub on: bool,
    /// Seconds kept before the first and after the last thing that happens.
    pub before: u32,
    pub after: u32,
    /// Things closer together than this many seconds become one clip.
    pub join: u32,
    pub cs2: Cs2,
    pub siege: Siege,
    pub fortnite: Fortnite,
    /// In other games: moments when everything gets loud.
    pub loud_moments: bool,
}

impl Default for AutoClips {
    fn default() -> Self {
        Self {
            on: true,
            before: 8,
            after: 5,
            join: 12,
            cs2: Cs2::default(),
            siege: Siege::default(),
            fortnite: Fortnite::default(),
            loud_moments: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cs2 {
    pub on: bool,
    /// Fewest kills in one round that make a clip.
    pub kills: u32,
    pub headshots: bool,
    pub knife: bool,
    pub mvp: bool,
    pub deaths: bool,
    pub deathmatch: bool,
}

impl Default for Cs2 {
    fn default() -> Self {
        Self {
            on: true,
            kills: 2,
            headshots: false,
            knife: true,
            mvp: false,
            deaths: false,
            deathmatch: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Siege {
    pub on: bool,
    pub kills: u32,
    pub headshots: bool,
}

impl Default for Siege {
    fn default() -> Self {
        Self {
            on: true,
            kills: 2,
            headshots: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fortnite {
    pub on: bool,
    pub kills: u32,
    pub knocks: bool,
    pub wins: bool,
}

impl Default for Fortnite {
    fn default() -> Self {
        Self {
            on: true,
            kills: 1,
            knocks: false,
            wins: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlay {
    /// Show a small note over the game when something is saved.
    pub notes: bool,
    pub corner: Corner,
    /// Hold notes about automatic clips back until the round is over.
    pub quiet_in_rounds: bool,
    pub sound: ClipSound,
    pub sound_volume: f32,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            notes: true,
            corner: Corner::TopRight,
            quiet_in_rounds: true,
            sound: ClipSound::Tick,
            sound_volume: 0.5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipSound {
    None,
    Tick,
    Chime,
    Shutter,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Storage {
    /// Where clips go. `None` is the "Clips" folder among the user's videos.
    pub folder: Option<PathBuf>,
    /// Where the last minutes are kept while playing. `None` picks a drive.
    pub buffer: Option<PathBuf>,
    /// Old clips that are not favorites make room when this many gigabytes are full. 0 is no limit.
    pub limit: u32,
    /// Days until something in the trash is gone for good.
    pub trash_days: u32,
}

impl Default for Storage {
    fn default() -> Self {
        Self {
            folder: None,
            buffer: None,
            limit: 100,
            trash_days: 30,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Editor {
    /// New exports look as good as the clips they are made of. The next three only matter
    /// without this.
    pub export_original: bool,
    pub export_height: u32,
    pub export_fps: u32,
    /// Megabits per second.
    pub export_bitrate: u32,
    /// Make copied clips fit into `copy_size` megabytes. Without this nothing is lost.
    pub limit_copies: bool,
    pub copy_size: u32,
    pub snapping: bool,
    /// Preview pictures are drawn at this part of their full size.
    pub preview_scale: f32,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            export_original: true,
            export_height: 1080,
            export_fps: 60,
            export_bitrate: 25,
            limit_copies: false,
            copy_size: 20,
            snapping: true,
            preview_scale: 1.,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    /// Color of main buttons and progress, as 0xRRGGBB.
    pub accent: u32,
    pub animations: bool,
    /// Width of clips in the library.
    pub card_width: f32,
    /// Play a clip in the library when the mouse rests on it.
    pub hover_play: bool,
    pub start_with_windows: bool,
    /// Close the window when a game starts, so it costs nothing while playing.
    pub close_for_games: bool,
    /// Look for new versions on GitHub. `None` until the user was asked.
    pub updates: Option<bool>,
    /// Height of the editor's timeline.
    pub timeline: f32,
    /// The user does not want to be told about connecting Counter-Strike 2 any more.
    pub cs2_hint_seen: bool,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            accent: 0xffd21f,
            animations: true,
            card_width: 280.,
            hover_play: true,
            start_with_windows: false,
            close_for_games: false,
            updates: None,
            timeline: 330.,
            cs2_hint_seen: false,
        }
    }
}

impl Storage {
    /// Where clips go: the chosen folder, or "Clips" among the user's videos.
    pub fn folder(&self) -> PathBuf {
        let home = env::var_os("USERPROFILE").map(PathBuf::from);
        let usual = || home.unwrap_or_default().join("Videos").join("Clips");
        self.folder.clone().unwrap_or_else(usual)
    }
}

impl Settings {
    /// The usual place of the file, for this Windows user only.
    pub fn default_path() -> PathBuf {
        let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
        base.unwrap_or_default()
            .join(APP_NAME)
            .join("settings.json")
    }

    /// Reads the file. A missing file gives the normal settings, and so does a damaged one, which
    /// is kept next to it under another name.
    pub fn load(path: &Path) -> Self {
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|_| {
            let _ = fs::rename(path, path.with_extension("damaged.json"));
            Self::default()
        })
    }

    /// Writes the file in one step, so nobody ever reads half of it.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let half = path.with_extension("new");
        fs::write(&half, text)?;
        fs::rename(half, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comes_back_from_the_file() {
        let folder = env::temp_dir().join(format!("settings-test-{}", std::process::id()));
        let path = folder.join("deeper").join("settings.json");
        assert_eq!(Settings::load(&path), Settings::default());
        let mut settings = Settings::default();
        settings.recording.fps = 120;
        settings.keys.clip = "Ctrl+Shift+S".parse().ok();
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        fs::write(&path, r#"{"recording": {"clip": 45}, "unknown": 1}"#).unwrap();
        assert_eq!(Settings::load(&path).recording.clip, 45);
        assert_eq!(Settings::load(&path).recording.fps, 60);
        fs::write(&path, "{ half").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        assert!(path.with_extension("damaged.json").exists());
        fs::remove_dir_all(folder).unwrap();
    }
}
