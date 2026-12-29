//! The video editor: its state, and everything that can be done to an edit.

mod bars;
mod colors;
mod files;
mod inspector;
mod montage;
mod samples;
mod shelf;
mod stage;
mod start;
mod titles;
mod tracks;

pub use files::drawable;
pub use start::{clip_item, duplicate, montage, montage_of_best, new_edit, start, vertical};

use crate::graphics::{self, Screen};
use crate::shell::{self, Close};
use crate::store::{prefs, store, unix_time};
use crate::text_field::{Changed, TextField};
use crate::viewer::Silent;
use crate::{overlay, theme};
use edit::model::*;
// These also exist among the parts of the interface.
use edit::model::{Background, Fill, Role, Shadow, Text, TextStyle};
use edit::{Preview, PreviewEvent, PreviewOptions};
use futures::StreamExt;
use gpui::prelude::*;
use gpui::*;
use library::Edit;
use samples::{Footage, Samples};
use std::sync::Arc;
use std::time::Duration;

actions!(
    editor,
    [
        PlayPause,
        Pause,
        Faster,
        Slower,
        FrameBack,
        FrameForward,
        SecondBack,
        SecondForward,
        ToStart,
        ToEnd,
        PreviousCut,
        NextCut,
        Split,
        SplitAll,
        TrimStart,
        TrimEnd,
        Remove,
        RemoveAndClose,
        Duplicate,
        Copy,
        Cut,
        Paste,
        SelectAll,
        Undo,
        Redo,
        AddMarker,
        ZoomIn,
        ZoomOut,
        ShowAll,
        ToggleSnapping,
        ToggleLoop,
        Whole,
        Shortcuts,
        Export
    ]
);

/// Every shortcut with its name, grouped as the list in the editor shows them.
pub const SHORTCUTS: [(&str, &[(&str, &str)]); 4] = [
    (
        "Playback",
        &[
            ("Play or pause", "Space"),
            ("Slower, pause, faster", "J  K  L"),
            ("One picture back or on", "←  →"),
            ("One second back or on", "Shift ←  →"),
            ("Previous or next cut", "↑  ↓"),
            ("Start or end", "Home  End"),
            ("Repeat the selection", "R"),
            ("Large preview", "F"),
        ],
    ),
    (
        "Cutting",
        &[
            ("Split at the playhead", "S"),
            ("Split everything", "Shift S"),
            ("Cut off before the playhead", "Q"),
            ("Cut off after the playhead", "W"),
            ("Delete", "Del"),
            ("Delete and close the gap", "Shift Del"),
            ("Mark this moment", "M"),
        ],
    ),
    (
        "Editing",
        &[
            ("Undo", "Ctrl Z"),
            ("Redo", "Ctrl Y"),
            ("Copy, cut, paste", "Ctrl C  X  V"),
            ("Duplicate", "Ctrl D"),
            ("Select everything", "Ctrl A"),
            ("Export", "Ctrl E"),
        ],
    ),
    (
        "Timeline",
        &[
            ("Zoom", "+  −, Ctrl wheel"),
            ("Show everything", "Shift Z"),
            ("Snapping on or off", "N"),
        ],
    ),
];

pub fn bind_keys(cx: &mut App) {
    let on = Some("Editor && !TextField");
    cx.bind_keys([
        KeyBinding::new("space", PlayPause, on),
        KeyBinding::new("k", Pause, on),
        KeyBinding::new("l", Faster, on),
        KeyBinding::new("j", Slower, on),
        KeyBinding::new("left", FrameBack, on),
        KeyBinding::new("right", FrameForward, on),
        KeyBinding::new(",", FrameBack, on),
        KeyBinding::new(".", FrameForward, on),
        KeyBinding::new("shift-left", SecondBack, on),
        KeyBinding::new("shift-right", SecondForward, on),
        KeyBinding::new("home", ToStart, on),
        KeyBinding::new("end", ToEnd, on),
        KeyBinding::new("up", PreviousCut, on),
        KeyBinding::new("down", NextCut, on),
        KeyBinding::new("s", Split, on),
        KeyBinding::new("ctrl-b", Split, on),
        KeyBinding::new("shift-s", SplitAll, on),
        KeyBinding::new("q", TrimStart, on),
        KeyBinding::new("w", TrimEnd, on),
        KeyBinding::new("delete", Remove, on),
        KeyBinding::new("backspace", Remove, on),
        KeyBinding::new("shift-delete", RemoveAndClose, on),
        KeyBinding::new("ctrl-d", Duplicate, on),
        KeyBinding::new("ctrl-c", Copy, on),
        KeyBinding::new("ctrl-x", Cut, on),
        KeyBinding::new("ctrl-v", Paste, on),
        KeyBinding::new("ctrl-a", SelectAll, on),
        KeyBinding::new("ctrl-z", Undo, on),
        KeyBinding::new("ctrl-y", Redo, on),
        KeyBinding::new("ctrl-shift-z", Redo, on),
        KeyBinding::new("m", AddMarker, on),
        KeyBinding::new("+", ZoomIn, on),
        KeyBinding::new("=", ZoomIn, on),
        KeyBinding::new("-", ZoomOut, on),
        KeyBinding::new("shift-z", ShowAll, on),
        KeyBinding::new("n", ToggleSnapping, on),
        KeyBinding::new("r", ToggleLoop, on),
        KeyBinding::new("f", Whole, on),
        KeyBinding::new("?", Shortcuts, on),
        KeyBinding::new("shift-/", Shortcuts, on),
        KeyBinding::new("ctrl-e", Export, on),
    ]);
}

/// The panels on the left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Media,
    Text,
    Elements,
    Audio,
    Captions,
    Filters,
    Effects,
    Transitions,
}

/// What the properties on the right are about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Main,
    Sound,
    Speed,
    Color,
    Effects,
    Motion,
}

