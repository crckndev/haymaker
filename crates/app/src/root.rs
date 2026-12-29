//! The window: what it knows, what can be done in it, and where its parts go.

use crate::grid::{Grid, Scroll};
use crate::open_clip::OpenClip;
use crate::overlay::{Menu, Note};
use crate::pictures::Pictures;
use crate::text_field::{Changed, Done, Leave, TextField};
use crate::theme::{self, symbol};
use gpu::Gpu;
use gpui::prelude::*;
use gpui::*;
use gpui_renderer_d3d11::adapter_luid;
use library::{Clip, Library, Match};
use media::VideoReader;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

actions!(
    window,
    [
        Search,
        Back,
        Undo,
        Open,
        Favorite,
        Trash,
        Up,
        Down,
        Left,
        Right,
        NextControl,
        PreviousControl,
        PlayPause,
        StepBack,
        StepForward,
        KeepFromHere,
        KeepToHere,
        Fullscreen
    ]
);

pub fn bind_keys(cx: &mut App) {
    let (library, player) = (Some("Library"), Some("Player"));
    cx.bind_keys([
        KeyBinding::new("ctrl-f", Search, None),
        KeyBinding::new("escape", Back, None),
        KeyBinding::new("ctrl-z", Undo, None),
        KeyBinding::new("tab", NextControl, None),
        KeyBinding::new("shift-tab", PreviousControl, None),
        KeyBinding::new("up", Up, library),
        KeyBinding::new("down", Down, library),
        KeyBinding::new("left", Left, library),
        KeyBinding::new("right", Right, library),
        KeyBinding::new("enter", Open, library),
        KeyBinding::new("f", Favorite, library),
        KeyBinding::new("delete", Trash, library),
        KeyBinding::new("space", PlayPause, player),
        KeyBinding::new("k", PlayPause, player),
        KeyBinding::new("left", Left, player),
        KeyBinding::new("right", Right, player),
        KeyBinding::new("shift-left", StepBack, player),
        KeyBinding::new("shift-right", StepForward, player),
        KeyBinding::new("i", KeepFromHere, player),
        KeyBinding::new("o", KeepToHere, player),
        KeyBinding::new("f", Favorite, player),
        KeyBinding::new("delete", Trash, player),
        KeyBinding::new("f11", Fullscreen, player),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Library,
    Favorites,
    Editor,
    Settings,
}

impl Section {
    fn name(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Favorites => "Favorites",
            Self::Editor => "Editor",
            Self::Settings => "Settings",
        }
    }
}

#[derive(Clone, Default)]
pub struct Options {
    /// Where the clips and their list are.
    pub folder: Option<PathBuf>,
    /// Never open a sound device.
    pub silent: bool,
}

/// The clip under the mouse, and how far across its picture the mouse is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hover {
    pub clip: i64,
    pub at: f32,
}

pub struct Root {
    pub library: Option<Library>,
    /// Everything in the library, newest match first.
    matches: Vec<Match>,
    /// What the section and the search leave of it.
    pub shown: Rc<Vec<Match>>,
    pub section: Section,
    section_since: Instant,
    pub search: Entity<TextField>,
    pub focus: FocusHandle,
    pub symbols: &'static str,
    pub text: &'static str,

    pub pictures: Pictures,
    pub grid: Grid,
    pub scroll: Scroll,
    pub hover: Option<Hover>,
    /// Chosen with the keyboard.
    pub selected: Option<i64>,
    pub menu: Option<Menu>,
    pub note: Option<Note>,

    pub open: Option<OpenClip>,
    pub silent: bool,
    gpu: Option<Gpu>,
    /// Something moves, so another frame is needed.
    pub moving: bool,
    #[cfg(feature = "testing")]
    pretend_fullscreen: bool,
}

impl Root {
    pub fn new(options: Options, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let installed = cx.text_system().all_font_names();
        let search = cx.new(|cx| TextField::new("Search", cx));
        cx.subscribe(&search, |root, field, _: &Changed, cx| {
            let listed = matches!(root.section, Section::Library | Section::Favorites);
            if !listed && !field.read(cx).text().is_empty() {
                root.section = Section::Library;
            }
            root.scroll.jump(0.);
            root.selected = None;
            root.refresh(cx);
        })
        .detach();
        let library = options
            .folder
            .filter(|folder| folder.is_dir())
            .and_then(|folder| Library::open(&folder).ok());
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut root = Self {
            library,
            matches: Vec::new(),
            shown: Rc::default(),
            section: Section::Library,
            section_since: Instant::now(),
            search,
            focus,
            symbols: theme::symbol_font(&installed),
            text: theme::text_font(&installed),
            pictures: Pictures::default(),
            grid: Grid::new(1., std::iter::empty()),
            scroll: Scroll::default(),
            hover: None,
            selected: None,
            menu: None,
            note: None,
            open: None,
            silent: options.silent,
            gpu: None,
            moving: false,
            #[cfg(feature = "testing")]
            pretend_fullscreen: false,
        };
        root.reload(cx);
        root.prepare_gpu(cx);
        root
    }

