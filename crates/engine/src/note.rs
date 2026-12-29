//! A small note that slides in over the game and leaves again. Clicks go through it, it never
//! takes the keyboard, and it exists only while it is visible.

use crate::draw::{Canvas, scale_of};
use settings::Corner;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const WIDTH: f32 = 300.;
const HEIGHT: f32 = 66.;
/// Milliseconds.
const IN: f32 = 200.;
const STAY: f32 = 2400.;
const OUT: f32 = 180.;

pub struct Look {
    /// A letter of Windows' symbol font.
    pub symbol: &'static str,
    pub title: String,
    pub text: String,
    /// 0xRRGGBB
    pub color: u32,
}

pub struct Note {
    window: HWND,
    picture: HBITMAP,
    size: SIZE,
    place: POINT,
    /// Which way it slides in from.
    side: f32,
    since: Instant,
}

impl Note {
    /// Shows a note in a corner of the screen that `over` is on.
    pub fn show(look: &Look, corner: Corner, over: HWND, out_of_sight: bool) -> Option<Self> {
        unsafe {
            let mut area = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(MonitorFromWindow(over, MONITOR_DEFAULTTOPRIMARY), &mut area);
            let scale = scale_of(over);
            let picture = draw(look, scale).to_gdi();
            let size = SIZE {
                cx: (WIDTH * scale) as i32,
                cy: (HEIGHT * scale) as i32,
            };
            let screen = area.rcMonitor;
            let edge = (22. * scale) as i32;
            let left = matches!(corner, Corner::TopLeft | Corner::BottomLeft);
            let top = matches!(corner, Corner::TopLeft | Corner::TopRight);
            let mut place = POINT {
                x: if left {
                    screen.left + edge
                } else {
                    screen.right - edge - size.cx
                },
                y: if top {
                    screen.top + edge
                } else {
                    screen.bottom - edge - size.cy
                },
            };
            if out_of_sight {
                place = POINT {
                    x: -30_000,
                    y: -30_000,
                };
            }
            let style = WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE;
            let window = CreateWindowExW(
                style,
                w!("STATIC"),
                None,
                WS_POPUP,
                place.x,
                place.y,
                size.cx,
                size.cy,
                None,
                None,
                None,
                None,
            )
            .ok()?;
            // Recordings of the whole screen leave it out. Window recordings never see it.
            let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
            let note = Self {
                window,
                picture,
                size,
                place,
                side: if left { -1. } else { 1. },
                since: Instant::now(),
            };
            note.paint(0.);
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            Some(note)
        }
    }

    /// Moves the note along. `None` once it is over, otherwise how many milliseconds nothing will
    /// change.
    pub fn step(&self) -> Option<u32> {
        let now = self.since.elapsed().as_secs_f32() * 1000.;
        if now < IN {
            let left = 1. - now / IN;
            self.paint(1. - left * left * left);
            return Some(10);
        }
        if now < IN + STAY {
            self.paint(1.);
            return Some((IN + STAY - now).ceil() as u32 + 1);
        }
        let leaving = (now - IN - STAY) / OUT;
        if leaving >= 1. {
            return None;
        }
        self.paint(1. - leaving);
        Some(10)
    }

    /// `shown` goes from 0, further out and invisible, to 1.
    fn paint(&self, shown: f32) {
        unsafe {
            let memory = CreateCompatibleDC(None);
            let before = SelectObject(memory, self.picture.into());
            let slide = ((1. - shown) * 26. * self.side) as i32;
            let place = POINT {
                x: self.place.x + slide,
                y: self.place.y,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: (shown.clamp(0., 1.) * 255.) as u8,
                AlphaFormat: AC_SRC_ALPHA as u8,
                ..Default::default()
            };
            let _ = UpdateLayeredWindow(
                self.window,
                None,
                Some(&place),
                Some(&self.size),
                Some(memory),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(memory, before);
            let _ = DeleteDC(memory);
        }
    }
}

impl Drop for Note {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.window);
            let _ = DeleteObject(self.picture.into());
        }
    }
}

fn draw(look: &Look, scale: f32) -> Canvas {
    let canvas = Canvas::new((WIDTH * scale) as i32, (HEIGHT * scale) as i32);
    let s = |v: f32| v * scale;
    canvas.round_box((0., 0., s(WIDTH), s(HEIGHT)), s(14.), 0xff2e_3138);
    canvas.round_box(
        (s(1.), s(1.), s(WIDTH - 2.), s(HEIGHT - 2.)),
        s(13.),
        0xfa14_1519,
    );
    canvas.round_box(
        (s(13.), s(13.), s(40.), s(40.)),
        s(11.),
        0x2600_0000 | look.color,
    );
    canvas.symbol(
        look.symbol,
        s(19.),
        0xff00_0000 | look.color,
        (s(13.), s(13.), s(40.), s(41.)),
    );
    let width = s(WIDTH - 78.);
    if look.text.is_empty() {
        canvas.text(
            &look.title,
            s(14.),
            true,
            0xfff4_f5f7,
            (s(64.), 0., width, s(HEIGHT)),
        );
    } else {
        canvas.text(
            &look.title,
            s(14.),
            true,
            0xfff4_f5f7,
            (s(64.), s(12.), width, s(22.)),
        );
        canvas.text(
            &look.text,
            s(12.),
            false,
            0xffa4_a9b4,
            (s(64.), s(33.), width, s(20.)),
        );
    }
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::Painter;

    /// Leaves pictures in the folder `OUT`, if there is one.
    #[test]
    fn draws_notes() {
        let _painter = Painter::start();
        let look = |symbol, title: &str, text: &str, color| Look {
            symbol,
            title: title.into(),
            text: text.into(),
            color,
        };
        let looks = [
            look(
                "\u{e73e}",
                "Clip saved",
                "30 s of Counter-Strike 2",
                0xff_d21f,
            ),
            look("\u{e7c8}", "Recording", "Ctrl+F9 stops it", 0xff_5257),
            look("\u{e720}", "Microphone is off", "", 0xff_5257),
            look("\u{e722}", "Screenshot saved", "1920×1080", 0xff_d21f),
            look(
                "\u{e783}",
                "Nothing to save yet",
                "A very long text that cannot possibly fit into a note this small",
                0xff_5257,
            ),
        ];
        for (index, look) in looks.iter().enumerate() {
            let picture = draw(look, 2.).pixels();
            assert_eq!(picture.dimensions(), (600, 132));
            let bright = picture
                .pixels()
                .filter(|p| p.0[0] > 200 && p.0[1] > 200)
                .count();
            assert!(bright > 300, "note {index} shows its text");
            if let Some(folder) = std::env::var_os("OUT") {
                picture
                    .save(std::path::Path::new(&folder).join(format!("note-{index}.png")))
                    .unwrap();
            }
        }
    }
}
