//! The icon next to the clock, with a menu.

use crate::draw::Canvas;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR};

pub struct Tray {
    window: HWND,
    icon: HICON,
    look: Option<(u32, String)>,
}

pub enum Line<'a> {
    Text(u16, &'a str),
    Ticked(u16, &'a str, bool),
    Gray(&'a str),
    Break,
}

impl Tray {
    /// `message` is what the window gets when the icon is used.
    pub fn new(window: HWND, message: u32) -> Self {
        let data = NOTIFYICONDATAW {
            uFlags: NIF_MESSAGE,
            uCallbackMessage: message,
            ..Self::data(window)
        };
        let _ = unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
        Self {
            window,
            icon: HICON::default(),
            look: None,
        }
    }

    fn data(window: HWND) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            ..Default::default()
        }
    }

    /// The Explorer has started anew and forgotten all icons.
    pub fn add_again(&mut self, message: u32) {
        *self = Self::new(self.window, message);
    }

    /// Color of the dot, as 0xRRGGBB, and what the mouse shows.
    pub fn set(&mut self, color: u32, tip: &str) {
        if self
            .look
            .as_ref()
            .is_some_and(|look| look.0 == color && look.1 == tip)
        {
            return;
        }
        let side = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
        let s = side as f32;
        let canvas = Canvas::new(side, side);
        canvas.round_box((0., 0., s, s), s / 2., 0xff17_181c);
        canvas.round_box(
            (s * 0.07, s * 0.07, s * 0.86, s * 0.86),
            s / 2.,
            0xfff4_f5f7,
        );
        canvas.round_box(
            (s * 0.17, s * 0.17, s * 0.66, s * 0.66),
            s / 2.,
            0xff17_181c,
        );
        canvas.round_box(
            (s * 0.3, s * 0.3, s * 0.4, s * 0.4),
            s / 2.,
            0xff00_0000 | color,
        );
        let icon = canvas.icon();
        let mut data = NOTIFYICONDATAW {
            uFlags: NIF_ICON | NIF_TIP,
            hIcon: icon,
            ..Self::data(self.window)
        };
        for (slot, c) in data.szTip.iter_mut().zip(tip.encode_utf16().take(120)) {
            *slot = c;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
            if !self.icon.is_invalid() {
                let _ = DestroyIcon(self.icon);
            }
        }
        (self.icon, self.look) = (icon, Some((color, tip.to_owned())));
    }

    /// Opens a menu at the mouse and returns the number of what was chosen.
    pub fn menu(&self, lines: &[Line]) -> u16 {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return 0;
            };
            for line in lines {
                let (flags, id, text) = match line {
                    Line::Text(id, text) => (MF_STRING, *id, *text),
                    Line::Ticked(id, text, on) => (
                        if *on {
                            MF_STRING | MF_CHECKED
                        } else {
                            MF_STRING
                        },
                        *id,
                        *text,
                    ),
                    Line::Gray(text) => (MF_STRING | MF_GRAYED, 0, *text),
                    Line::Break => (MF_SEPARATOR, 0, ""),
                };
                let text = HSTRING::from(text);
                let _ = AppendMenuW(menu, flags, usize::from(id), PCWSTR(text.as_ptr()));
            }
            let mut mouse = POINT::default();
            let _ = GetCursorPos(&mut mouse);
            // Without this the menu would stay open when someone clicks elsewhere.
            let _ = SetForegroundWindow(self.window);
            let chosen = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                mouse.x,
                mouse.y,
                None,
                self.window,
                None,
            );
            let _ = DestroyMenu(menu);
            chosen.0 as u16
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &Self::data(self.window));
            if !self.icon.is_invalid() {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}
