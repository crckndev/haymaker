//! The clip that is open: playing, trimming, muting, and everything keys do in the player.

use crate::grid::{Grid, Rect};
use crate::library_view::strip_frame;
use crate::pictures::{Kind, Picture};
use crate::player_view::{in_pixels, layout};
use crate::root::{self, Root};
use crate::theme;
use futures::StreamExt;
use gpui::*;
use gpui_renderer_d3d11::{clear_external_image, set_external_image};
use library::{Clip, Match, Track, TrackKind};
use media::{Event, MS, Player, PlayerOptions};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Trimming always leaves this much, in milliseconds.
const SHORTEST: u32 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    From,
    To,
    Position,
}

pub struct OpenClip {
    pub clip: Clip,
    pub closing: bool,
    /// Where it happened, for example "Mirage, round 14".
    pub about: SharedString,
    pub engine: Player,
    pub playing: bool,
    pub paused_since: Instant,
    /// Stands in for the video, whose pixels live in textures of their own.
    pub video: Arc<RenderImage>,
    /// When the first picture arrived.
    pub arrived: Option<Instant>,
    /// Size of the pictures the engine makes and the size it should change to, in screen pixels.
    pub size: (u32, u32),
    pub wanted: (u32, u32),
    /// The library's picture of the clip, and where it was when the clip was opened.
    pub cover: Option<(Picture, usize)>,
    pub from: Option<Rect>,
    pub since: Instant,
    pub waves: Rc<Vec<Vec<u8>>>,
    pub drag: Option<Drag>,
    /// Playback stopped only because of a drag.
    pub resume: bool,
    /// Where playback is about to be, until the engine gets there.
    pub going_to: Option<(u32, Instant)>,
    pub handles: [FocusHandle; 2],
}

impl OpenClip {
    /// Where playback is, in milliseconds from the start of the file.
    pub fn position(&self) -> u32 {
        let there = (self.engine.position() / MS).max(0) as u32;
        match self.going_to {
            Some((to, since)) if since.elapsed() < Duration::from_millis(400) => {
                let arrived = there.abs_diff(to) < 60 && self.drag.is_none();
                if arrived { there } else { to }
            }
            _ => there,
        }
    }

    pub fn go(&mut self, to: u32) {
        let (from, end) = self.clip.kept();
        let to = to.clamp(from, end);
        self.going_to = Some((to, Instant::now()));
        self.engine.seek(i64::from(to) * MS);
    }

    fn play(&mut self) {
        self.playing = true;
        self.engine.play();
    }

    fn pause(&mut self) {
        if self.playing {
            self.paused_since = Instant::now();
        }
        self.playing = false;
        self.engine.pause();
    }
}

/// The tracks to mix: each source on its own, or the finished mix when there is nothing else.
pub fn heard(clip: &Clip) -> Vec<&Track> {
    let single = clip.tracks.iter().filter(|t| t.kind != TrackKind::Mix);
    let single: Vec<_> = single.collect();
    if single.is_empty() {
        clip.tracks.iter().collect()
    } else {
        single
    }
}

fn about(found: &Match, clip: &Clip) -> SharedString {
    match &clip.detail {
        Some(detail) => format!("{}, {detail}", found.heading()).into(),
        None => found.heading().to_owned().into(),
    }
}