/// What the mouse is doing until its button is let go.
#[derive(Clone, Debug)]
enum Drag {
    /// Moving the playhead. It plays on afterwards if it did before.
    Scrub {
        resume: bool,
    },
    Move {
        ids: Vec<u64>,
        lead: u64,
        at: Point<Pixels>,
        moved: bool,
    },
    Trim {
        id: u64,
        start: bool,
        at: Pixels,
    },
    Fade {
        id: u64,
        start: bool,
    },
    Transition {
        id: u64,
    },
    Key {
        id: u64,
        value: usize,
        at: Time,
    },
    Marker {
        at: Time,
    },
    /// A box around the items to choose.
    Box {
        from: Point<Pixels>,
        to: Point<Pixels>,
        before: Vec<u64>,
    },
    /// The line between the picture and the timeline.
    Divide {
        at: Pixels,
        height: f32,
    },
    Pan {
        at: Point<Pixels>,
        left: f32,
        top: f32,
    },
    /// The scroll bar below the tracks, with how far one pixel of it goes.
    Bar {
        at: Pixels,
        left: f32,
        pace: f32,
    },
    Stage(stage::Grip),
}

/// What is about to be dropped on the timeline.
#[derive(Clone, Debug, PartialEq)]
struct Ghost {
    /// `None` is a new track above the others.
    track: Option<usize>,
    time: Time,
    length: Time,
    color: Hsla,
}

/// One part of the editor. It is only drawn again when it is told to, so that a new video
/// picture does not redraw the whole window.
struct Part {
    editor: WeakEntity<Editor>,
    draw: fn(&mut Editor, &mut Window, &mut Context<Editor>) -> AnyElement,
}

impl Render for Part {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draw = self.draw;
        let drawn = self
            .editor
            .update(cx, |editor, cx| draw(editor, window, cx));
        drawn.unwrap_or_else(|_| div().into_any_element())
    }
}

struct Parts {
    top: Entity<Part>,
    shelf: Entity<Part>,
    inspector: Entity<Part>,
    stage: Entity<Part>,
    toolbar: Entity<Part>,
    clock: Entity<Part>,
    tracks: Entity<Part>,
    playhead: Entity<Part>,
}

/// Widths of the tool list, its panel and the properties, and height of the toolbar.
const RAIL: f32 = 74.;
const SHELF: f32 = 312.;
const SIDE: f32 = 316.;
const TOOLS: f32 = 48.;

/// Longest list of steps to take back.
const STEPS: usize = 300;

pub struct Editor {
    id: i64,
    created: i64,
    name: Entity<TextField>,
    project: Arc<Project>,
    /// How it was before the change that is going on.
    before: Option<Arc<Project>>,
    past: Vec<Arc<Project>>,
    future: Vec<Arc<Project>>,

    chosen: Vec<u64>,
    /// The item whose transition is chosen instead.
    cut: Option<u64>,
    /// Copied items with their tracks.
    copied: Vec<(usize, Item)>,

    engine: Option<Preview>,
    screen: Option<Screen>,
    arrived: bool,
    size: (u32, u32),
    wanted: (u32, u32),
    playing: bool,
    rate: f32,
    volume: f32,
    muted: bool,
    repeat: bool,
    /// The preview fills the window.
    whole: bool,

    tool: Option<Tool>,
    tab: Tab,
    shelf: shelf::Shelf,
    /// The fields of the panel on the right.
    text: Entity<TextField>,
    text_of: Option<u64>,
    /// Groups of properties that are folded open.
    unfolded: Vec<&'static str>,
    fonts: Arc<Vec<String>>,

    /// Pixels per second on the timeline, and how far it is scrolled.
    zoom: f32,
    left: f32,
    top: f32,
    /// Height of the timeline with its toolbar.
    height: f32,
    /// Width of the window.
    width: f32,
    /// Where the tracks were drawn last.
    area: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    /// Where the canvas was drawn last.
    canvas: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    drag: Option<Drag>,
    snapped: Option<Time>,
    /// Lines on the canvas that a dragged item sticks to: vertical and horizontal.
    guides: (Option<f32>, Option<f32>),
    ghost: Option<Ghost>,

    samples: Entity<Samples>,
    parts: Option<Parts>,
    focus: FocusHandle,
    /// The font with the pictures on the window buttons.
    symbols: &'static str,
    saving: Option<Task<()>>,
    saved: bool,
    poster_due: bool,
}

impl Editor {
    pub fn open(id: i64, window: &mut Window, cx: &mut App) -> Option<Entity<Self>> {
        let known = store(cx)
            .read(cx)
            .edits
            .iter()
            .find(|e| e.id == id)
            .cloned();
        let body = store(cx).read(cx).edit_body(id);
        let project = body.and_then(|body| serde_json::from_str::<Project>(&body).ok());
        let Some((known, mut project)) = known.zip(project) else {
            overlay::note("warning-circle-fill", "This edit cannot be opened", cx);
            return None;
        };
        project.name.clone_from(&known.name);
        let missing = project
            .tracks
            .iter()
            .flat_map(|t| &t.items)
            .filter_map(|item| item_file(item))
            .filter(|file| !file.is_file())
            .count();
        if missing > 0 {
            let text = format!(
                "{} of this edit are missing",
                crate::format::count(missing, "file")
            );
            overlay::note("warning-circle-fill", text, cx);
        }
        let editor = cx.new(|cx| {
            let name = cx.new(|cx| {
                let mut field = TextField::new("Name", cx);
                field.set_text(&project.name, cx);
                field
            });
            cx.subscribe(&name, |editor: &mut Self, field, _: &Changed, cx| {
                let name = field.read(cx).text();
                if !name.trim().is_empty() && editor.project.name != name.trim() {
                    Arc::make_mut(&mut editor.project).name = name.trim().to_owned();
                    editor.save_soon(cx);
                }
            })
            .detach();
            let text = cx.new(|cx| TextField::new("Text", cx).several());
            cx.subscribe(&text, |editor: &mut Self, field, _: &Changed, cx| {
                let text = field.read(cx).text();
                editor.set_text(&text, cx);
            })
            .detach();
            let samples = cx.new(|_| Samples::default());
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let mut editor = Self {
                id,
                created: known.created,
                name,
                project: Arc::new(project),
                before: None,
                past: Vec::new(),
                future: Vec::new(),
                chosen: Vec::new(),
                cut: None,
                copied: Vec::new(),
                engine: None,
                screen: None,
                arrived: false,
                size: (0, 0),
                wanted: (0, 0),
                playing: false,
                rate: 1.,
                volume: 1.,
                muted: false,
                repeat: false,
                whole: false,
                tool: Some(Tool::Media),
                tab: Tab::Main,
                shelf: shelf::Shelf::new(cx),
                text,
                text_of: None,
                unfolded: vec!["Position", "Letters", "Canvas"],
                fonts: Arc::default(),
                zoom: 60.,
                left: 0.,
                top: 0.,
                height: prefs(cx).window.timeline.clamp(220., 640.),
                width: f32::from(window.viewport_size().width),
                area: Default::default(),
                canvas: Default::default(),
                drag: None,
                snapped: None,
                guides: (None, None),
                ghost: None,
                samples,
                parts: None,
                focus,
                symbols: theme::symbol_font(&cx.text_system().all_font_names()),
                saving: None,
                saved: true,
                poster_due: false,
            };
            editor.build_parts(cx);
            editor.start_engine(cx);
            // An edit that fades in would welcome everyone with a black picture.
            let items = editor.project.tracks.iter().filter_map(|t| t.items.first());
            let fades = items.filter(|i| i.start == 0).filter_map(|i| i.enter);
            if let Some(length) = fades.map(|motion| motion.length).max() {
                editor.seek(length, cx);
            }
            editor.load_fonts(cx);
            editor.make_samples(cx);
            editor.show_all(cx);
            editor
        });
        Some(editor)
    }