    /// Sets up the graphics card and has Windows load its video decoder, so that the first clip
    /// opens as fast as the ones after it.
    fn prepare_gpu(&self, cx: &mut Context<Self>) {
        let newest = self.matches.first().and_then(|m| m.clips.first());
        let newest = newest.map(|clip| clip.file.clone());
        let start = async move {
            let gpu = adapter_luid().and_then(|id| Gpu::for_luid(id).ok())?;
            if let Some(file) = newest {
                let _ = VideoReader::open(&gpu, &file).and_then(|mut reader| reader.read());
            }
            Some(gpu)
        };
        let ready = cx.background_executor().spawn(start);
        cx.spawn(async move |root, cx| {
            let gpu = ready.await;
            let _ = root.update(cx, |root, _| root.gpu = root.gpu.take().or(gpu));
        })
        .detach();
    }

    /// Reads the library again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let read = self.library.as_ref().map(Library::matches);
        self.matches = read.and_then(Result::ok).unwrap_or_default();
        self.refresh(cx);
    }

    /// Works out what to show after anything changed.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let text = self.search.read(cx).text();
        let found = library::filter(&self.matches, &text);
        self.shown = Rc::new(if self.section == Section::Favorites {
            let favorites = found.into_iter().map(|mut m| {
                m.clips.retain(|clip| clip.favorite);
                m
            });
            favorites.filter(|m| !m.clips.is_empty()).collect()
        } else {
            found
        });
        self.hover = None;
        cx.notify();
    }

    pub fn find(&self, clip: i64) -> Option<(&Match, &Clip)> {
        let mut all = self
            .matches
            .iter()
            .flat_map(|m| m.clips.iter().map(move |c| (m, c)));
        all.find(|(_, c)| c.id == clip)
    }

    /// Changes a clip everywhere the window keeps it. Storing the change is up to the caller.
    pub fn edit(&mut self, clip: i64, change: impl Fn(&mut Clip), cx: &mut Context<Self>) {
        let clips = self.matches.iter_mut().flat_map(|m| &mut m.clips);
        clips.filter(|c| c.id == clip).for_each(&change);
        if let Some(open) = self.open.as_mut().filter(|open| open.clip.id == clip) {
            change(&mut open.clip);
        }
        self.refresh(cx);
    }

    pub fn toggle_favorite(&mut self, clip: i64, cx: &mut Context<Self>) {
        let Some(favorite) = self.find(clip).map(|(_, c)| !c.favorite) else {
            return;
        };
        let saved = self
            .library
            .as_ref()
            .map(|l| l.set_favorite(clip, favorite));
        if self.saved(saved, cx) {
            self.edit(clip, |c| c.favorite = favorite, cx);
        }
    }

    pub fn trash(&mut self, clip: i64, window: &mut Window, cx: &mut Context<Self>) {
        let trashed = self.library.as_ref().map(|l| l.trash(clip, unix_time()));
        if !self.saved(trashed, cx) {
            return;
        }
        if self.open.is_some() {
            self.close_clip(window, cx);
        }
        self.selected = None;
        self.reload(cx);
        self.show_note("Moved to trash", Some(clip), cx);
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(clip) = self.note.as_ref().and_then(|note| note.undo) else {
            return;
        };
        let restored = self.library.as_ref().map(|l| l.restore(clip));
        if self.saved(restored, cx) {
            self.note = None;
            self.reload(cx);
        }
    }

    /// Tells the user when a change could not be stored.
    pub fn saved(&mut self, result: Option<library::Result<()>>, cx: &mut Context<Self>) -> bool {
        if let Some(Ok(())) = result {
            return true;
        }
        self.show_note("That change could not be saved", None, cx);
        false
    }

    /// The device that decodes video. It has to be on the GPU that draws the window.
    pub fn gpu(&mut self) -> Option<Gpu> {
        if self.gpu.is_none() {
            self.gpu = adapter_luid().and_then(|id| Gpu::for_luid(id).ok());
        }
        self.gpu.clone()
    }

    pub fn go_to(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_some() {
            self.close_clip(window, cx);
        }
        self.menu = None;
        if self.section != section {
            self.section = section;
            self.section_since = Instant::now();
            self.selected = None;
            self.scroll.jump(0.);
            self.refresh(cx);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        } else if self.is_fullscreen(window) {
            self.toggle_fullscreen(window, cx);
        } else if self.open.is_some() {
            self.close_clip(window, cx);
        } else if self.selected.take().is_some() {
            cx.notify();
        } else {
            self.search.update(cx, |field, cx| field.set_text("", cx));
        }
    }

    pub fn is_fullscreen(&self, window: &Window) -> bool {
        #[cfg(feature = "testing")]
        if self.pretend_fullscreen {
            return true;
        }
        window.is_fullscreen()
    }

    pub fn toggle_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A test window that is out of sight would jump onto a monitor.
        #[cfg(feature = "testing")]
        if crate::testing::is_out_of_sight(window) {
            self.pretend_fullscreen = !self.pretend_fullscreen;
            return cx.notify();
        }
        window.toggle_fullscreen();
        cx.notify();
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let item = |section: Section| {
            let current = self.section == section;
            div()
                .id(section.name())
                .role(Role::Button)
                .aria_label(section.name())
                .aria_selected(current)
                .tab_index(2)
                .py(px(7.))
                .text_size(px(14.))
                .text_color(if current {
                    theme::text()
                } else {
                    theme::text_muted()
                })
                .hover(|s| s.text_color(theme::text()))
                .focus_visible(|s| s.text_color(theme::text()).underline())
                .cursor_pointer()
                .child(section.name())
                .on_click(cx.listener(move |root, _, window, cx| root.go_to(section, window, cx)))
        };
        // The recorder is not part of this window yet, so nothing can be recording.
        let state = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pb(px(7.))
            .text_size(px(12.))
            .text_color(theme::text_muted())
            .child(div().size(px(7.)).rounded_full().bg(theme::text_faint()))
            .child("Not recording");
        div()
            .absolute()
            .left_0()
            .top(px(theme::TOP_BAR))
            .bottom_0()
            .w(px(theme::SIDEBAR))
            .pl(px(theme::GUTTER))
            .pb(px(20.))
            .flex()
            .flex_col()
            .items_start()
            .child(item(Section::Library))
            .child(item(Section::Favorites))
            .child(item(Section::Editor))
            .child(div().flex_1())
            .child(state)
            .child(item(Section::Settings))
    }

    fn top_bar(&self, growth: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let drag = || div().h_full().window_control_area(WindowControlArea::Drag);
        let playing = self.open.as_ref().is_some_and(|open| !open.closing);
        let left = if playing {
            div().child(
                div()
                    .id("back")
                    .role(Role::Button)
                    .aria_label("Back to the library")
                    .tab_index(1)
                    .h_full()
                    .pr(px(20.))
                    .flex()
                    .items_center()
                    .opacity(growth)
                    .text_color(theme::text_muted())
                    .hover(|s| s.text_color(theme::text()))
                    .focus_visible(|s| s.text_color(theme::text()).underline())
                    .cursor_pointer()
                    .child("Back")
                    .on_click(cx.listener(|root, _, window, cx| root.close_clip(window, cx))),
            )
        } else {
            let empty = self.search.read(cx).text().is_empty();
            let clear = div()
                .id("clear")
                .role(Role::Button)
                .aria_label("Clear search")
                .px(px(6.))
                .font_family(self.symbols)
                .text_size(px(10.))
                .text_color(theme::text_muted())
                .hover(|s| s.text_color(theme::text()))
                .cursor_pointer()
                .child(symbol::CLEAR)
                .on_click(cx.listener(|root, _, _, cx| {
                    root.search.update(cx, |field, cx| field.set_text("", cx));
                }));
            div()
                .w(px(340.))
                .items_center()
                .gap(px(9.))
                .opacity(1. - growth)
                .child(
                    div()
                        .font_family(self.symbols)
                        .text_size(px(14.))
                        .text_color(theme::text_muted())
                        .child(symbol::SEARCH),
                )
                .child(self.search.clone())
                .when(!empty, |field| field.child(clear))
        };
        let button = |area: WindowControlArea, glyph: &'static str, name: &'static str| {
            div()
                .id(name)
                .role(Role::Button)
                .aria_label(name)
                .w(px(46.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .font_family(self.symbols)
                .text_size(px(10.))
                .text_color(theme::text_muted())
                .hover(|s| s.bg(theme::control()).text_color(theme::text()))
                .active(|s| s.bg(theme::control_hover()))
                .window_control_area(area)
                .child(glyph)
        };
        let (size, size_name) = if window.is_maximized() {
            (symbol::RESTORE, "Restore")
        } else {
            (symbol::MAXIMIZE, "Maximize")
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(theme::TOP_BAR))
            .flex()
            .child(drag().w(px(theme::SIDEBAR)))
            .child(left.h_full().flex().flex_none())
            .child(drag().flex_1())
            .child(button(WindowControlArea::Min, symbol::MINIMIZE, "Minimize"))
            .child(button(WindowControlArea::Max, size, size_name))
            .child(button(WindowControlArea::Close, symbol::CLOSE, "Close"))
    }

    fn page(&mut self, view: (f32, f32), window: &mut Window, cx: &mut Context<Self>) -> Div {
        let fade = theme::progress(self.section_since, theme::FADE);
        self.moving |= fade < 1.;
        let page = match self.section {
            Section::Library | Section::Favorites => self.library_page(view, window, cx),
            Section::Editor => plain_page("Editor", "Not built yet."),
            Section::Settings => plain_page("Settings", "Not built yet."),
        };
        page.opacity(fade)
    }
}

/// A page with nothing but a heading and a sentence.
pub fn plain_page(heading: impl Into<SharedString>, text: impl Into<SharedString>) -> Div {
    div()
        .pt(px(8.))
        .pl(px(theme::BLEED))
        .child(
            div()
                .text_size(px(17.))
                .line_height(px(24.))
                .font_weight(FontWeight::MEDIUM)
                .child(heading.into()),
        )
        .child(
            div()
                .mt(px(6.))
                .text_color(theme::text_muted())
                .child(text.into()),
        )
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let view = (f32::from(size.width), f32::from(size.height));
        self.moving = false;
        self.pictures.trim(window);

        let growth = self.growth(cx);
        let fullscreen = self.open.is_some() && self.is_fullscreen(window);
        let page = (growth < 0.5).then(|| {
            self.page(view, window, cx)
                .absolute()
                .left(px(theme::SIDEBAR - theme::BLEED))
                .top(px(theme::TOP_BAR))
                .w(px(view.0 - theme::SIDEBAR + theme::BLEED))
                .h(px(view.1 - theme::TOP_BAR))
                .overflow_hidden()
        });
        let player = self.player(view, growth, window, cx);
        let context = if player.is_some() {
            "Player"
        } else {
            "Library"
        };
        let content = div()
            .id("content")
            .absolute()
            .size_full()
            .track_focus(&self.focus)
            .key_context(context)
            .on_action(cx.listener(Self::library_up))
            .on_action(cx.listener(Self::library_down))
            .on_action(cx.listener(Self::go_left))
            .on_action(cx.listener(Self::go_right))
            .on_action(cx.listener(Self::open_selected))
            .on_action(cx.listener(Self::favorite_current))
            .on_action(cx.listener(Self::trash_current))
            .on_action(cx.listener(Self::play_pause))
            .on_action(cx.listener(Self::step_back))
            .on_action(cx.listener(Self::step_forward))
            .on_action(cx.listener(Self::keep_from_here))
            .on_action(cx.listener(Self::keep_to_here))
            .on_action(cx.listener(|root, _: &Fullscreen, window, cx| {
                root.toggle_fullscreen(window, cx);
            }))
            // The library is gone before the controls arrive, so they never show through.
            .children(page.map(|page| page.opacity((1. - growth * 2.).max(0.))))
            .children(player);
        let menu = self.menu_box(view, cx);
        let note = self.note_box(cx);

        let root = div()
            .relative()
            .size_full()
            .bg(theme::window())
            .text_color(theme::text())
            .font_family(self.text)
            .text_size(px(13.))
            .line_height(px(18.))
            .on_action(cx.listener(Self::back))
            .on_action(cx.listener(|root, _: &Leave, window, cx| {
                window.focus(&root.focus, cx);
            }))
            .on_action(cx.listener(|root, _: &Done, window, cx| {
                window.focus(&root.focus, cx);
                root.select(0, 0, window, cx);
            }))
            .on_action(cx.listener(|root, _: &Search, window, cx| {
                if root.open.is_some() {
                    root.close_clip(window, cx);
                }
                window.focus(&root.search.focus_handle(cx), cx);
            }))
            .on_action(cx.listener(|root, _: &Undo, _, cx| root.undo(cx)))
            .on_action(|_: &NextControl, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousControl, window, cx| window.focus_prev(cx))
            .child(content)
            .when(!fullscreen, |root| {
                root.child(self.sidebar(cx))
                    .child(self.top_bar(growth, window, cx))
            })
            .children(menu)
            .children(note);
        if self.moving && !cx.reduce_motion() {
            window.request_animation_frame();
        }
        root
    }
}

pub fn unix_time() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or(Duration::ZERO).as_secs() as i64
}

#[cfg(feature = "testing")]
impl Root {
    /// One line about what the window is doing.
    pub fn describe(&self) -> String {
        let clips: usize = self.shown.iter().map(|m| m.clips.len()).sum();
        let open = self.open.as_ref().map(OpenClip::describe);
        format!(
            "{:?}, {clips} clips, scroll {:.1}, hover {:?}, selected {:?}, open {open:?}",
            self.section,
            self.scroll.at(),
            self.hover,
            self.selected,
        )
    }
}
