//! Keys that work while a game has the keyboard. Windows tells about them by itself, so nothing
//! listens to what is typed. Mouse buttons and controllers cannot be asked for that way and are
//! looked at a few times a second instead.

use pad::Pads;
use settings::{Buttons, Hotkey, Keys, PadKeys};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Clip,
    Bookmark,
    Record,
    Screenshot,
    MuteMic,
    Panel,
}

pub const ALL: [Action; 6] = [
    Action::Clip,
    Action::Bookmark,
    Action::Record,
    Action::Screenshot,
    Action::MuteMic,
    Action::Panel,
];

impl Action {
    fn key(self, keys: &Keys) -> Option<Hotkey> {
        match self {
            Self::Clip => keys.clip,
            Self::Bookmark => keys.bookmark,
            Self::Record => keys.record,
            Self::Screenshot => keys.screenshot,
            Self::MuteMic => keys.mute_mic,
            Self::Panel => keys.panel,
        }
    }

    fn buttons(self, pad: &PadKeys) -> Option<Buttons> {
        let buttons = match self {
            Self::Clip => pad.clip,
            Self::Bookmark => pad.bookmark,
            Self::Record => pad.record,
            Self::Screenshot => pad.screenshot,
            Self::MuteMic => pad.mute_mic,
            Self::Panel => pad.panel,
        };
        buttons.filter(|buttons| !buttons.is_empty())
    }
}

pub struct KeyWatch {
    window: HWND,
    registered: Vec<i32>,
    /// Buttons to look at, and whether they were down the last time.
    looked_at: Vec<(Action, Hotkey, bool)>,
    /// The same for controllers, which are left alone unless a button is set.
    buttons: Vec<(Action, Buttons, bool)>,
    pads: Option<Pads>,
    clip: Option<Hotkey>,
}

fn is_down(key: u16) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key)) < 0 }
}

fn is_mouse(key: u16) -> bool {
    matches!(key, 1..=6)
}

impl KeyWatch {
    pub fn new(window: HWND, keys: &Keys, pad: &PadKeys) -> Self {
        let buttons = ALL.into_iter().filter_map(|action| {
            // What is held already was not pressed for this.
            Some((action, action.buttons(pad)?, true))
        });
        let buttons: Vec<_> = buttons.collect();
        let mut watch = Self {
            window,
            registered: Vec::new(),
            looked_at: Vec::new(),
            pads: (!buttons.is_empty()).then(Pads::new),
            buttons,
            clip: keys.clip,
        };
        for (index, action) in ALL.into_iter().enumerate() {
            let Some(key) = action.key(keys) else {
                continue;
            };
            let mut with = MOD_NOREPEAT;
            for (on, flag) in [
                (key.ctrl, MOD_CONTROL),
                (key.shift, MOD_SHIFT),
                (key.alt, MOD_ALT),
                (key.win, MOD_WIN),
            ] {
                if on {
                    with |= flag;
                }
            }
            let id = index as i32 + 1;
            let taken = is_mouse(key.key)
                || unsafe { RegisterHotKey(Some(window), id, with, u32::from(key.key)).is_err() };
            // Another program has this key. Looking at it works all the same.
            if taken {
                watch.looked_at.push((action, key, true));
            } else {
                watch.registered.push(id);
            }
        }
        watch
    }

    /// What a message about a key means.
    pub fn action(id: usize) -> Option<Action> {
        ALL.get(id.checked_sub(1)?).copied()
    }

    pub fn has_to_look(&self) -> bool {
        !self.looked_at.is_empty() || self.pads.is_some()
    }

    /// Everything that was pressed since the last look.
    pub fn look(&mut self) -> Vec<Action> {
        let mut pressed = Vec::new();
        for (action, key, before) in &mut self.looked_at {
            let with = |on: bool, code: VIRTUAL_KEY| is_down(code.0) == on;
            let down = is_down(key.key)
                && with(key.ctrl, VK_CONTROL)
                && with(key.shift, VK_SHIFT)
                && with(key.alt, VK_MENU);
            if down && !*before {
                pressed.push(*action);
            }
            *before = down;
        }
        if let Some(pads) = &mut self.pads {
            let held = pads.held();
            for (action, buttons, before) in &mut self.buttons {
                let down = held.iter().any(|held| held.contains(*buttons));
                if down && !*before {
                    pressed.push(*action);
                }
                *before = down;
            }
        }
        pressed
    }

    /// Whether the clip key is still held, or its buttons on a controller.
    pub fn is_held(&self) -> bool {
        self.clip.is_some_and(|key| is_down(key.key))
            || (self.buttons.iter()).any(|(action, _, down)| *action == Action::Clip && *down)
    }
}

impl Drop for KeyWatch {
    fn drop(&mut self) {
        for id in &self.registered {
            let _ = unsafe { UnregisterHotKey(Some(self.window), *id) };
        }
    }
}
