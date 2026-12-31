//! One clip, large: watching, trimming, mixing its sound, and everything known about it.

use crate::controls::{Button, Segments, Select, Slider, badge, icon, pill};
use crate::graphics::{self, Screen};
use crate::home::outcome_color;
use crate::library_page::game_symbol;
use crate::overlay;
use crate::pictures::{self, Kind as Loaded, strip_frame};
use crate::scroller::Scroller;
use crate::shell::{self, Place};
use crate::store::{store, unix_time};
use crate::text_field::{Changed, TextField, boxed};
use crate::theme::{self, between};
use crate::{cards, exports, format, timeline};
use futures::StreamExt;
use gpui::prelude::*;
use gpui::*;
use library::{Clip, Kind, Marker, Track, TrackKind};
use media::{Event, MS, Player, PlayerOptions};
use std::rc::Rc;
use std::time::{Duration, Instant};

actions!(
    viewer,
    [
        PlayPause,
        Earlier,
        Later,
        TenBack,
        SecondBack,
        SecondForward,
        CopyClip,
        PreviousMark,
        NextMark,
        KeepAll,
        SaveAs,
        Louder,
        Quieter,
        Slower,
        Faster,
        Normal,
        ToStart,
        ToEnd,
        FrameBack,
        FrameForward,
        KeepFrom,
        KeepTo,
        Favorite,
        Trash,
        Fullscreen,
        Mute,
        Bookmark,
        Edit,
        Next,
        Previous,
        Loop
    ]
);

pub fn bind_keys(cx: &mut App) {
    let on = Some("Viewer && !TextField");
    cx.bind_keys([
        KeyBinding::new("space", PlayPause, on),
        KeyBinding::new("k", PlayPause, on),
        KeyBinding::new("left", Earlier, on),
        KeyBinding::new("right", Later, on),
        KeyBinding::new("j", TenBack, on),
        KeyBinding::new("shift-left", SecondBack, on),
        KeyBinding::new("shift-right", SecondForward, on),
        KeyBinding::new("ctrl-c", CopyClip, on),
        KeyBinding::new("ctrl-left", PreviousMark, on),
        KeyBinding::new("ctrl-right", NextMark, on),
        KeyBinding::new("x", KeepAll, on),
        KeyBinding::new("ctrl-e", SaveAs, on),
        KeyBinding::new("up", Louder, on),
        KeyBinding::new("down", Quieter, on),
        KeyBinding::new("[", Slower, on),
        KeyBinding::new("]", Faster, on),
        KeyBinding::new("r", Normal, on),
        KeyBinding::new("home", ToStart, on),
        KeyBinding::new("end", ToEnd, on),
        KeyBinding::new(",", FrameBack, on),
        KeyBinding::new(".", FrameForward, on),
        KeyBinding::new("i", KeepFrom, on),
        KeyBinding::new("o", KeepTo, on),
        KeyBinding::new("f", Favorite, on),
        KeyBinding::new("delete", Trash, on),
        KeyBinding::new("f11", Fullscreen, on),
        KeyBinding::new("m", Mute, on),
        KeyBinding::new("b", Bookmark, on),
        KeyBinding::new("e", Edit, on),
        KeyBinding::new("l", Loop, on),
        KeyBinding::new("pageup", Previous, on),
        KeyBinding::new("pagedown", Next, on),
    ]);
}

/// Whether tests asked for no sound at all.
pub struct Silent(pub bool);

impl Global for Silent {}

const PANEL: f32 = 372.;
const CONTROLS: f32 = 52.;
const TICKS: f32 = 24.;
const STRIP: f32 = 54.;
const WAVE: f32 = 26.;
/// Trimming always leaves this much, in milliseconds.
const SHORTEST: u32 = 500;
const RATES: [f32; 7] = [0.25, 0.5, 0.75, 1., 1.25, 1.5, 2.];
/// The place of 1 in there.
const NORMAL: usize = 3;

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    From,
    To,
    Position,
}

pub struct Viewer {
    clip: Clip,
    list: Rc<Vec<i64>>,
    engine: Option<Player>,
    screen: Option<Screen>,
    playing: bool,
    since: Instant,
    /// When the first picture arrived.
    arrived: Option<Instant>,
    paused: Instant,
    /// Where the clip's picture was in the page before.
    from: Option<Bounds<Pixels>>,
    size: (u32, u32),
    wanted: (u32, u32),
    waves: Rc<Vec<Vec<u8>>>,
    drag: Option<Drag>,
    resume: bool,
    /// Where playback is about to be, until the engine gets there.
    going_to: Option<(u32, Instant)>,
    volume: f32,
    muted: bool,
    rate: usize,
    repeat: bool,
    tab: usize,
    title: Entity<TextField>,
    focus: FocusHandle,
    strip: Rc<std::cell::Cell<Bounds<Pixels>>>,
    #[cfg(feature = "testing")]
    whole: bool,
}

/// The tracks to mix: each source on its own, or the finished mix when there is nothing else.
pub fn heard(clip: &Clip) -> Vec<&Track> {
    let single: Vec<_> = clip
        .tracks
        .iter()
        .filter(|t| t.kind != TrackKind::Mix)
        .collect();
    if single.is_empty() {
        clip.tracks.iter().collect()
    } else {
        single
    }
}

pub fn track_look(kind: TrackKind) -> (&'static str, Hsla) {
    match kind {
        TrackKind::Game => ("game-controller-fill", theme::blue()),
        TrackKind::Voice => ("headset-fill", hsla(0.72, 0.85, 0.74, 1.)),
        TrackKind::Mic => ("microphone-fill", theme::green()),
        TrackKind::Mix => ("faders-fill", theme::text()),
    }
}