impl Root {
    pub fn open_clip(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_closing(cx);
        let Some((found, clip)) = self.find(id) else {
            return;
        };
        let (about, clip) = (about(found, clip), clip.clone());
        if !clip.file.is_file() {
            return self.show_note("The file of this clip is missing", None, cx);
        }
        let Some(gpu) = self.gpu() else {
            return self.show_note("The graphics card is not ready", None, cx);
        };
        let size = window.viewport_size();
        let view = (f32::from(size.width), f32::from(size.height));
        let from = self.place_of(id, view);
        let scale = window.scale_factor();
        let cover = self.cover(&clip, from, scale, cx);

        let video = layout(view, &clip, self.is_fullscreen(window)).video;
        let size = in_pixels(video, scale);
        let stand_in = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]));
        let video = Arc::new(RenderImage::new(vec![image::Frame::new(stand_in)]));
        let (kept_from, kept_to) = clip.kept();
        let options = PlayerOptions {
            file: clip.file.clone(),
            tracks: heard(&clip).iter().map(|t| (t.stream, t.muted)).collect(),
            range: (i64::from(kept_from) * MS, i64::from(kept_to) * MS),
            size,
            silent: self.silent,
        };
        let (send, mut events) = futures::channel::mpsc::unbounded();
        let image = video.id;
        let engine = Player::open(&gpu, options, move |event| {
            let problem = match event {
                Event::Picture(picture) => set_external_image(image, picture)
                    .err()
                    .map(|error| error.to_string()),
                Event::Failed(error) => Some(error.to_string()),
            };
            let _ = send.unbounded_send(problem);
        });
        cx.spawn(async move |root, cx| {
            while let Some(problem) = events.next().await {
                let told = root.update(cx, |root, cx| root.picture_arrived(image, problem, cx));
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();

        let waves = Rc::new(media::read_waves(
            &media::Preview::for_clip(&clip.file).waves,
        ));
        let mut open = OpenClip {
            clip,
            closing: false,
            about,
            engine,
            playing: false,
            paused_since: Instant::now(),
            video,
            arrived: None,
            size,
            wanted: size,
            cover,
            from,
            since: Instant::now(),
            waves,
            drag: None,
            resume: false,
            going_to: None,
            handles: [cx.focus_handle(), cx.focus_handle()].map(|h| h.tab_stop(true).tab_index(3)),
        };
        open.play();
        self.open = Some(open);
        self.hover = None;
        self.menu = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// What the library shows for a clip right now.
    fn cover(
        &mut self,
        clip: &Clip,
        place: Option<Rect>,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<(Picture, usize)> {
        let size = in_pixels(place?, scale);
        if let Some(hover) = self.hover.filter(|hover| hover.clip == clip.id)
            && let Some(strip) = self.pictures.get(Kind::Strip, clip, size, cx)
        {
            return Some((strip, strip_frame(hover.at)));
        }
        let poster = self.pictures.get(Kind::Poster, clip, size, cx)?;
        Some((poster, 0))
    }

    fn picture_arrived(&mut self, image: ImageId, problem: Option<String>, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_mut().filter(|open| open.video.id == image) else {
            return;
        };
        if let Some(problem) = problem {
            return self.show_note(format!("This clip cannot be played: {problem}"), None, cx);
        }
        open.arrived.get_or_insert_with(Instant::now);
        let end = i64::from(open.clip.kept().1) * MS;
        if open.playing && !open.engine.is_playing() && open.engine.position() >= end {
            open.playing = false;
            open.paused_since = Instant::now();
        }
        cx.notify();
    }

    pub fn close_clip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let size = window.viewport_size();
        let view = (f32::from(size.width), f32::from(size.height));
        if self.is_fullscreen(window) {
            self.toggle_fullscreen(window, cx);
        }
        // The window may have another size than when the clip was opened.
        let width = view.0 - theme::SIDEBAR - theme::GUTTER;
        self.grid = Grid::new(width, self.shown.iter().map(|m| m.clips.len()));
        let Some(clip) = self.open.as_ref().map(|open| open.clip.clone()) else {
            return;
        };
        let from = self.place_of(clip.id, view);
        let cover = self.cover(&clip, from, window.scale_factor(), cx);
        if let Some(open) = self.open.as_mut().filter(|open| !open.closing) {
            open.pause();
            open.closing = true;
            open.since = Instant::now();
            open.from = from;
            open.cover = cover;
            open.drag = None;
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn finish_closing(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.open.take() else {
            return;
        };
        let (engine, image) = (open.engine, open.video.id);
        self.pictures.free(open.video);
        // Stopping waits for the player's threads, which the window should not.
        cx.background_executor()
            .spawn(async move {
                drop(engine);
                clear_external_image(image);
            })
            .detach();
    }

    /// How far the clip has grown from its place in the library (0) into the player (1).
    pub fn growth(&mut self, cx: &mut Context<Self>) -> f32 {
        let Some(open) = &self.open else {
            return 0.;
        };
        let done = if cx.reduce_motion() {
            1.
        } else {
            theme::progress(open.since, theme::GROW)
        };
        self.moving |= done < 1.;
        match open.closing {
            true if done >= 1. => {
                self.finish_closing(cx);
                0.
            }
            true => 1. - done,
            false => done,
        }
    }

    pub fn start_drag(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(time) = self.time_at(at, window) else {
            return;
        };
        let near = self
            .time_at(at + point(px(9.), px(0.)), window)
            .unwrap_or(time);
        let near = near.saturating_sub(time).max(1);
        let Some(open) = &mut self.open else {
            return;
        };
        let (from, to) = open.clip.kept();
        let drag = if time.abs_diff(to) <= near {
            Drag::To
        } else if time.abs_diff(from) <= near {
            Drag::From
        } else {
            window.focus(&self.focus, cx);
            Drag::Position
        };
        open.resume = open.playing;
        open.pause();
        open.drag = Some(drag);
        if drag == Drag::Position {
            open.go(time);
        }
        cx.notify();
    }

    pub fn drag_to(&mut self, at: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(time) = self.time_at(at, window) else {
            return;
        };
        let Some(open) = &mut self.open else {
            return;
        };
        match open.drag {
            Some(Drag::Position) => open.go(time),
            Some(Drag::From) => self.set_trim(true, time, cx),
            Some(Drag::To) => self.set_trim(false, time, cx),
            None => {}
        }
        cx.notify();
    }

    pub fn end_drag(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else {
            return;
        };
        let Some(drag) = open.drag.take() else {
            return;
        };
        let resume = std::mem::take(&mut open.resume);
        if drag != Drag::Position {
            // A new start is played from the start, everything else from where it was.
            let position = (open.engine.position() / MS).max(0) as u32;
            let start = open.clip.kept().0;
            open.go(if drag == Drag::From { start } else { position });
            self.keep_trim(cx);
        }
        if let Some(open) = self.open.as_mut().filter(|_| resume) {
            open.play();
        }
        cx.notify();
    }

    /// Moves one end of the part to keep, and shows the picture there. `keep_trim` stores it.
    fn set_trim(&mut self, start: bool, time: u32, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else {
            return;
        };
        let length = open.clip.length_ms;
        let (mut from, mut to) = open.clip.kept();
        if start {
            from = time.min(to.saturating_sub(SHORTEST));
        } else {
            to = time.max(from + SHORTEST).min(length);
        }
        open.clip.trim = (from > 0 || to < length).then_some((from, to));
        let time = |ms: u32| i64::from(ms) * MS;
        open.engine.set_range(time(from), time(to));
        open.engine.peek(time(if start { from } else { to }));
        cx.notify();
    }

    pub fn nudge(&mut self, start: bool, by: i64, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else {
            return;
        };
        open.pause();
        let (from, to) = open.clip.kept();
        let time = i64::from(if start { from } else { to }) + by;
        self.set_trim(start, time.max(0) as u32, cx);
        self.keep_trim(cx);
    }

    fn keep_trim(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return;
        };
        let (id, trim) = (open.clip.id, open.clip.trim);
        let saved = self.library.as_ref().map(|l| l.set_trim(id, trim));
        self.saved(saved, cx);
        self.edit(id, |clip| clip.trim = trim, cx);
    }

    pub fn toggle_track(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return;
        };
        let Some((stream, muted)) = heard(&open.clip).get(index).map(|t| (t.stream, !t.muted))
        else {
            return;
        };
        open.engine.set_muted(index, muted);
        let id = open.clip.id;
        let saved = self
            .library
            .as_ref()
            .map(|l| l.set_muted(id, stream, muted));
        self.saved(saved, cx);
        let change = |clip: &mut Clip| {
            let track = clip.tracks.iter_mut().find(|t| t.stream == stream);
            track.into_iter().for_each(|t| t.muted = muted);
        };
        self.edit(id, change, cx);
    }

    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.open.as_mut().filter(|open| !open.closing) {
            if open.playing {
                open.pause()
            } else {
                open.play()
            }
            cx.notify();
        }
    }

    fn step(&mut self, by: i64, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.open {
            let to = i64::from(open.position()) + by;
            open.go(to.max(0) as u32);
            cx.notify();
        }
    }

    pub fn go_left(&mut self, _: &root::Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_some() {
            self.step(-5000, cx);
        } else {
            self.move_clip(false, window, cx);
        }
    }

    pub fn go_right(&mut self, _: &root::Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_some() {
            self.step(5000, cx);
        } else {
            self.move_clip(true, window, cx);
        }
    }

    pub fn step_back(&mut self, _: &root::StepBack, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1000, cx);
    }

    pub fn step_forward(&mut self, _: &root::StepForward, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1000, cx);
    }

    pub fn play_pause(&mut self, _: &root::PlayPause, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_play(cx);
    }

    pub fn keep_from_here(
        &mut self,
        _: &root::KeepFromHere,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keep_here(true, cx);
    }

    pub fn keep_to_here(&mut self, _: &root::KeepToHere, _: &mut Window, cx: &mut Context<Self>) {
        self.keep_here(false, cx);
    }

    fn keep_here(&mut self, start: bool, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else {
            return;
        };
        let position = open.position();
        open.pause();
        self.set_trim(start, position, cx);
        self.keep_trim(cx);
    }
}

#[cfg(feature = "testing")]
impl OpenClip {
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
