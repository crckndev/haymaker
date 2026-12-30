//! Which buttons are held on a controller. Windows has to be asked for them, and only is while
//! a button is set in the settings or being chosen there.

use settings::Buttons;
use std::time::{Duration, Instant};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{s, w};

/// Asking for a controller that is not there takes long, so this is done rarely.
const AGAIN: Duration = Duration::from_secs(3);
/// How far a trigger has to be pulled, out of 255.
const PULLED: u8 = 100;

/// XINPUT_STATE
#[repr(C)]
#[derive(Default)]
struct State {
    packet: u32,
    buttons: u16,
    left: u8,
    right: u8,
    sticks: [i16; 4],
}

type GetState = unsafe extern "system" fn(u32, *mut State) -> u32;

pub struct Pads {
    get: Option<GetState>,
    /// When to ask next for each controller that was not there.
    missing: [Option<Instant>; 4],
}

impl Pads {
    pub fn new() -> Self {
        let get = unsafe {
            LoadLibraryExW(w!("xinput1_4.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                .ok()
                .and_then(|library| GetProcAddress(library, s!("XInputGetState")))
                .map(|get| {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, GetState>(get)
                })
        };
        Self {
            get,
            missing: [None; 4],
        }
    }

    /// The buttons that are held on each connected controller.
    pub fn held(&mut self) -> [Buttons; 4] {
        let mut held = [Buttons::default(); 4];
        let Some(get) = self.get else {
            return held;
        };
        for (index, held) in held.iter_mut().enumerate() {
            if self.missing[index].is_some_and(|next| Instant::now() < next) {
                continue;
            }
            let mut state = State::default();
            if unsafe { get(index as u32, &mut state) } != 0 {
                self.missing[index] = Some(Instant::now() + AGAIN);
                continue;
            }
            self.missing[index] = None;
            held.0 = state.buttons & !(Buttons::LEFT_TRIGGER | Buttons::RIGHT_TRIGGER);
            if state.left > PULLED {
                held.0 |= Buttons::LEFT_TRIGGER;
            }
            if state.right > PULLED {
                held.0 |= Buttons::RIGHT_TRIGGER;
            }
        }
        held
    }
}

impl Default for Pads {
    fn default() -> Self {
        Self::new()
    }
}