    fn build_parts(&mut self, cx: &mut Context<Self>) {
        let me = cx.entity();
        let weak = me.downgrade();
        let samples = self.samples.clone();
        let part = |draw, follows: bool, cx: &mut Context<Self>| {
            let weak = weak.clone();
            cx.new(|cx| {
                if follows {
                    cx.observe(&me, |_, _, cx| cx.notify()).detach();
                }
                Part { editor: weak, draw }
            })
        };
        let parts = Parts {
            top: part(|e, w, cx| e.top_bar(w, cx).into_any_element(), true, cx),
            shelf: part(|e, w, cx| e.shelf(w, cx).into_any_element(), true, cx),
            inspector: part(|e, w, cx| e.inspector(w, cx).into_any_element(), true, cx),
            stage: part(|e, w, cx| e.stage(w, cx).into_any_element(), true, cx),
            toolbar: part(|e, w, cx| e.toolbar(w, cx).into_any_element(), true, cx),
            clock: part(|e, w, cx| e.clock(w, cx).into_any_element(), true, cx),
            tracks: part(|e, w, cx| e.timeline(w, cx).into_any_element(), true, cx),
            playhead: part(|e, w, cx| e.playhead(w, cx).into_any_element(), true, cx),
        };
        parts.shelf.update(cx, |_, cx| {
            cx.observe(&samples, |_, _, cx| cx.notify()).detach();
        });
        parts.shelf.update(cx, |_, cx| {
            cx.observe(&store(cx), |_, _, cx| cx.notify()).detach();
        });
        parts.top.update(cx, |_, cx| {
            cx.observe(&crate::exports::exports(cx), |_, _, cx| cx.notify())
                .detach();
        });
        parts.inspector.update(cx, |_, cx| {
            cx.observe(&samples, |_, _, cx| cx.notify()).detach();
        });
        self.parts = Some(parts);
    }

