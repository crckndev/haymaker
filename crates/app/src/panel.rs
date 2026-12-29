//! The panel that slides over a game: the latest clips, and everything that can be done without
//! leaving the game. It is a small window of its own that ends when it is closed.

use crate::cards::{Options, clip_card};
use crate::controls::{Button, Segments, heading, icon, keycap, nothing};
use crate::overlay::{self, Overlay};
use crate::scroller::Scroller;
use crate::shell::{Close, Open};
use crate::store::{prefs, set_prefs, store};
use crate::{exports, format, pictures, recorder, theme};
use gpui::prelude::*;
use gpui::*;
use link::Request;
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetForegroundWindow, SetForegroundWindow,
};

const WIDTH: f32 = 396.;
/// Space around it, through which the game can be seen.
const MARGIN: f32 = 14.;
const IN: Duration = Duration::from_millis(220);
const OUT: Duration = Duration::from_millis(150);
const NEWEST: usize = 12;
/// Lengths of a clip to choose from, in seconds.
const LENGTHS: [u32; 4] = [15, 30, 60, 120];

pub struct Panel {
    overlay: Entity<Overlay>,
    font: &'static str,
    since: Instant,
    leaving: Option<Instant>,
    /// The game that was in front before.
    game: isize,
    focus: FocusHandle,
}

/// Where the panel goes: on the screen with the game, at its right edge.
pub fn place(cx: &App) -> (isize, WindowOptions) {
    let game = unsafe { GetForegroundWindow() };
    let monitor = unsafe { MonitorFromWindow(game, MONITOR_DEFAULTTOPRIMARY) };
    let displays = cx.displays();
    let own = displays
        .iter()
        .find(|d| u64::from(d.id()) == monitor.0 as u64)
        .cloned()
        .or_else(|| cx.primary_display());
    let bounds = own.as_ref().map(|display| {
        let screen = display.bounds();
        let width = px(WIDTH + 2. * MARGIN);
        let left = screen.origin.x + screen.size.width - width;
        Bounds::new(
            point(left, screen.origin.y),
            size(width, screen.size.height),
        )
    });
    let options = WindowOptions {
        window_bounds: bounds.map(WindowBounds::Windowed),
        display_id: own.map(|display| display.id()),
        titlebar: None,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        inactive_frame_interval: None,
        ..Default::default()
    };
    (game.0 as isize, options)
}