impl Viewer {
    pub fn open(
        id: i64,
        list: Rc<Vec<i64>>,
        from: Option<Bounds<Pixels>>,
        before: Option<Entity<Self>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        let kept = before.map(|viewer| {
            viewer.update(cx, |viewer, cx| {
                viewer.stop(cx);
                (viewer.volume, viewer.muted, viewer.repeat, viewer.tab)
            })
        });
        store(cx).update(cx, |s, cx| s.count_view(id, cx));
        let clip = store(cx).read(cx).find(id).map(|(_, clip)| clip.clone())?;
        if !clip.file.is_file() {
            overlay::note(
                "warning-circle-fill",
                "The file of this clip is missing",
                cx,
            );
            return None;
        }
        let viewer = cx.new(|cx| {
            let title = cx.new(|cx| {
                let mut field = TextField::new("Title", cx);
                field.set_text(&clip.title, cx);
                field
            });
            cx.subscribe(&title, move |_: &mut Self, field, _: &Changed, cx| {
                let text = field.read(cx).text();
                if !text.trim().is_empty() {
                    store(cx).update(cx, |s, cx| s.set_title(id, text.trim(), cx));
                }
            })
            .detach();
            cx.observe(&store(cx), move |viewer: &mut Self, store, cx| {
                if let Some((_, clip)) = store.read(cx).find(id) {
                    let trim = viewer.clip.trim;
                    viewer.clip = clip.clone();
                    if viewer.drag.is_some() {
                        viewer.clip.trim = trim;
                    }
                }
                cx.notify();
            })
            .detach();
            let (volume, muted, repeat, tab) = kept.unwrap_or((1., false, false, 0));
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let mut viewer = Self {
                waves: Rc::new(media::read_waves(
                    &media::Preview::for_clip(&clip.file).waves,
                )),
                clip,
                list,
                engine: None,
                screen: None,
                playing: false,
                since: Instant::now(),
                arrived: None,
                paused: Instant::now(),
                from,
                size: (0, 0),
                wanted: (0, 0),
                drag: None,
                resume: false,
                going_to: None,
                volume,
                muted,
                rate: NORMAL,
                repeat,
                tab,
                title,
                focus,
                strip: Rc::default(),
                #[cfg(feature = "testing")]
                whole: false,
            };
            viewer.start(window, cx);
            viewer
        });
        Some(viewer)
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clip.kind == Kind::Screenshot {
            return;
        }
        let Some(gpu) = graphics::gpu(cx) else {
            return overlay::note("warning-circle-fill", "The graphics card is not ready", cx);
        };
        self.size = pixels(self.places(window).0, window);
        self.wanted = self.size;
        let (from, to) = self.clip.kept();
        let tracks = heard(&self.clip);
        let options = PlayerOptions {
            file: self.clip.file.clone(),
            tracks: tracks.iter().map(|t| (t.stream, t.muted)).collect(),
            range: (i64::from(from) * MS, i64::from(to) * MS),
            size: self.size,
            silent: cx.global::<Silent>().0,
        };
        let screen = Screen::new();
        let image = screen.image.id;
        let (send, mut events) = futures::channel::mpsc::unbounded();
        let engine = Player::open(&gpu, options, move |event| {
            let problem = match event {
                Event::Picture(texture) => Screen::show(image, texture),
                Event::Failed(error) => Some(error.to_string()),
            };
            let _ = send.unbounded_send(problem);
        });
        for (index, track) in tracks.iter().enumerate() {
            engine.set_volume(index, track.volume);
        }
        engine.set_master(if self.muted { 0. } else { self.volume });
        engine.set_repeat(self.repeat);
        engine.play();
        self.playing = true;
        (self.engine, self.screen) = (Some(engine), Some(screen));
        cx.spawn(async move |viewer, cx| {
            while let Some(problem) = events.next().await {
                let told = viewer.update(cx, |viewer, cx| viewer.picture_arrived(problem, cx));
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn stop(&mut self, cx: &mut App) {
        if let Some((engine, screen)) = self.engine.take().zip(self.screen.take()) {
            engine.pause();
            screen.close(engine, cx);
        }
    }

    fn picture_arrived(&mut self, problem: Option<String>, cx: &mut Context<Self>) {
        if let Some(problem) = problem {
            let text = format!("This clip cannot be played: {problem}");
            return overlay::note("warning-circle-fill", text, cx);
        }
        self.arrived.get_or_insert_with(Instant::now);
        let end = i64::from(self.clip.kept().1) * MS;
        if let Some(engine) = &self.engine
            && self.playing
            && !engine.is_playing()
            && engine.position() >= end
        {
            (self.playing, self.paused) = (false, Instant::now());
        }
        cx.notify();
    }

    /// Where playback is, in milliseconds from the start of the file.
    fn position(&self) -> u32 {
        let there = self
            .engine
            .as_ref()
            .map_or(0, |e| (e.position() / MS).max(0) as u32);
        match self.going_to {
            Some((to, since)) if since.elapsed() < Duration::from_millis(400) => {
                let arrived = there.abs_diff(to) < 60 && self.drag.is_none();
                if arrived { there } else { to }
            }
            _ => there,
        }
    }

    fn go_to(&mut self, to: i64, cx: &mut Context<Self>) {
        let (from, end) = self.clip.kept();
        let to = to.clamp(i64::from(from), i64::from(end)) as u32;
        self.going_to = Some((to, Instant::now()));
        if let Some(engine) = &self.engine {
            engine.seek(i64::from(to) * MS);
        }
        cx.notify();
    }

    fn set_playing(&mut self, playing: bool, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else {
            return;
        };
        if playing {
            engine.play();
        } else {
            engine.pause();
            self.paused = Instant::now();
        }
        self.playing = playing;
        cx.notify();
    }

    fn set_loudness(&mut self, volume: f32, muted: bool, cx: &mut Context<Self>) {
        (self.volume, self.muted) = (volume, muted);
        if let Some(engine) = &self.engine {
            engine.set_master(if muted { 0. } else { volume });
        }
        cx.notify();
    }

    /// Starts from silence when the sound is off.
    fn change_volume(&mut self, by: f32, cx: &mut Context<Self>) {
        let now = if self.muted { 0. } else { self.volume };
        let volume = (now + by).clamp(0., 1.);
        self.set_loudness(volume, volume == 0., cx);
    }

    /// Goes to the next or the previous kill or bookmark.
    fn jump_to_mark(&mut self, forward: bool, cx: &mut Context<Self>) {
        let now = self.position();
        let marks = self.clip.markers.iter().map(|marker| marker.at_ms);
        let to = if forward {
            marks.filter(|&at| at > now + 50).min()
        } else {
            // While it plays, the mark just passed is not the one that is meant.
            marks.filter(|&at| at + 700 < now).max()
        };
        if let Some(to) = to {
            self.go_to(i64::from(to), cx);
        }
    }

    /// Takes back every cut at the start and the end.
    fn keep_all(&mut self, cx: &mut Context<Self>) {
        self.clip.trim = None;
        if let Some(engine) = &self.engine {
            engine.set_range(0, i64::from(self.clip.length_ms) * MS);
        }
        self.keep_trim(cx);
        cx.notify();
    }

    fn set_rate(&mut self, index: usize, cx: &mut Context<Self>) {
        self.rate = index.min(RATES.len() - 1);
        if let Some(engine) = &self.engine {
            engine.set_rate(RATES[self.rate]);
        }
        cx.notify();
    }

    /// Opens the next or previous clip of the list this one was opened from.
    fn turn(&mut self, by: i32, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.list.iter().position(|&id| id == self.clip.id);
        let next = here.and_then(|n| self.list.get((n as i32 + by) as usize));
        if let Some(&next) = next {
            shell::open_clip(next, self.list.clone(), None, window, cx);
        }
    }

    fn is_whole(&self, window: &Window) -> bool {
        #[cfg(feature = "testing")]
        if self.whole {
            return true;
        }
        window.is_fullscreen()
    }

    fn toggle_whole(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A test window that is out of sight would jump onto a monitor.
        #[cfg(feature = "testing")]
        if crate::testing::is_out_of_sight(window) {
            self.whole = !self.whole;
            return cx.notify();
        }
        window.toggle_fullscreen();
        cx.notify();
    }

    /// Where the video and the column below it are, inside of the page.
    fn places(&self, window: &Window) -> (Bounds<Pixels>, f32, f32) {
        let view = window.viewport_size();
        let (width, height) = (f32::from(view.width), f32::from(view.height));
        let aspect = self.clip.size.0.max(1) as f32 / self.clip.size.1.max(1) as f32;
        let fit = |x: f32, y: f32, w: f32, h: f32| {
            let real = w.min(h * aspect).max(1.);
            let tall = (real / aspect).round();
            let origin = point(
                px(x + ((w - real) / 2.).round()),
                px(y + ((h - tall) / 2.).round()),
            );
            Bounds::new(origin, size(px(real.round()), px(tall)))
        };
        if self.is_whole(window) {
            return (fit(0., 0., width, height), 0., width);
        }
        let still = self.clip.kind == Kind::Screenshot;
        let below = if still {
            24.
        } else {
            CONTROLS + TICKS + STRIP + WAVE + 34.
        };
        let room = width - theme::RAIL - PANEL - 2. * theme::GUTTER;
        let tall = height - theme::TOP_BAR - 20. - below;
        (fit(theme::GUTTER, 20., room, tall), theme::GUTTER, room)
    }

    /// Has the engine make pictures of exactly the size they are shown at, once that settles.
    fn sharpen(&mut self, wanted: (u32, u32), cx: &mut Context<Self>) {
        if self.wanted == wanted {
            return;
        }
        self.wanted = wanted;
        let timer = cx.background_executor().timer(Duration::from_millis(150));
        cx.spawn(async move |viewer, cx| {
            timer.await;
            let _ = viewer.update(cx, |viewer, _| {
                if viewer.wanted == wanted && viewer.size != wanted {
                    viewer.size = wanted;
                    if let Some(engine) = &viewer.engine {
                        engine.resize(wanted.0, wanted.1);
                    }
                }
            });
        })
        .detach();
    }

    fn video(
        &mut self,
        place: Bounds<Pixels>,
        whole: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let growth = theme::progress(self.since, theme::GROW);
        let offset = point(px(theme::RAIL), px(theme::TOP_BAR));
        let area = match self.from.filter(|_| growth < 1. && !whole) {
            Some(from) => {
                let from = from - offset;
                let part = |a: Pixels, b: Pixels| px(between(a.into(), b.into(), growth));
                Bounds::new(
                    point(
                        part(from.left(), place.left()),
                        part(from.top(), place.top()),
                    ),
                    size(
                        part(from.size.width, place.size.width),
                        part(from.size.height, place.size.height),
                    ),
                )
            }
            None => place,
        };
        let shown = self
            .arrived
            .map_or(0., |since| theme::progress(since, theme::FADE));
        let paused = !self.playing && self.arrived.is_some() && self.drag.is_none() && !self.resume;
        let sign = if paused {
            theme::progress(self.paused, theme::FADE)
        } else {
            0.
        };
        if growth < 1. || (shown > 0. && shown < 1.) || (sign > 0. && sign < 1.) {
            window.request_animation_frame();
        }
        let corner = if whole { px(0.) } else { theme::PANEL_CORNER };
        let poster = cards::poster(&self.clip);
        let flat = (f32::from(area.size.width), f32::from(area.size.height));
        let still = self.clip.kind == Kind::Screenshot;
        let cover = (shown < 1. || still)
            .then(|| pictures::cover(Loaded::Whole, &poster, corner, flat, window, cx).absolute());
        let film = self.screen.as_ref().map(|screen| {
            div()
                .absolute()
                .size_full()
                .opacity(shown)
                .child(pictures::paint(screen.image.clone(), 0, corner))
        });
        let sign = (sign > 0. && !still).then(|| {
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .opacity(sign)
                .child(
                    div()
                        .size(px(68.))
                        .rounded_full()
                        .bg(theme::shade())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("play-fill", 30., white())),
                )
        });
        let here = self.list.iter().position(|&id| id == self.clip.id);
        let turn = |name: &'static str, by: i32, picture: &'static str, left: bool| {
            let there = here.is_some_and(|n| self.list.get((n as i32 + by) as usize).is_some());
            there.then(|| {
                div()
                    .id(name)
                    .absolute()
                    .top(relative(0.5))
                    .mt(px(-22.))
                    .map(|s| {
                        if left {
                            s.left(px(14.))
                        } else {
                            s.right(px(14.))
                        }
                    })
                    .size(px(44.))
                    .rounded_full()
                    .bg(theme::shade())
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .opacity(0.)
                    .group_hover("film", |s| s.opacity(1.))
                    .hover(|s| s.bg(black()))
                    .child(icon(picture, 20., white()))
                    .tooltip(overlay::tip(name))
                    .on_click(cx.listener(move |viewer, _, window, cx| {
                        cx.stop_propagation();
                        viewer.turn(by, window, cx);
                    }))
            })
        };
        let turns = (!whole).then(|| {
            [
                turn("Previous clip", -1, "caret-left-bold", true),
                turn("Next clip", 1, "caret-right-bold", false),
            ]
        });
        div()
            .id("film")
            .group("film")
            .absolute()
            .left(area.left())
            .top(area.top())
            .w(area.size.width)
            .h(area.size.height)
            .children(cover)
            .children(film)
            .children(sign)
            .children(turns.into_iter().flatten().flatten())
            .on_click(cx.listener(|viewer, event: &ClickEvent, window, cx| {
                // The second click of a double-click in the library lands here.
                if viewer.since.elapsed() < Duration::from_millis(500) {
                    return;
                }
                window.focus(&viewer.focus, cx);
                viewer.set_playing(!viewer.playing, cx);
                if event.click_count() == 2 {
                    viewer.toggle_whole(window, cx);
                }
            }))
    }

    fn controls(&self, cx: &mut Context<Self>) -> Div {
        let (from, _) = self.clip.kept();
        let position = self.position().saturating_sub(from);
        let act = |name: &'static str, picture: &'static str, tip: &'static str| {
            Button::icon_only(name, picture, tip)
        };
        let viewer = cx.entity();
        let rates = cx.entity();
        let loud = if self.muted || self.volume == 0. {
            "speaker-slash-fill"
        } else if self.volume < 0.5 {
            "speaker-low-fill"
        } else {
            "speaker-high-fill"
        };
        let volume = if self.muted { 0. } else { self.volume };
        div()
            .h(px(CONTROLS))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                act(
                    "play",
                    if self.playing {
                        "pause-fill"
                    } else {
                        "play-fill"
                    },
                    "Play or pause (Space)",
                )
                .on_click(cx.listener(|v, _, _, cx| v.set_playing(!v.playing, cx))),
            )
            .child(
                act("earlier", "rewind-fill", "5 seconds back (Left)").on_click(
                    cx.listener(|v, _, _, cx| v.go_to(i64::from(v.position()) - 5000, cx)),
                ),
            )
            .child(
                act("later", "fast-forward-fill", "5 seconds on (Right)").on_click(
                    cx.listener(|v, _, _, cx| v.go_to(i64::from(v.position()) + 5000, cx)),
                ),
            )
            .child(
                act("frame back", "caret-left-bold", "One picture back (,)")
                    .on_click(cx.listener(|v, _, _, cx| v.frame(-1, cx))),
            )
            .child(
                act("frame on", "caret-right-bold", "One picture on (.)")
                    .on_click(cx.listener(|v, _, _, cx| v.frame(1, cx))),
            )
            .child(
                div()
                    .mx(px(10.))
                    .flex()
                    .gap(px(5.))
                    .font_features(theme::steady_digits())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format::precise(position))
                    .child(div().text_color(theme::text_faint()).child("/"))
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .child(format::precise(self.clip.kept_ms())),
                    ),
            )
            .child(
                act("mute", loud, "Mute (M)")
                    .on_click(cx.listener(|v, _, _, cx| v.set_loudness(v.volume, !v.muted, cx))),
            )
            .child(div().w(px(92.)).child(Slider::new(
                "volume",
                volume,
                0. ..=1.,
                move |volume, _, _, cx| {
                    viewer.update(cx, |v, cx| v.set_loudness(volume, volume == 0., cx));
                },
            )))
            .child(div().flex_1())
            .child(
                Select::new(
                    "rate",
                    RATES.map(|rate| format!("{rate}×")),
                    Some(self.rate),
                    move |index, _, cx| {
                        rates.update(cx, |v, cx| v.set_rate(index, cx));
                    },
                )
                .icon("gauge-bold")
                .small(),
            )
            .child(
                act("loop", "repeat-bold", "Play in a loop (L)")
                    .on(self.repeat)
                    .on_click(cx.listener(|v, _, _, cx| v.toggle_loop(cx))),
            )
            .child(
                act("bookmark", "bookmark-simple-bold", "Mark this moment (B)")
                    .on_click(cx.listener(|v, _, _, cx| v.bookmark(cx))),
            )
            .child(
                act("whole", "corners-out-bold", "Fullscreen (F11)")
                    .on_click(cx.listener(|v, _, window, cx| v.toggle_whole(window, cx))),
            )
    }

    fn toggle_loop(&mut self, cx: &mut Context<Self>) {
        self.repeat = !self.repeat;
        if let Some(engine) = &self.engine {
            engine.set_repeat(self.repeat);
        }
        cx.notify();
    }

    fn frame(&mut self, by: i64, cx: &mut Context<Self>) {
        self.set_playing(false, cx);
        let fps = i64::from(self.clip.fps.max(1));
        let now = (i64::from(self.position()) * fps + 500) / 1000;
        self.go_to(((now + by) * 1000 + fps - 1) / fps, cx);
    }

    fn bookmark(&mut self, cx: &mut Context<Self>) {
        let marker = Marker {
            at_ms: self.position(),
            label: "Bookmark".into(),
        };
        let id = self.clip.id;
        store(cx).update(cx, |s, cx| s.add_marker(id, marker, cx));
        overlay::note("bookmark-simple-fill", "Moment marked", cx);
    }

    fn timeline(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const GRIP: f32 = 12.;
        let clip = &self.clip;
        let length = clip.length_ms.max(1) as f32;
        let x = move |ms: u32| ms as f32 / length * width;
        let (from, to) = clip.kept();
        let position = self.position().clamp(from, to);

        let ticks = clip.markers.iter().enumerate().map(|(index, marker)| {
            let at = marker.at_ms;
            let (picture, color) = if marker.is_headshot() {
                ("crosshair-fill", theme::accent())
            } else if marker.is_kill() {
                ("skull-fill", theme::text())
            } else {
                ("bookmark-simple-fill", theme::blue())
            };
            let inside = (from..=to).contains(&at);
            div()
                .id(("tick", index))
                .absolute()
                .left(px(x(at) - 11.))
                .size(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .when(!inside, |s| s.opacity(0.35))
                .hover(|s| s.bg(theme::control_hover()))
                .child(icon(picture, 15., color))
                .tooltip(overlay::tip(format!(
                    "{}, {}",
                    marker.label,
                    format::length(at)
                )))
                // A moment before it happens.
                .on_click(cx.listener(move |v, _, _, cx| v.go_to(i64::from(at) - 1200, cx)))
        });
        let ticks: Vec<_> = ticks.collect();

        // The scrub strip has enough pictures for a film along the whole clip.
        let file = media::Preview::for_clip(&clip.file).strip;
        let strip = pictures::get(Loaded::Strip, &file, (1, 1), window.current_view(), cx);
        let count = (width / 84.).ceil().max(1.);
        let film = canvas(
            |_, _, _| (),
            move |area, _, window, _| {
                let Some(strip) = strip else {
                    return;
                };
                let wide = area.size.width / count;
                window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                    for n in 0..count as usize {
                        let left = area.left() + wide * n as f32;
                        let cell =
                            Bounds::new(point(left, area.top()), size(wide, area.size.height));
                        // Keeps the shape of the pictures and cuts off what does not fit.
                        let tall = wide.max(area.size.height * (16. / 9.));
                        let full = size(tall, tall * (9. / 16.));
                        let whole = Bounds::centered_at(cell.center(), full);
                        let frame = strip_frame((n as f32 + 0.5) / count);
                        let image = strip.image.clone();
                        let _ = window.paint_image(
                            cell,
                            whole,
                            Corners::default(),
                            image,
                            frame,
                            false,
                        );
                    }
                });
            },
        )
        .size_full();
        let dark = |left: f32, wide: f32| {
            div()
                .absolute()
                .left(px(left))
                .top_0()
                .w(px(wide.max(0.)))
                .h_full()
                .bg(theme::page().opacity(0.72))
        };
        let handle = |at: f32, picture: &'static str| {
            div()
                .absolute()
                .left(px(at - 7.))
                .top(px(-3.))
                .w(px(14.))
                .h(px(STRIP + 6.))
                .rounded(px(5.))
                .bg(theme::accent())
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::ResizeLeftRight)
                .child(icon(picture, 10., theme::on_accent()))
        };
        let edge = |top: f32| {
            div()
                .absolute()
                .left(px(x(from)))
                .top(px(top))
                .w(px(x(to) - x(from)))
                .h(px(3.))
                .bg(theme::accent())
        };
        let wave = heard(clip)
            .first()
            .and_then(|track| self.waves.get(track.stream as usize).cloned())
            .unwrap_or_default();
        let kept = (x(from), x(to));
        let measure = self.strip.clone();
        div()
            .child(div().relative().h(px(TICKS)).children(ticks))
            .child(
                div()
                    .id("strip")
                    .relative()
                    .mx(px(-GRIP))
                    .px(px(GRIP))
                    .cursor_pointer()
                    .child(
                        div()
                            .relative()
                            .h(px(STRIP))
                            .bg(theme::panel())
                            .child(film)
                            .child(
                                canvas(move |area, _, _| measure.set(area), |_, _, _, _| ())
                                    .absolute()
                                    .inset_0(),
                            )
                            .child(dark(0., x(from)))
                            .child(dark(x(to), width - x(to)))
                            .child(edge(-3.))
                            .child(edge(STRIP))
                            .child(
                                div()
                                    .absolute()
                                    .left(px(x(position) - 1.5))
                                    .top(px(-6.))
                                    .w(px(3.))
                                    .h(px(STRIP + WAVE + 14.))
                                    .rounded(px(2.))
                                    .bg(white())
                                    .shadow(theme::shadow()),
                            )
                            .child(handle(x(from), "caret-left-bold"))
                            .child(handle(x(to), "caret-right-bold")),
                    )
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |area, _, window, _| {
                                timeline::paint(area, &wave, theme::wave_kept(), kept, window);
                            },
                        )
                        .mt(px(8.))
                        .w_full()
                        .h(px(WAVE)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, event: &MouseDownEvent, window, cx| {
                            v.start_drag(event.position, window, cx);
                        }),
                    )
                    // A tap can be over before the next frame starts to follow the mouse.
                    .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, cx| v.end_drag(cx))),
            )
            .children(self.drag.map(|_| {
                let (moved, ended) = (cx.entity(), cx.entity());
                follow_mouse(
                    move |at, _, cx| moved.update(cx, |v, cx| v.drag_to(at, cx)),
                    move |_, cx| ended.update(cx, |v, cx| v.end_drag(cx)),
                )
            }))
    }

    fn time_at(&self, at: Point<Pixels>) -> u32 {
        let area = self.strip.get();
        let across = f32::from(at.x - area.left()) / f32::from(area.size.width).max(1.);
        (across.clamp(0., 1.) * self.clip.length_ms as f32).round() as u32
    }

    fn start_drag(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let time = self.time_at(at);
        let width = f32::from(self.strip.get().size.width).max(1.);
        let near = (11. / width * self.clip.length_ms as f32) as u32;
        let (from, to) = self.clip.kept();
        let drag = if time.abs_diff(to) <= near {
            Drag::To
        } else if time.abs_diff(from) <= near {
            Drag::From
        } else {
            Drag::Position
        };
        self.resume = self.playing;
        self.set_playing(false, cx);
        self.drag = Some(drag);
        if drag == Drag::Position {
            self.go_to(i64::from(time), cx);
        }
    }

    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let time = self.time_at(at);
        match self.drag {
            Some(Drag::Position) => self.go_to(i64::from(time), cx),
            Some(Drag::From) => self.set_trim(true, time, cx),
            Some(Drag::To) => self.set_trim(false, time, cx),
            None => {}
        }
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        let resume = std::mem::take(&mut self.resume);
        if drag != Drag::Position {
            // A new start is played from the start, everything else from where it was.
            let position = self.engine.as_ref().map_or(0, |e| e.position() / MS);
            let start = i64::from(self.clip.kept().0);
            self.go_to(if drag == Drag::From { start } else { position }, cx);
            self.keep_trim(cx);
        }
        if resume {
            self.set_playing(true, cx);
        }
        cx.notify();
    }

    /// Moves one end of the part to keep, and shows the picture there. `keep_trim` stores it.
    fn set_trim(&mut self, start: bool, time: u32, cx: &mut Context<Self>) {
        let length = self.clip.length_ms;
        let (mut from, mut to) = self.clip.kept();
        if start {
            from = time.min(to.saturating_sub(SHORTEST));
        } else {
            to = time.max(from + SHORTEST).min(length);
        }
        self.clip.trim = (from > 0 || to < length).then_some((from, to));
        let time = |ms: u32| i64::from(ms) * MS;
        if let Some(engine) = &self.engine {
            engine.set_range(time(from), time(to));
            engine.peek(time(if start { from } else { to }));
        }
        cx.notify();
    }

    fn keep_trim(&mut self, cx: &mut Context<Self>) {
        let (id, trim) = (self.clip.id, self.clip.trim);
        store(cx).update(cx, |s, cx| s.set_trim(id, trim, cx));
    }

    fn keep_here(&mut self, start: bool, cx: &mut Context<Self>) {
        let position = self.position();
        self.set_playing(false, cx);
        self.set_trim(start, position, cx);
        self.keep_trim(cx);
    }

    fn details(&self, cx: &mut Context<Self>) -> Div {
        let clip = &self.clip;
        let id = clip.id;
        let entity = store(cx);
        let store_now = entity.read(cx);
        let found = store_now.find(id).map(|(found, _)| found.clone());
        let label = |text: &'static str| {
            div()
                .mt(px(20.))
                .mb(px(8.))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_muted())
                .child(text)
        };
        let chip = |id: ElementId, picture: &'static str, text: String| {
            div()
                .id(id)
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded_full()
                .bg(theme::control())
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|s| s.bg(theme::control_hover()))
                .child(icon(picture, 13., theme::text_muted()))
                .child(text)
        };
        let tags = clip.tags.iter().enumerate().map(|(index, tag)| {
            let own = tag.clone();
            chip(("tag", index).into(), "x-bold", format!("#{tag}")).on_click(move |_, _, cx| {
                store(cx).update(cx, |s, cx| s.set_tag(&[id], &own, false, cx));
            })
        });
        let tags: Vec<_> = tags.collect();
        let albums = store_now
            .albums
            .iter()
            .filter(|a| a.clips.contains(&id))
            .map(|album| {
                let open = album.id;
                chip(
                    ("in album", open as u64).into(),
                    "folder-fill",
                    album.name.clone(),
                )
                .on_click(move |_, window, cx| shell::go(Place::Album(open), window, cx))
            });
        let albums: Vec<_> = albums.collect();
        let fact = |picture: &'static str, name: &'static str, value: String| {
            div()
                .h(px(30.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(icon(picture, 16., theme::text_faint()))
                .child(div().w(px(86.)).text_color(theme::text_muted()).child(name))
                .child(div().flex_1().truncate().child(value))
        };
        let (kills, heads) = clip.kills();
        let facts = [
            found
                .as_ref()
                .map(|m| fact(game_symbol(&m.game), "Game", m.game.name().into())),
            found
                .as_ref()
                .and_then(|m| Some(fact("map-trifold-fill", "Map", m.map.clone()?))),
            clip.detail.clone().map(|d| fact("flag-fill", "Moment", d)),
            clip.weapon
                .clone()
                .map(|w| fact("crosshair-fill", "Weapon", w)),
            (kills > 0).then(|| fact("skull-fill", "Kills", format!("{kills}, {heads} headshots"))),
            Some(fact("monitor-fill", "Picture", {
                format!("{}×{}, {} FPS", clip.size.0, clip.size.1, clip.fps)
            })),
            Some(fact("hard-drive-fill", "File", format::bytes(clip.bytes))),
            Some(fact(
                "eye-fill",
                "Watched",
                format::count(clip.views as usize, "time"),
            )),
        ];
        let file = clip.file.clone();
        let result = found.as_ref().and_then(|m| m.result().zip(m.outcome));
        div()
            .p(px(18.))
            .child(
                boxed(self.title.clone())
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                div()
                    .mt(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(theme::text_muted())
                    .child(format::when(clip.created, unix_time()))
                    .child("·")
                    .child(format::length(clip.kept_ms()))
                    .child("·")
                    .child(clip.kind.name())
                    .child(div().flex_1())
                    .children(result.map(|(text, outcome)| pill(text, outcome_color(outcome)))),
            )
            .child(label("Tags"))
            .child(div().flex().flex_wrap().gap(px(6.)).children(tags).child(
                chip("new tag".into(), "plus-bold", "Add tag".into()).on_click(
                    move |_, window, cx| {
                        let done = move |tag: String, _: &mut Window, cx: &mut App| {
                            store(cx).update(cx, |s, cx| s.set_tag(&[id], &tag, true, cx));
                        };
                        overlay::ask("Add a tag", "", "Add", done, window, cx);
                    },
                ),
            ))
            .child(label("Albums"))
            .child(div().flex().flex_wrap().gap(px(6.)).children(albums).child(
                chip("to album".into(), "plus-bold", "Add or remove".into()).on_click(
                    move |event, window, cx| {
                        overlay::menu(event.position(), cards::albums(vec![id], cx), window, cx);
                    },
                ),
            ))
            .child(label("About this clip"))
            .children(facts.into_iter().flatten())
            .child(
                div().mt(px(10.)).child(
                    Button::new("show", "Show in folder")
                        .small()
                        .icon("folder-open-bold")
                        .on_click(move |_, _, cx| cx.reveal_path(&file)),
                ),
            )
    }

    fn mixer(&self, cx: &mut Context<Self>) -> Div {
        let id = self.clip.id;
        let length = self.clip.length_ms.max(1) as f32;
        let (from, to) = self.clip.kept();
        let wide = PANEL - 72.;
        let kept = (from as f32 / length * wide, to as f32 / length * wide);
        let tracks = heard(&self.clip)
            .into_iter()
            .enumerate()
            .map(|(index, track)| {
                let (stream, volume, muted) = (track.stream, track.volume, track.muted);
                let (picture, color) = track_look(track.kind);
                let wave = self.waves.get(stream as usize).cloned().unwrap_or_default();
                let color = if muted { theme::wave_muted() } else { color };
                let slide = cx.entity();
                let set = move |v: &mut Self,
                                volume: f32,
                                muted: bool,
                                store_it: bool,
                                cx: &mut Context<Self>| {
                    if let Some(engine) = &v.engine {
                        engine.set_volume(index, volume);
                        engine.set_muted(index, muted);
                    }
                    for track in v.clip.tracks.iter_mut().filter(|t| t.stream == stream) {
                        (track.volume, track.muted) = (volume, muted);
                    }
                    if store_it {
                        store(cx).update(cx, |s, cx| s.set_track(id, stream, volume, muted, cx));
                    }
                    cx.notify();
                };
                div()
                    .mb(px(12.))
                    .p(px(14.))
                    .rounded(theme::PANEL_CORNER)
                    .bg(theme::panel())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .child(icon(picture, 18., color))
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(muted, |s| s.text_color(theme::text_faint()))
                                    .child(track.name.clone()),
                            )
                            .child(
                                Button::icon_only(
                                    ("mute", index),
                                    if muted {
                                        "speaker-slash-fill"
                                    } else {
                                        "speaker-high-fill"
                                    },
                                    if muted { "Unmute" } else { "Mute" },
                                )
                                .small()
                                .on(muted)
                                .on_click(
                                    cx.listener(move |v, _, _, cx| {
                                        set(v, volume, !muted, true, cx)
                                    }),
                                ),
                            ),
                    )
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |area, _, window, _| {
                                timeline::paint(area, &wave, color, kept, window)
                            },
                        )
                        .my(px(8.))
                        .w_full()
                        .h(px(34.)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                Slider::new(
                                    ("loud", index),
                                    volume,
                                    0. ..=2.,
                                    move |volume, done, _, cx| {
                                        slide.update(cx, |v, cx| set(v, volume, false, done, cx));
                                    },
                                )
                                .rest(1.),
                            )
                            .child(
                                div()
                                    .w(px(40.))
                                    .text_right()
                                    .text_size(px(12.))
                                    .font_features(theme::steady_digits())
                                    .text_color(theme::text_muted())
                                    .child(format!("{:.0}%", volume * 100.)),
                            ),
                    )
            });
        let tracks: Vec<_> = tracks.collect();
        let empty = tracks.is_empty();
        div()
            .p(px(18.))
            .children(tracks)
            .when(empty, |s| {
                s.child(div().text_color(theme::text_muted()).child("This clip has no sound."))
            })
            .when(!empty, |s| {
                s.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::text_muted())
                        .child("Copies and exports are mixed like this into one track. Muted voices never leave this PC."),
                )
            })
    }

    fn moments(&self, cx: &mut Context<Self>) -> Div {
        let list = self.clip.markers.iter().enumerate().map(|(index, marker)| {
            let at = marker.at_ms;
            let picture = if marker.is_headshot() {
                "crosshair-fill"
            } else if marker.is_kill() {
                "skull-fill"
            } else {
                "bookmark-simple-fill"
            };
            div()
                .id(("moment", index))
                .h(px(44.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(10.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::panel()))
                .child(icon(picture, 18., theme::accent()))
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(marker.label.clone()),
                )
                .child(
                    div()
                        .font_features(theme::steady_digits())
                        .text_color(theme::text_muted())
                        .child(format::length(at)),
                )
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.go_to(i64::from(at) - 1200, cx);
                    v.set_playing(true, cx);
                }))
        });
        let list: Vec<_> = list.collect();
        div().p(px(12.)).children(list).child(
            div().p(px(6.)).child(
                Button::new("mark", "Mark the current moment")
                    .icon("bookmark-simple-bold")
                    .wide()
                    .on_click(cx.listener(|v, _, _, cx| v.bookmark(cx))),
            ),
        )
    }

    fn side(&self, height: f32, cx: &mut Context<Self>) -> Div {
        const FOOT: f32 = 128.;
        let id = self.clip.id;
        let still = self.clip.kind == Kind::Screenshot;
        let page = cx.entity();
        let names = [
            ("Details", Some("info-bold")),
            ("Sound", Some("sliders-horizontal-bold")),
            ("Moments", Some("lightning-bold")),
        ];
        let content = match self.tab {
            1 => self.mixer(cx),
            2 => self.moments(cx),
            _ => self.details(cx),
        };
        let favorite = self.clip.favorite;
        let file = self.clip.file.clone();
        let foot = div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(FOOT))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .border_t_1()
            .border_color(theme::line())
            .bg(theme::back());
        let foot = if still {
            foot.child(
                Button::new("copy", "Copy picture")
                    .icon("copy-bold")
                    .main()
                    .large()
                    .wide()
                    .on_click(move |_, _, cx| {
                        exports::copy_file(&file);
                        overlay::note("check-circle-fill", "Copied. Paste it anywhere.", cx);
                    }),
            )
        } else {
            foot.child(
                div()
                    .flex()
                    .gap(px(2.))
                    .child(
                        div().flex_1().child(
                            Button::new("copy", "Copy clip")
                                .icon("copy-bold")
                                .main()
                                .large()
                                .wide()
                                .on_click(move |_, window, cx| exports::copy_clip(id, window, cx)),
                        ),
                    )
                    .child(
                        Button::icon_only("sizes", "caret-down-bold", "Other ways to copy")
                            .main()
                            .large()
                            .on_click(move |event, window, cx| {
                                overlay::menu(event.position(), exports::sizes(id), window, cx);
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        div().flex_1().child(
                            Button::new("edit", "Edit")
                                .icon("scissors-fill")
                                .wide()
                                .on_click(move |_, window, cx| {
                                    shell::edit_clips(&[id], window, cx)
                                }),
                        ),
                    )
                    .child(
                        div().flex_1().child(
                            Button::new("tall", "Vertical")
                                .icon("device-mobile-bold")
                                .wide()
                                .on_click(move |_, window, cx| {
                                    crate::editor::vertical(id, window, cx)
                                }),
                        ),
                    )
                    .child(
                        div().flex_1().child(
                            Button::new("export", "Export")
                                .icon("export-bold")
                                .wide()
                                .on_click(move |_, window, cx| {
                                    exports::ask_for_clip(id, window, cx)
                                }),
                        ),
                    ),
            )
        };
        div()
            .absolute()
            .right_0()
            .top_0()
            .w(px(PANEL))
            .h(px(height))
            .bg(theme::back())
            .border_l_1()
            .border_color(theme::line())
            .child(
                div()
                    .h(px(60.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(Segments::new("tabs", names, self.tab, move |tab, _, cx| {
                        page.update(cx, |v, cx| {
                            v.tab = tab;
                            cx.notify();
                        });
                    }))
                    .child(div().flex_1())
                    .child(
                        Button::icon_only(
                            "star",
                            if favorite { "star-fill" } else { "star-bold" },
                            "Favorite (F)",
                        )
                        .on(favorite)
                        .on_click(move |_, _, cx| {
                            store(cx).update(cx, |s, cx| s.toggle_favorite(id, cx));
                        }),
                    )
                    .child(
                        Button::icon_only("more", "dots-three-bold", "More").on_click(
                            move |event, window, cx| {
                                let entries = cards::actions(vec![id], None, cx);
                                overlay::menu(event.position(), entries, window, cx);
                            },
                        ),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(60.))
                    .left_0()
                    .right_0()
                    .h(px(height - 60. - FOOT))
                    .child(Scroller::new("side", content).key(self.tab as u64)),
            )
            .child(foot)
    }

    fn heading_line(&self, place: Bounds<Pixels>) -> Div {
        let kills = cards::pips(&self.clip);
        div()
            .absolute()
            .left(place.left() + px(12.))
            .top(place.top() + px(12.))
            .flex()
            .gap(px(6.))
            .child(badge(Some(cards::symbol(&self.clip)), self.clip.title.clone()).h(px(28.)))
            .children(kills.map(|kills| kills.h(px(28.))))
    }

    #[cfg(feature = "testing")]
    pub fn describe(&self) -> String {
        format!(
            "{} at {} ms, playing {}, trim {:?}, pictures {:?}, first after {:?}",
            self.clip.title,
            self.position(),
            self.playing,
            self.clip.trim,
            self.size,
            self.arrived.map(|at| at - self.since),
        )
    }
}

fn pixels(place: Bounds<Pixels>, window: &Window) -> (u32, u32) {
    let pixels =
        |length: Pixels| (f32::from(length) * window.scale_factor()).round().max(1.) as u32;
    (pixels(place.size.width), pixels(place.size.height))
}

/// Follows the mouse during a drag, also outside of the element it began in.
pub fn follow_mouse(
    moved: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ended: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    moved(event.position, window, cx);
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    ended(window, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let whole = self.is_whole(window);
        let (place, left, width) = self.places(window);
        self.sharpen(pixels(place, window), cx);
        let grown = theme::progress(self.since, theme::GROW);
        let shown = if self.from.is_some() {
            (grown * 2. - 1.).max(0.)
        } else {
            1.
        };
        let film = self.video(place, whole, window, cx);
        let height = f32::from(window.viewport_size().height) - theme::TOP_BAR;
        let still = self.clip.kind == Kind::Screenshot;
        let below = (!whole && !still).then(|| {
            div()
                .absolute()
                .left(px(left))
                .top(place.bottom() + px(6.))
                .w(px(width))
                .opacity(shown)
                .child(self.controls(cx))
                .child(self.timeline(width, window, cx))
        });
        let side = (!whole).then(|| self.side(height, cx).opacity(shown));
        let early = self.playing && self.since.elapsed() < Duration::from_secs(3);
        let line = (!whole && early).then(|| self.heading_line(place));
        div()
            .id("viewer")
            .key_context("Viewer")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .when(whole, |s| s.bg(black()))
            .on_action(cx.listener(|v, _: &PlayPause, _, cx| v.set_playing(!v.playing, cx)))
            .on_action(
                cx.listener(|v, _: &Earlier, _, cx| v.go_to(i64::from(v.position()) - 5000, cx)),
            )
            .on_action(
                cx.listener(|v, _: &Later, _, cx| v.go_to(i64::from(v.position()) + 5000, cx)),
            )
            .on_action(
                cx.listener(|v, _: &SecondBack, _, cx| v.go_to(i64::from(v.position()) - 1000, cx)),
            )
            .on_action(cx.listener(|v, _: &SecondForward, _, cx| {
                v.go_to(i64::from(v.position()) + 1000, cx)
            }))
            .on_action(cx.listener(|v, _: &CopyClip, window, cx| {
                exports::copy_clip(v.clip.id, window, cx);
            }))
            .on_action(cx.listener(|v, _: &PreviousMark, _, cx| v.jump_to_mark(false, cx)))
            .on_action(cx.listener(|v, _: &NextMark, _, cx| v.jump_to_mark(true, cx)))
            .on_action(cx.listener(|v, _: &KeepAll, _, cx| v.keep_all(cx)))
            .on_action(cx.listener(|v, _: &SaveAs, window, cx| {
                exports::ask_for_clip(v.clip.id, window, cx);
            }))
            .on_action(
                cx.listener(|v, _: &TenBack, _, cx| v.go_to(i64::from(v.position()) - 10_000, cx)),
            )
            .on_action(cx.listener(|v, _: &Louder, _, cx| v.change_volume(0.05, cx)))
            .on_action(cx.listener(|v, _: &Quieter, _, cx| v.change_volume(-0.05, cx)))
            .on_action(cx.listener(|v, _: &Slower, _, cx| v.set_rate(v.rate.saturating_sub(1), cx)))
            .on_action(cx.listener(|v, _: &Faster, _, cx| v.set_rate(v.rate + 1, cx)))
            .on_action(cx.listener(|v, _: &Normal, _, cx| v.set_rate(NORMAL, cx)))
            .on_action(cx.listener(|v, _: &ToStart, _, cx| v.go_to(0, cx)))
            .on_action(cx.listener(|v, _: &ToEnd, _, cx| v.go_to(i64::from(u32::MAX), cx)))
            .on_action(cx.listener(|v, _: &FrameBack, _, cx| v.frame(-1, cx)))
            .on_action(cx.listener(|v, _: &FrameForward, _, cx| v.frame(1, cx)))
            .on_action(cx.listener(|v, _: &KeepFrom, _, cx| v.keep_here(true, cx)))
            .on_action(cx.listener(|v, _: &KeepTo, _, cx| v.keep_here(false, cx)))
            .on_action(cx.listener(|v, _: &Favorite, _, cx| {
                let id = v.clip.id;
                store(cx).update(cx, |s, cx| s.toggle_favorite(id, cx));
            }))
            .on_action(cx.listener(|v, _: &Trash, window, cx| {
                let id = v.clip.id;
                shell::go_back(window, cx);
                store(cx).update(cx, |s, cx| s.trash(vec![id], cx));
            }))
            .on_action(cx.listener(|v, _: &Fullscreen, window, cx| v.toggle_whole(window, cx)))
            .on_action(cx.listener(|v, _: &Mute, _, cx| v.set_loudness(v.volume, !v.muted, cx)))
            .on_action(cx.listener(|v, _: &Bookmark, _, cx| v.bookmark(cx)))
            .on_action(cx.listener(|v, _: &Loop, _, cx| v.toggle_loop(cx)))
            .on_action(cx.listener(|v, _: &Edit, window, cx| {
                shell::edit_clips(&[v.clip.id], window, cx);
            }))
            .on_action(cx.listener(|v, _: &Next, window, cx| v.turn(1, window, cx)))
            .on_action(cx.listener(|v, _: &Previous, window, cx| v.turn(-1, window, cx)))
            .children(below)
            .children(side)
            .child(film)
            .children(line)
    }
}