    fn start_engine(&mut self, cx: &mut Context<Self>) {
        let Some(gpu) = graphics::gpu(cx) else {
            return overlay::note("warning-circle-fill", "The graphics card is not ready", cx);
        };
        self.size = (960, 540);
        self.wanted = self.size;
        let options = PreviewOptions {
            size: self.size,
            silent: cx.global::<Silent>().0,
        };
        let screen = Screen::new();
        let image = screen.image.id;
        let (send, mut events) = futures::channel::mpsc::unbounded();
        let engine = Preview::new(&gpu, options, move |event| {
            let told = match event {
                PreviewEvent::Picture(texture) => match Screen::show(image, texture) {
                    None => Told::Picture,
                    Some(problem) => Told::Problem(problem),
                },
                PreviewEvent::Stopped => Told::Stopped,
                PreviewEvent::Failed(error) => Told::Problem(error.to_string()),
            };
            let _ = send.unbounded_send(told);
        });
        engine.set_project(self.project.clone());
        (self.engine, self.screen) = (Some(engine), Some(screen));
        cx.spawn(async move |editor, cx| {
            while let Some(told) = events.next().await {
                let known = editor.update(cx, |editor: &mut Self, cx| editor.engine_told(told, cx));
                if known.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn engine_told(&mut self, told: Told, cx: &mut Context<Self>) {
        match told {
            Told::Picture => {
                let first = !std::mem::replace(&mut self.arrived, true);
                self.follow_playhead(cx);
                self.moved_on(cx);
                if first {
                    cx.notify();
                }
            }
            Told::Stopped => {
                self.playing = false;
                self.moved_on(cx);
                cx.notify();
            }
            Told::Problem(problem) => {
                overlay::note(
                    "warning-circle-fill",
                    format!("The preview stopped: {problem}"),
                    cx,
                );
            }
        }
    }

    /// Draws only what follows the playhead.
    fn moved_on(&self, cx: &mut Context<Self>) {
        if let Some(parts) = &self.parts {
            for part in [&parts.stage, &parts.clock, &parts.playhead] {
                part.update(cx, |_, cx| cx.notify());
            }
        }
    }

    fn load_fonts(&mut self, cx: &mut Context<Self>) {
        let fonts = cx.background_executor().spawn(async { edit::fonts() });
        cx.spawn(async move |editor, cx| {
            let fonts = fonts.await;
            let _ = editor.update(cx, |editor: &mut Self, cx| {
                editor.fonts = Arc::new(fonts);
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows filters and the like on the first video of the edit, or on the newest clip.
    fn make_samples(&mut self, cx: &mut Context<Self>) {
        let mut footage = self
            .project
            .tracks
            .iter()
            .flat_map(|t| &t.items)
            .find_map(|item| match &item.content {
                Content::Video(v) if v.file.is_file() => Some(Footage {
                    file: v.file.clone(),
                    size: v.size,
                    full: v.full,
                    at: v.marks.first().map_or(v.from + v.span / 3, |mark| mark.at),
                }),
                _ => None,
            });
        if footage.is_none() {
            let all = store(cx).read(cx);
            let newest = all
                .clips()
                .map(|(_, clip)| clip)
                .find(|c| c.kind != library::Kind::Screenshot && c.file.is_file());
            footage = newest.map(|clip| Footage {
                file: clip.file.clone(),
                size: clip.size,
                full: Time::from(clip.length_ms) * 1000,
                at: Time::from(clip.length_ms) * 400,
            });
        }
        self.samples
            .update(cx, |samples, cx| samples.make(footage, cx));
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.keep();
        self.save(cx);
        if std::mem::take(&mut self.poster_due) {
            start::make_poster(self.id, &self.project, cx);
        }
        if let Some((engine, screen)) = self.engine.take().zip(self.screen.take()) {
            engine.pause();
            screen.close(engine, cx);
        }
        self.samples.update(cx, |samples, cx| samples.free(cx));
        self.shelf.stop_listening();
    }

    // ------------------------------------------------------------ changing the edit

    /// Changes the edit in one step that can be taken back.
    fn change(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut Project)) {
        self.keep();
        self.adjust(true, cx, act);
    }

    /// Changes the edit while something is dragged. All of it is one step, which ends with
    /// `done`.
    fn adjust(&mut self, done: bool, cx: &mut Context<Self>, act: impl FnOnce(&mut Project)) {
        self.before.get_or_insert_with(|| self.project.clone());
        act(Arc::make_mut(&mut self.project));
        let same = self.before.as_ref().is_some_and(|b| **b == *self.project);
        if done {
            self.keep();
            // Nothing to save, and no step to take back.
            if same {
                return cx.notify();
            }
        }
        self.changed(cx);
    }

    /// The same, but always starting from how it was before the drag.
    fn retry(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut Project)) {
        let before = self.before.get_or_insert_with(|| self.project.clone());
        self.project = before.clone();
        act(Arc::make_mut(&mut self.project));
        self.changed(cx);
    }

    /// Ends the change that is going on.
    fn keep(&mut self) {
        if let Some(before) = self
            .before
            .take()
            .filter(|before| **before != *self.project)
        {
            self.past.push(before);
            if self.past.len() > STEPS {
                self.past.remove(0);
            }
            self.future.clear();
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        let project = &self.project;
        self.chosen.retain(|&id| project.item(id).is_some());
        self.cut = self
            .cut
            .filter(|&id| project.item(id).is_some_and(|i| i.transition.is_some()));
        if let Some(engine) = &self.engine {
            engine.set_project(self.project.clone());
        }
        self.show_text(cx);
        self.set_loop();
        self.save_soon(cx);
        cx.notify();
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        self.keep();
        if let Some(before) = self.past.pop() {
            self.future
                .push(std::mem::replace(&mut self.project, before));
            self.changed(cx);
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        self.keep();
        if let Some(after) = self.future.pop() {
            self.past.push(std::mem::replace(&mut self.project, after));
            self.changed(cx);
        }
    }

    fn save_soon(&mut self, cx: &mut Context<Self>) {
        self.saved = false;
        let timer = cx.background_executor().timer(Duration::from_millis(800));
        self.saving = Some(cx.spawn(async move |editor, cx| {
            timer.await;
            let _ = editor.update(cx, |editor: &mut Self, cx| editor.save(cx));
        }));
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.saved, true) {
            return;
        }
        self.poster_due = true;
        let edit = Edit {
            id: self.id,
            name: self.project.name.clone(),
            created: self.created,
            changed: unix_time(),
            length_ms: (self.project.length() / 1000) as u32,
            size: (self.project.width, self.project.height),
        };
        if let Ok(body) = serde_json::to_string(&*self.project) {
            store(cx).update(cx, |s, cx| s.save_edit(&edit, &body, cx));
        }
        cx.notify();
    }

    // ------------------------------------------------------------ playback

    fn now(&self) -> Time {
        self.engine.as_ref().map_or(0, Preview::position)
    }

    fn seek(&mut self, time: Time, cx: &mut Context<Self>) {
        let time = time.clamp(0, self.project.length());
        if let Some(engine) = &self.engine {
            engine.seek(time);
        }
        self.moved_on(cx);
        // Keyframe buttons and values follow the playhead.
        if let Some(parts) = &self.parts {
            parts.inspector.update(cx, |_, cx| cx.notify());
        }
    }

    fn set_playing(&mut self, playing: bool, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else {
            return;
        };
        if playing && self.project.length() > 0 {
            engine.play();
        } else {
            engine.pause();
        }
        self.playing = playing && self.project.length() > 0;
        if !self.playing {
            self.rate = 1.;
            engine.set_rate(1.);
        }
        self.moved_on(cx);
        cx.notify();
    }

    /// Goes through the speeds like tape machines did: each press goes a step further.
    fn shuttle(&mut self, forward: bool, cx: &mut Context<Self>) {
        let way = if forward { 1. } else { -1. };
        let same = self.playing && self.rate * way > 0.;
        self.rate = if same {
            (self.rate * 2.).clamp(-8., 8.)
        } else {
            way
        };
        if let Some(engine) = &self.engine {
            engine.set_rate(self.rate);
            engine.play();
            self.playing = true;
        }
        cx.notify();
    }

    fn step(&mut self, frames: i64, cx: &mut Context<Self>) {
        if self.playing {
            self.set_playing(false, cx);
        }
        if let Some(engine) = &self.engine {
            engine.step(frames);
        }
        self.reveal_playhead(cx);
        self.moved_on(cx);
    }

    /// The edges of all items, for jumping between them.
    fn next_cut(&mut self, forward: bool, cx: &mut Context<Self>) {
        let now = self.now();
        let items = self.project.tracks.iter().flat_map(|t| &t.items);
        let edges = items.flat_map(|i| [i.start, i.end()]);
        let close = self.project.frame() / 2;
        let to = if forward {
            edges.filter(|&e| e > now + close).min()
        } else {
            edges.filter(|&e| e < now - close).max()
        };
        if let Some(to) = to {
            self.seek(to, cx);
            self.reveal_playhead(cx);
        }
    }

    /// Repeats the chosen items, or everything.
    fn set_loop(&self) {
        let around = self.repeat.then(|| {
            let chosen = self
                .project
                .tracks
                .iter()
                .flat_map(|t| &t.items)
                .filter(|i| self.chosen.contains(&i.id));
            let (from, to) =
                chosen.fold((Time::MAX, 0), |(a, b), i| (a.min(i.start), b.max(i.end())));
            if to > 0 {
                (from, to)
            } else {
                (0, self.project.length())
            }
        });
        if let Some(engine) = &self.engine {
            engine.set_loop(around);
        }
    }

    fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        (self.volume, self.muted) = (volume, volume == 0.);
        if let Some(engine) = &self.engine {
            engine.set_volume(volume * volume);
        }
        cx.notify();
    }

    fn toggle_sound(&mut self, cx: &mut Context<Self>) {
        self.muted = !self.muted;
        if let Some(engine) = &self.engine {
            engine.set_volume(if self.muted {
                0.
            } else {
                self.volume * self.volume
            });
        }
        cx.notify();
    }

    // ------------------------------------------------------------ choosing

    fn choose(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        self.keep();
        let before = self
            .chosen
            .first()
            .and_then(|&id| self.project.item(id))
            .map(|i| std::mem::discriminant(&i.content));
        self.chosen = ids;
        self.cut = None;
        let after = self
            .chosen
            .first()
            .and_then(|&id| self.project.item(id))
            .map(|i| std::mem::discriminant(&i.content));
        if before != after {
            self.tab = Tab::Main;
        }
        self.show_text(cx);
        self.set_loop();
        cx.notify();
    }

    /// The first chosen item.
    fn lead(&self) -> Option<&Item> {
        self.project.item(*self.chosen.first()?)
    }

    /// Puts the text of the chosen title into the field on the right.
    fn show_text(&mut self, cx: &mut Context<Self>) {
        let text = self.lead().and_then(|item| match &item.content {
            Content::Text(text) => Some((item.id, text.text.clone())),
            _ => None,
        });
        let changed = self.text_of != text.as_ref().map(|t| t.0);
        if let Some((id, text)) = text {
            self.text_of = Some(id);
            // While typing, the field is ahead of what is stored.
            if changed || self.text.read(cx).text() != text {
                self.text.update(cx, |field, cx| field.set_text(&text, cx));
            }
        } else {
            self.text_of = None;
        }
    }

    fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(id) = self.text_of else {
            return;
        };
        let known = self
            .project
            .item(id)
            .is_some_and(|i| matches!(&i.content, Content::Text(t) if t.text == text));
        if known {
            return;
        }
        let text = text.to_owned();
        // All that is typed in one go is one step.
        self.adjust(false, cx, |project| {
            if let Some(Content::Text(content)) = project.item_mut(id).map(|i| &mut i.content) {
                spread_words(content, &text);
                content.text = text;
            }
        });
    }

    // ------------------------------------------------------------ commands

    /// What a command is about: the chosen items, or whatever is under the playhead.
    fn targets(&self, now: Time) -> Vec<u64> {
        let under = |item: &&Item| item.start < now && now < item.end();
        let all = || {
            self.project
                .tracks
                .iter()
                .filter(|t| !t.locked)
                .flat_map(|t| &t.items)
        };
        let chosen: Vec<u64> = all()
            .filter(under)
            .filter(|i| self.chosen.contains(&i.id))
            .map(|i| i.id)
            .collect();
        if chosen.is_empty() && self.chosen.is_empty() {
            all().filter(under).map(|i| i.id).collect()
        } else {
            chosen
        }
    }

    fn split(&mut self, everything: bool, cx: &mut Context<Self>) {
        let now = self.now();
        let ids = if everything {
            let open = self.project.tracks.iter().filter(|t| !t.locked);
            open.flat_map(|t| &t.items).map(|i| i.id).collect()
        } else {
            self.project.with_group(&self.targets(now))
        };
        let mut made = Vec::new();
        self.change(cx, |project| made = project.split(&ids, now));
        if made.is_empty() {
            return overlay::note("scissors", "Move the playhead onto a clip to split it", cx);
        }
        if !self.chosen.is_empty() {
            self.choose(made, cx);
        }
    }

    /// Cuts everything off that lies before or after the playhead.
    fn trim_to_playhead(&mut self, start: bool, cx: &mut Context<Self>) {
        let now = self.now();
        let ids = self.project.with_group(&self.targets(now));
        if ids.is_empty() {
            return overlay::note("scissors", "Move the playhead onto a clip to trim it", cx);
        }
        let mut gone = 0;
        self.change(cx, |project| {
            for &id in &ids {
                let Some(item) = project.item(id) else {
                    continue;
                };
                if start {
                    gone = gone.max(now - item.start);
                }
                project.trim(id, start, now);
            }
        });
        // The gap before the clip closes, so what is played next is what was seen.
        if start && gone > 0 {
            self.adjust(true, cx, |project| {
                for track in project
                    .tracks
                    .iter_mut()
                    .filter(|t| t.items.iter().any(|i| ids.contains(&i.id)))
                {
                    track
                        .items
                        .iter_mut()
                        .filter(|i| i.start >= now)
                        .for_each(|i| i.start -= gone);
                }
            });
            self.join_last_steps();
            self.seek(now - gone, cx);
        }
    }

    /// Makes the last two steps one.
    fn join_last_steps(&mut self) {
        if self.past.len() >= 2 {
            self.past.pop();
        }
    }

    fn remove_chosen(&mut self, close: bool, cx: &mut Context<Self>) {
        if let Some(id) = self.cut {
            return self.change(cx, |project| {
                if let Some(item) = project.item_mut(id) {
                    item.transition = None;
                }
            });
        }
        let ids = self.unlocked(&self.project.with_group(&self.chosen));
        if !ids.is_empty() {
            self.change(cx, |project| project.remove(&ids, close));
        }
    }

    fn unlocked(&self, ids: &[u64]) -> Vec<u64> {
        let open = self.project.tracks.iter().filter(|t| !t.locked);
        open.flat_map(|t| &t.items)
            .map(|i| i.id)
            .filter(|id| ids.contains(id))
            .collect()
    }

    fn duplicate_chosen(&mut self, cx: &mut Context<Self>) {
        let ids = self.project.with_group(&self.chosen);
        let mut made = Vec::new();
        self.change(cx, |project| made = project.duplicate(&ids));
        self.choose(made, cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let ids = self.project.with_group(&self.chosen);
        let all = self.project.tracks.iter().enumerate();
        let items = all.flat_map(|(n, t)| t.items.iter().map(move |i| (n, i.clone())));
        let copied: Vec<_> = items.filter(|(_, i)| ids.contains(&i.id)).collect();
        if !copied.is_empty() {
            let text = format!("Copied {}", crate::format::count(copied.len(), "item"));
            overlay::note("copy", text, cx);
            self.copied = copied;
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let now = self.now();
        let copied = self.copied.clone();
        let Some(first) = copied.iter().map(|(_, i)| i.start).min() else {
            return;
        };
        let mut made = Vec::new();
        self.change(cx, |project| {
            let group = (copied.len() > 1).then(|| project.new_id());
            for (row, mut item) in copied {
                item.start += now - first;
                (item.group, item.transition) = (item.group.and(group), None);
                made.push(project.add(item, Some(row)));
            }
        });
        self.choose(made, cx);
    }

    fn add_marker(&mut self, cx: &mut Context<Self>) {
        let now = self.now();
        let frame = self.project.frame();
        self.change(cx, |project| {
            match project.markers.iter().position(|m| (m - now).abs() < frame) {
                Some(there) => drop(project.markers.remove(there)),
                None => project.markers.push(now),
            }
            project.markers.sort_unstable();
        });
    }

    /// Adds an item at a time, on a track or wherever there is room, and chooses it.
    fn insert(
        &mut self,
        mut item: Item,
        at: Option<(Option<usize>, Time)>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let now = self.now();
        let main = self.main_track();
        let first = self.project.length() == 0;
        let whole = self.x(self.project.length()) <= self.width;
        let film = matches!(item.content, Content::Video(_) | Content::Image(_));
        let mut id = 0;
        self.change(cx, |project| {
            id = match at {
                Some((Some(track), time)) => {
                    // Between two others there is room when those after it make way.
                    item.start = project.tracks[track].free_spot(time, item.length, &[]);
                    project.add(item, Some(track))
                }
                Some((None, time)) => {
                    item.start = time;
                    project.add_track(0);
                    project.add(item, Some(0))
                }
                // Footage continues the main track. Everything else goes on top of it, here.
                None if film => {
                    let track = main.unwrap_or_else(|| project.add_track(usize::MAX));
                    project.append(item, track)
                }
                None => {
                    item.start = now;
                    project.add(item, None)
                }
            };
        });
        self.choose(vec![id], cx);
        if first {
            self.make_samples(cx);
        }
        // Whoever saw all of it wants to go on seeing all of it.
        if whole && film {
            self.show_all(cx);
        }
        // Something that appears slowly is shown once it is there.
        if let Some(item) = self.project.item(id).filter(|i| !film && i.is_visual())
            && !self.playing
        {
            let there = item.start + item.enter.map_or(0, |m| m.length + SECOND / 30);
            if !(there..item.end()).contains(&now) {
                self.seek(there, cx);
            }
        }
        id
    }

    /// The lowest track with footage.
    fn main_track(&self) -> Option<usize> {
        let film = |t: &Track| {
            t.items
                .iter()
                .any(|i| matches!(i.content, Content::Video(_) | Content::Image(_)))
        };
        self.project
            .tracks
            .iter()
            .rposition(|t| film(t) && !t.locked)
    }

    /// Changes all chosen items the same way.
    fn change_chosen(&mut self, done: bool, cx: &mut Context<Self>, act: impl Fn(&mut Item)) {
        let ids = self.chosen.clone();
        self.adjust(done, cx, |project| {
            ids.iter().for_each(|&id| {
                if let Some(item) = project.item_mut(id) {
                    act(item);
                }
            });
        });
    }

    /// Adds files from the PC, one after the other.
    fn add_files(
        &mut self,
        files: Vec<std::path::PathBuf>,
        at: Option<(Option<usize>, Time)>,
        cx: &mut Context<Self>,
    ) {
        let known = cx.background_executor().spawn(async move {
            files
                .iter()
                .map(|file| start::file_item(file))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |editor, cx| {
            let items = known.await;
            let _ = editor.update(cx, |editor: &mut Self, cx| {
                let unknown = items.iter().filter(|i| i.is_none()).count();
                let mut at = at;
                for item in items.into_iter().flatten() {
                    let length = item.length;
                    let song = matches!(item.content, Content::Sound(_));
                    let id = editor.insert(item, at, cx);
                    at = at.map(|(track, time)| (track, time + length));
                    if song {
                        editor.find_beats(id, cx);
                    }
                }
                if unknown > 0 {
                    let text = format!("{} cannot be read", crate::format::count(unknown, "file"));
                    overlay::note("warning-circle-fill", text, cx);
                }
            });
        })
        .detach();
    }

    /// Looks for the beats of a song and marks them on its block.
    fn find_beats(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(Content::Sound(SoundClip {
            source: SoundSource::File(file, stream),
            ..
        })) = self.project.item(id).map(|i| &i.content)
        else {
            return;
        };
        let (file, stream) = (file.clone(), *stream);
        let found = cx
            .background_executor()
            .spawn(async move { edit::find_beats(&file, stream) });
        cx.spawn(async move |editor, cx| {
            let Ok(found) = found.await else {
                return;
            };
            let _ = editor.update(cx, |editor: &mut Self, cx| {
                // Not a step of its own: it only completes the one that added the song.
                let mut project = editor.project.clone();
                if let Some(Content::Sound(song)) = Arc::make_mut(&mut project)
                    .item_mut(id)
                    .map(|i| &mut i.content)
                {
                    song.beats = found.beats;
                }
                editor.project = project;
                editor.changed(cx);
            });
        })
        .detach();
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_playing(false, cx);
        self.keep();
        self.save(cx);
        crate::exports::ask_for_project(self.project.clone(), window, cx);
    }

    fn shelf_width(&self) -> f32 {
        if self.tool.is_some() { SHELF } else { 0. }
    }

    /// Height of the timeline with its toolbar. It never pushes the picture off a small window.
    fn timeline_height(&self, window: &Window) -> f32 {
        let height = f32::from(window.viewport_size().height);
        self.height.min(height - theme::TOP_BAR - 200.).max(160.)
    }

    /// How much room there is around the picture.
    fn stage_room(&self, window: &Window) -> (f32, f32) {
        let view = window.viewport_size();
        let (width, height) = (f32::from(view.width), f32::from(view.height));
        if self.whole {
            return (width, height);
        }
        let middle = (width - RAIL - self.shelf_width() - SIDE).max(100.);
        (
            middle,
            height - theme::TOP_BAR - self.timeline_height(window),
        )
    }

    fn toggle_whole(&mut self, cx: &mut Context<Self>) {
        self.whole = !self.whole;
        cx.notify();
    }

    /// Follows the mouse until its button is let go.
    fn drag_to(&mut self, mouse: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        match self.drag.clone() {
            Some(Drag::Stage(grip)) => self.pull_stage(grip, mouse, window, cx),
            Some(Drag::Divide { at, height }) => {
                let most = f32::from(window.viewport_size().height) - theme::TOP_BAR - 240.;
                self.height = (height + f32::from(at - mouse.y)).clamp(200., most.max(200.));
                cx.notify();
            }
            Some(drag) => self.pull_timeline(drag, mouse, window, cx),
            None => {}
        }
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        let drag = self.drag.take();
        match drag {
            Some(Drag::Scrub { resume: true }) => self.set_playing(true, cx),
            Some(Drag::Divide { .. }) => {
                let height = self.height;
                crate::store::set_prefs(cx, |all| all.window.timeline = height);
            }
            Some(Drag::Stage(_)) => self.stage_let_go(cx),
            Some(Drag::Move {
                ids,
                moved: false,
                lead,
                ..
            }) if ids.len() > 1 => {
                // A click without a drag chooses only this item.
                let group = self.project.with_group(&[lead]);
                self.choose(group, cx);
            }
            _ => {}
        }
        self.keep();
        (self.snapped, self.guides) = (None, (None, None));
        self.set_loop();
        cx.notify();
    }
}

enum Told {
    Picture,
    Stopped,
    Problem(String),
}

fn item_file(item: &Item) -> Option<&std::path::Path> {
    match &item.content {
        Content::Video(v) => Some(&v.file),
        Content::Image(p) => Some(&p.file),
        Content::Sound(SoundClip {
            source: SoundSource::File(file, _),
            ..
        }) => Some(file),
        _ => None,
    }
}

/// Gives the words of a changed caption the times of the ones before, spread evenly if their
/// number is different.
fn spread_words(content: &mut Text, text: &str) {
    if content.words.is_empty() {
        return;
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() == content.words.len() {
        for (word, text) in content.words.iter_mut().zip(words) {
            word.text = text.to_owned();
        }
        return;
    }
    let from = content.words[0].from;
    let to = content.words[content.words.len() - 1].to;
    let each = (to - from) / words.len().max(1) as Time;
    content.words = words
        .iter()
        .enumerate()
        .map(|(n, text)| {
            let start = from + each * n as Time;
            Word {
                from: start,
                to: start + each,
                text: (*text).to_owned(),
            }
        })
        .collect();
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = window.viewport_size();
        let (width, height) = (f32::from(view.width), f32::from(view.height));
        self.width = width;
        let Some(parts) = &self.parts else {
            return div().into_any_element();
        };
        let place = |part: &Entity<Part>, x: f32, y: f32, w: f32, h: f32| {
            let style = StyleRefinement::default().size_full();
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .child(AnyView::from(part.clone()).cached(style))
        };
        let shelf = self.shelf_width();
        let timeline = self.timeline_height(window);
        let upper = height - theme::TOP_BAR - timeline;
        let content = if self.whole {
            div()
                .size_full()
                .child(place(&parts.stage, 0., 0., width, height))
        } else {
            let middle = self.stage_room(window).0;
            div()
                .size_full()
                .child(place(&parts.top, 0., 0., width, theme::TOP_BAR))
                .child(place(&parts.shelf, 0., theme::TOP_BAR, RAIL + shelf, upper))
                .child(place(
                    &parts.stage,
                    RAIL + shelf,
                    theme::TOP_BAR,
                    middle,
                    upper,
                ))
                .child(place(
                    &parts.inspector,
                    width - SIDE,
                    theme::TOP_BAR,
                    SIDE,
                    upper,
                ))
                .child(place(&parts.toolbar, 0., height - timeline, width, TOOLS))
                .child(place(
                    &parts.clock,
                    width / 2. - 330.,
                    height - timeline,
                    200.,
                    TOOLS,
                ))
                .child(place(
                    &parts.tracks,
                    0.,
                    height - timeline + TOOLS,
                    width,
                    timeline - TOOLS,
                ))
                .child(place(
                    &parts.playhead,
                    tracks::HEAD,
                    height - timeline + TOOLS,
                    width - tracks::HEAD,
                    timeline - TOOLS,
                ))
                .child(
                    div()
                        .id("divider")
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(height - timeline - 3.))
                        .h(px(7.))
                        .cursor(CursorStyle::ResizeUpDown)
                        .hover(|s| s.bg(theme::accent().opacity(0.35)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|editor, event: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                editor.drag = Some(Drag::Divide {
                                    at: event.position.y,
                                    height: editor.height,
                                });
                                cx.notify();
                            }),
                        ),
                )
        };
        let follow = self.drag.is_some().then(|| {
            let (moved, ended) = (cx.entity(), cx.entity());
            crate::viewer::follow_mouse(
                move |at, window, cx| moved.update(cx, |editor, cx| editor.drag_to(at, window, cx)),
                move |_, cx| ended.update(cx, |editor, cx| editor.let_go(cx)),
            )
        });
        div()
            .id("editor")
            .key_context("Editor")
            .track_focus(&self.focus)
            .size_full()
            .bg(theme::back())
            // A click anywhere takes the keyboard away from a text field.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|editor, _, window, cx| window.focus(&editor.focus, cx)),
            )
            // A quick click can end before the timeline has begun to follow the mouse.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|editor, _, _, cx| {
                    if editor.drag.is_some() {
                        editor.let_go(cx);
                    }
                }),
            )
            .on_action(cx.listener(|e, _: &PlayPause, _, cx| e.set_playing(!e.playing, cx)))
            .on_action(cx.listener(|e, _: &Pause, _, cx| e.set_playing(false, cx)))
            .on_action(cx.listener(|e, _: &Faster, _, cx| e.shuttle(true, cx)))
            .on_action(cx.listener(|e, _: &Slower, _, cx| e.shuttle(false, cx)))
            .on_action(cx.listener(|e, _: &FrameBack, _, cx| e.step(-1, cx)))
            .on_action(cx.listener(|e, _: &FrameForward, _, cx| e.step(1, cx)))
            .on_action(cx.listener(|e, _: &SecondBack, _, cx| e.jump(-SECOND, cx)))
            .on_action(cx.listener(|e, _: &SecondForward, _, cx| e.jump(SECOND, cx)))
            .on_action(cx.listener(|e, _: &ToStart, _, cx| e.jump(Time::MIN / 4, cx)))
            .on_action(cx.listener(|e, _: &ToEnd, _, cx| e.jump(Time::MAX / 4, cx)))
            .on_action(cx.listener(|e, _: &PreviousCut, _, cx| e.next_cut(false, cx)))
            .on_action(cx.listener(|e, _: &NextCut, _, cx| e.next_cut(true, cx)))
            .on_action(cx.listener(|e, _: &Split, _, cx| e.split(false, cx)))
            .on_action(cx.listener(|e, _: &SplitAll, _, cx| e.split(true, cx)))
            .on_action(cx.listener(|e, _: &TrimStart, _, cx| e.trim_to_playhead(true, cx)))
            .on_action(cx.listener(|e, _: &TrimEnd, _, cx| e.trim_to_playhead(false, cx)))
            .on_action(cx.listener(|e, _: &Remove, _, cx| e.remove_chosen(false, cx)))
            .on_action(cx.listener(|e, _: &RemoveAndClose, _, cx| e.remove_chosen(true, cx)))
            .on_action(cx.listener(|e, _: &Duplicate, _, cx| e.duplicate_chosen(cx)))
            .on_action(cx.listener(|e, _: &Copy, _, cx| e.copy(cx)))
            .on_action(cx.listener(|e, _: &Cut, _, cx| {
                e.copy(cx);
                e.remove_chosen(false, cx);
            }))
            .on_action(cx.listener(|e, _: &Paste, _, cx| e.paste(cx)))
            .on_action(cx.listener(|e, _: &SelectAll, _, cx| {
                let all = e.project.tracks.iter().flat_map(|t| &t.items).map(|i| i.id);
                let all = all.collect();
                e.choose(all, cx);
            }))
            .on_action(cx.listener(|e, _: &Undo, _, cx| e.undo(cx)))
            .on_action(cx.listener(|e, _: &Redo, _, cx| e.redo(cx)))
            .on_action(cx.listener(|e, _: &AddMarker, _, cx| e.add_marker(cx)))
            .on_action(cx.listener(|e, _: &ZoomIn, _, cx| e.zoom_by(1.35, None, cx)))
            .on_action(cx.listener(|e, _: &ZoomOut, _, cx| e.zoom_by(1. / 1.35, None, cx)))
            .on_action(cx.listener(|e, _: &ShowAll, _, cx| e.show_all(cx)))
            .on_action(cx.listener(|_, _: &ToggleSnapping, _, cx| {
                crate::store::set_prefs(cx, |all| all.editor.snapping = !all.editor.snapping);
                cx.notify();
            }))
            .on_action(cx.listener(|e, _: &ToggleLoop, _, cx| e.toggle_loop(cx)))
            .on_action(cx.listener(|e, _: &Whole, _, cx| e.toggle_whole(cx)))
            .on_action(cx.listener(|e, _: &Shortcuts, window, cx| e.show_shortcuts(window, cx)))
            .on_action(cx.listener(|e, _: &Export, window, cx| e.export(window, cx)))
            .on_action(cx.listener(|e, _: &Close, _window, cx| {
                if e.whole {
                    e.toggle_whole(cx);
                } else if !e.chosen.is_empty() || e.cut.is_some() {
                    e.choose(Vec::new(), cx);
                }
            }))
            .child(content)
            .children(follow)
            .into_any_element()
    }
}

#[cfg(feature = "testing")]
impl Editor {
    pub fn describe(&self) -> String {
        let tracks: Vec<String> = self
            .project
            .tracks
            .iter()
            .map(|t| {
                let items = t.items.iter().map(|i| {
                    let kind = match &i.content {
                        Content::Video(_) => "video",
                        Content::Image(_) => "image",
                        Content::Text(_) => "text",
                        Content::Shape(_) => "shape",
                        Content::Area(_) => "area",
                        Content::Sound(_) => "sound",
                        Content::Effect(_) => "effect",
                    };
                    let chosen = if self.chosen.contains(&i.id) { "*" } else { "" };
                    format!(
                        "{chosen}{kind} {:.2}+{:.2}",
                        i.start as f64 / 1e6,
                        i.length as f64 / 1e6
                    )
                });
                format!("[{}]", items.collect::<Vec<_>>().join(", "))
            })
            .collect();
        format!(
            "at {:.3} of {:.2}, playing {}, steps {}/{}, zoom {:.1}, saved {}, {}",
            self.now() as f64 / 1e6,
            self.project.length() as f64 / 1e6,
            self.playing,
            self.past.len(),
            self.future.len(),
            self.zoom,
            self.saved,
            tracks.join(" ")
        )
    }
}