impl Panel {
    pub fn new(game: isize, silent: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let installed = cx.text_system().all_font_names();
        let font = theme::text_font(&installed);
        let overlay = overlay::install(font, cx);
        cx.set_global(crate::viewer::Silent(silent));
        let exports = exports::install(cx);
        cx.observe(&exports, |_, _, cx| cx.notify()).detach();
        cx.observe(&store(cx), |_, _, cx| cx.notify()).detach();
        recorder::connect(cx);
        cx.observe(&recorder::recorder(cx), |_, _, cx| cx.notify())
            .detach();
        // Whoever clicks somewhere else is done here.
        let mut was_active = false;
        cx.observe_window_activation(window, move |panel, window, cx| {
            if window.is_window_active() {
                was_active = true;
            } else if was_active && !exports::is_busy(cx) {
                panel.leave(false, cx);
            }
        })
        .detach();
        let own = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = own.update(cx, |panel, cx| panel.leave(true, cx));
            false
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            overlay,
            font,
            since: Instant::now(),
            leaving: None,
            game,
            focus,
        }
    }

    /// Slides out and ends the program.
    fn leave(&mut self, to_game: bool, cx: &mut Context<Self>) {
        if self.leaving.is_some() {
            return;
        }
        self.leaving = Some(Instant::now());
        if to_game {
            let _ = unsafe { SetForegroundWindow(HWND(self.game as *mut _)) };
        }
        cx.notify();
        let timer = cx.background_executor().timer(OUT);
        cx.spawn(async move |_, cx| {
            timer.await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    fn head(&self, cx: &mut Context<Self>) -> Div {
        let status = recorder::status(cx);
        let (picture, color) = status.look();
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .size(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(11.))
                    .bg(theme::control())
                    .child(icon(picture, 21., color)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(16.))
                            .line_height(px(21.))
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .child(status.text()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::text_muted())
                            .truncate()
                            .child(status.about()),
                    ),
            )
            .child(
                Button::icon_only("close", "x-bold", "Close")
                    .on_click(cx.listener(|panel, _, _, cx| panel.leave(true, cx))),
            )
    }

    fn controls(&self, cx: &mut Context<Self>) -> Div {
        let status = recorder::status(cx);
        let (keys, clip) = (prefs(cx).keys.clone(), prefs(cx).recording.clip);
        let ready = status.is_ready();
        let tile = |id: &'static str,
                    picture: &'static str,
                    color: Hsla,
                    name: &'static str,
                    key: Option<settings::Hotkey>,
                    request: Request| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(name)
                .flex_1()
                .h(px(78.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .rounded(theme::PANEL_CORNER)
                .bg(theme::panel())
                .text_size(px(11.))
                .line_height(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|s| s.bg(theme::control()))
                .active(|s| s.bg(theme::control_hover()))
                .child(icon(picture, 22., color))
                .child(name)
                .when_some(key, |s, key| {
                    s.tooltip(overlay::tip(format!("{name}: {key}")))
                })
                .on_click(move |_, _, cx| recorder::ask(cx, &request))
        };
        let recording = status.is_recording();
        let muted = status.is_muted();
        let paused = status.is_paused();
        let tiles = div()
            .mt(px(10.))
            .flex()
            .gap(px(8.))
            .child(if recording {
                tile(
                    "record",
                    "stop-fill",
                    theme::red(),
                    "Stop",
                    keys.record,
                    Request::StopRecording,
                )
            } else {
                tile(
                    "record",
                    "record-fill",
                    theme::red(),
                    "Record",
                    keys.record,
                    Request::StartRecording,
                )
            })
            .child(tile(
                "screenshot",
                "camera-fill",
                theme::text(),
                "Screenshot",
                keys.screenshot,
                Request::Screenshot,
            ))
            .child(if muted {
                tile(
                    "mic",
                    "microphone-slash-fill",
                    theme::red(),
                    "Mic is off",
                    keys.mute_mic,
                    Request::MuteMic(false),
                )
            } else {
                tile(
                    "mic",
                    "microphone-fill",
                    theme::text(),
                    "Mic is on",
                    keys.mute_mic,
                    Request::MuteMic(true),
                )
            })
            .child(if paused {
                tile(
                    "pause",
                    "play-fill",
                    theme::green(),
                    "Go on",
                    None,
                    Request::Pause(false),
                )
            } else {
                tile(
                    "pause",
                    "pause-fill",
                    theme::text(),
                    "Pause",
                    None,
                    Request::Pause(true),
                )
            });
        let save = div()
            .id("save")
            .role(Role::Button)
            .aria_label("Save clip")
            .h(px(52.))
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(theme::PANEL_CORNER)
            .text_size(px(15.))
            .font_weight(FontWeight::BOLD)
            .map(|s| {
                if ready {
                    s.bg(theme::accent())
                        .text_color(theme::on_accent())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::accent_hover()))
                        .on_click(move |_, _, cx| {
                            recorder::ask(cx, &Request::SaveClip { seconds: clip });
                        })
                } else {
                    s.bg(theme::control()).text_color(theme::text_faint())
                }
            })
            .child(icon(
                "scissors-fill",
                20.,
                if ready {
                    theme::on_accent()
                } else {
                    theme::text_faint()
                },
            ))
            .child(format!("Save the last {}", format::seconds(clip)))
            .child(div().flex_1())
            .children(keys.clip.map(|key| keycap(key.to_string())));
        let current = LENGTHS.iter().position(|seconds| *seconds == clip);
        div()
            .mt(px(16.))
            .child(save)
            .child(
                div().mt(px(8.)).child(
                    Segments::new(
                        "length",
                        LENGTHS.map(|seconds| (format::seconds(seconds), None)),
                        current.unwrap_or(usize::MAX),
                        |index, _, cx| set_prefs(cx, |s| s.recording.clip = LENGTHS[index]),
                    )
                    .wide(),
                ),
            )
            .child(tiles)
    }

    fn clips(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let matches = store(cx).read(cx).matches.clone();
        let mut newest: Vec<_> = matches
            .iter()
            .flat_map(|m| m.clips.iter().map(move |c| (m, c)))
            .collect();
        newest.sort_by_key(|(_, clip)| std::cmp::Reverse((clip.created, clip.id)));
        newest.truncate(NEWEST);
        if newest.is_empty() {
            return nothing("film-strip", "No clips yet", "What you save shows up here.")
                .into_any_element();
        }
        let list: Rc<Vec<i64>> = Rc::new(newest.iter().map(|(_, c)| c.id).collect());
        let cards = newest.iter().map(|(found, clip)| {
            let options = Options {
                list: list.clone(),
                ..Default::default()
            };
            clip_card(found, clip, WIDTH - 40., options, window, cx)
        });
        let cards: Vec<_> = cards.collect();
        let content = div()
            .px(px(20.))
            .pt(px(4.))
            .pb(px(16.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(cards);
        Scroller::new("latest", content).into_any_element()
    }
}

/// Opens the large window, which is a program of its own, and closes this one.
pub fn open_window(open: &Open, window: &mut Window, cx: &mut App) {
    let mut command = Command::new(std::env::current_exe().unwrap_or_default());
    command.args(open.arguments());
    #[cfg(feature = "testing")]
    if crate::testing::is_hidden() {
        println!("would open {:?}", open.arguments());
        return;
    }
    if command.spawn().is_ok() {
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        window.remove_window();
        cx.quit();
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::motion::tick();
        pictures::trim(window, cx);
        let part = match self.leaving {
            Some(since) => 1. - theme::progress(since, OUT),
            None => theme::progress(self.since, IN),
        };
        if part < 1. {
            window.request_animation_frame();
        }
        // It slows down on its way in.
        let away = (1. - part).powi(3) * (WIDTH + 2. * MARGIN);
        let own = recorder::status(cx).waiting();
        let waiting = (own > 0).then(|| {
            div()
                .text_size(px(12.))
                .text_color(theme::text_muted())
                .child(format!(
                    "{} on the way",
                    format::count(own as usize, "clip")
                ))
        });
        let open = |place: &'static str| {
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                open_window(&Open::page(place), window, cx);
            }
        };
        let body = div()
            .absolute()
            .top(px(MARGIN))
            .bottom(px(MARGIN))
            .left(px(MARGIN + away))
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .rounded(px(18.))
            .border_1()
            .border_color(theme::line())
            .bg(theme::back().opacity(0.97))
            .overflow_hidden()
            .child(
                div()
                    .px(px(20.))
                    .pt(px(18.))
                    .child(self.head(cx))
                    .child(self.controls(cx)),
            )
            .child(
                div()
                    .px(px(20.))
                    .pt(px(20.))
                    .pb(px(8.))
                    .flex()
                    .items_center()
                    .child(heading("Latest clips"))
                    .child(div().flex_1())
                    .children(waiting),
            )
            .child(div().flex_1().min_h_0().child(self.clips(window, cx)))
            .child(
                div()
                    .px(px(20.))
                    .py(px(14.))
                    .flex()
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(theme::line())
                    .child(
                        div().flex_1().child(
                            Button::new("library", "Open the library")
                                .icon("film-strip-fill")
                                .wide()
                                .on_click(open("library")),
                        ),
                    )
                    .child(
                        Button::icon_only("settings", "gear-fill", "Settings")
                            .normal()
                            .on_click(open("settings")),
                    ),
            );
        div()
            .id("panel")
            .key_context("Shell")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .text_color(theme::text())
            .font_family(self.font)
            .text_size(px(13.))
            .line_height(px(18.))
            .on_action(cx.listener(|panel, _: &Close, window, cx| {
                if !overlay::close(window, cx) {
                    panel.leave(true, cx);
                }
            }))
            .child(body)
            .child(self.overlay.clone())
    }
}

#[cfg(feature = "testing")]
impl Panel {
    pub fn describe(&self, cx: &App) -> String {
        let clips = store(cx).read(cx).clips().count();
        let status = recorder::status(cx);
        format!(
            "panel, {clips} clips, {}, {}",
            status.text(),
            status.about()
        )
    }
}
