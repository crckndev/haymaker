//! The frame around every page: the icon rail, the bar on top, and going from place to place.

use crate::albums::AlbumsPage;
use crate::controls::{Button, icon, keycap, ring};
use crate::edits::EditsPage;
use crate::home::HomePage;
use crate::library_page::LibraryPage;
use crate::motion::{self, LIVELY, SLOW, SMOOTH, scaled};
use crate::overlay::{self, Overlay};
use crate::settings_page::SettingsPage;
use crate::stats::StatsPage;
use crate::store::{prefs, prefs_entity, store};
use crate::text_field::{Changed, Done, Leave, TextField};
use crate::viewer::Viewer;
use crate::{editor, exports, format, panel, pictures, place, recorder, theme, welcome};
use gpui::prelude::*;
use gpui::*;
use serde::{Deserialize, Serialize};
use std::rc::Rc;

actions!(
    window,
    [
        Search,
        Back,
        Forward,
        Close,
        NextControl,
        PreviousControl,
        Undo,
        Refresh,
        ShowHome,
        ShowLibrary,
        ShowAlbums,
        ShowEdits,
        ShowStats,
        ShowSettings,
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-f", Search, None),
        KeyBinding::new("ctrl-k", Search, Some("Shell")),
        KeyBinding::new("/", Search, Some("Shell && !TextField")),
        KeyBinding::new("alt-left", Back, None),
        KeyBinding::new("alt-right", Forward, None),
        KeyBinding::new("escape", Close, None),
        KeyBinding::new("alt-home", ShowHome, None),
        KeyBinding::new("f5", Refresh, None),
        KeyBinding::new("ctrl-1", ShowHome, None),
        KeyBinding::new("ctrl-2", ShowLibrary, None),
        KeyBinding::new("ctrl-3", ShowAlbums, None),
        KeyBinding::new("ctrl-4", ShowEdits, None),
        KeyBinding::new("ctrl-5", ShowStats, None),
        KeyBinding::new("ctrl-6", ShowSettings, None),
        KeyBinding::new("ctrl-,", ShowSettings, None),
        KeyBinding::new("tab", NextControl, None),
        KeyBinding::new("shift-tab", PreviousControl, None),
    ]);
}

/// Where the window is.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Home,
    Library,
    Albums,
    Album(i64),
    Edits,
    Stats,
    Settings,
    /// A clip, and the list it was opened from.
    Clip(i64, Rc<Vec<i64>>),
    /// A saved edit.
    Editor(i64),
}

impl Place {
    pub fn clip(id: i64) -> Self {
        Self::Clip(id, Rc::default())
    }

    /// Its line on the rail. Places that are deeper inside come after all of them.
    fn line(&self) -> usize {
        match self {
            Self::Home => 0,
            Self::Library => 1,
            Self::Albums => 2,
            Self::Edits => 3,
            Self::Stats => 4,
            Self::Settings => 5,
            Self::Album(_) | Self::Clip(..) | Self::Editor(_) => 6,
        }
    }
}

struct Handle(WeakEntity<Shell>);

impl Global for Handle {}

/// What the window should show when it opens. A second start of the program hands this over to
/// the window that is open already.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Open {
    /// "library", "settings" and so on.
    pub page: Option<String>,
    pub clip: Option<i64>,
    pub edit: Option<i64>,
}

impl Open {
    pub fn page(name: &str) -> Self {
        Self {
            page: Some(name.into()),
            ..Self::default()
        }
    }

    /// The same as arguments for the program.
    pub fn arguments(&self) -> Vec<String> {
        let page = self.page.clone().map(|p| ["--page".into(), p]);
        let clip = self.clip.map(|id| ["--clip".into(), id.to_string()]);
        let edit = self.edit.map(|id| ["--edit".into(), id.to_string()]);
        [page, clip, edit].into_iter().flatten().flatten().collect()
    }

    fn place(&self) -> Option<Place> {
        let page = self.page.as_deref().and_then(|name| {
            Some(match name {
                "home" => Place::Home,
                "library" => Place::Library,
                "albums" => Place::Albums,
                "editor" => Place::Edits,
                "stats" => Place::Stats,
                "settings" => Place::Settings,
                _ => return None,
            })
        });
        let clip = self.clip.map(Place::clip);
        clip.or(self.edit.map(Place::Editor)).or(page)
    }
}

impl From<&Place> for Open {
    fn from(place: &Place) -> Self {
        match place {
            Place::Clip(id, _) => Self {
                clip: Some(*id),
                ..Self::default()
            },
            Place::Editor(id) => Self {
                edit: Some(*id),
                ..Self::default()
            },
            Place::Home => Self::page("home"),
            Place::Library => Self::page("library"),
            Place::Albums | Place::Album(_) => Self::page("albums"),
            Place::Edits => Self::page("editor"),
            Place::Stats => Self::page("stats"),
            Place::Settings => Self::page("settings"),
        }
    }
}

/// Whether this is the large window, and not the panel over a game.
pub fn is_open(cx: &App) -> bool {
    cx.try_global::<Handle>().is_some()
}

/// Shows what someone asked for from outside.
pub fn open(wanted: &Open, window: &mut Window, cx: &mut App) {
    if let Some(place) = wanted.place() {
        go(place, window, cx);
    }
}

/// Goes to a place, from anywhere.
pub fn go(place: Place, window: &mut Window, cx: &mut App) {
    if !is_open(cx) {
        return panel::open_window(&Open::from(&place), window, cx);
    }
    with(window, cx, move |shell, window, cx| {
        shell.go(place, None, window, cx)
    });
}

pub fn open_clip(
    id: i64,
    list: Rc<Vec<i64>>,
    from: Option<Bounds<Pixels>>,
    window: &mut Window,
    cx: &mut App,
) {
    let place = Place::Clip(id, list);
    if !is_open(cx) {
        return go(place, window, cx);
    }
    with(window, cx, move |shell, window, cx| {
        shell.go(place, from, window, cx)
    });
}

/// Starts a new edit with these clips, one after the other.
pub fn edit_clips(clips: &[i64], window: &mut Window, cx: &mut App) {
    if let Some(edit) = editor::new_edit(clips, cx) {
        go(Place::Editor(edit), window, cx);
    }
}

pub fn go_back(window: &mut Window, cx: &mut App) {
    with(window, cx, |shell, window, cx| shell.back(window, cx));
}

pub fn search_for(text: String, window: &mut Window, cx: &mut App) {
    if !is_open(cx) {
        return go(Place::Library, window, cx);
    }
    with(window, cx, move |shell, window, cx| {
        shell
            .search
            .update(cx, |field, cx| field.set_text(&text, cx));
        shell.go(Place::Library, None, window, cx);
    });
}

fn with(
    window: &mut Window,
    cx: &mut App,
    act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
) {
    let shell = cx.global::<Handle>().0.clone();
    // Whoever asks may be in the middle of its own update.
    window.defer(cx, move |window, cx| {
        let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
    });
}

pub struct Shell {
    place: Place,
    /// When this place was entered, on the clock for movements.
    since: f64,
    begun: bool,
    /// The side that the page comes from.
    from: (f32, f32),
    /// The page that was there before, while it fades away.
    before: Option<Place>,
    past: Vec<Place>,
    future: Vec<Place>,
    pub search: Entity<TextField>,
    focus: FocusHandle,
    overlay: Entity<Overlay>,
    symbols: &'static str,
    text: &'static str,

    home: Entity<HomePage>,
    library: Entity<LibraryPage>,
    albums: Entity<AlbumsPage>,
    edits: Entity<EditsPage>,
    stats: Entity<StatsPage>,
    settings: Entity<SettingsPage>,
    viewer: Option<Entity<Viewer>>,
    editor: Option<Entity<editor::Editor>>,
}

impl Shell {
    pub fn new(silent: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let installed = cx.text_system().all_font_names();
        let text = theme::text_font(&installed);
        let overlay = overlay::install(text, cx);
        cx.set_global(Handle(cx.weak_entity()));
        cx.set_global(crate::viewer::Silent(silent));
        let exports = exports::install(cx);
        cx.observe(&exports, |_, _, cx| cx.notify()).detach();
        window.on_window_should_close(cx, |window, cx| {
            if !exports::is_busy(cx) {
                return true;
            }
            overlay::confirm(
                "Stop the export?",
                "A video is still being made. If you close the window now, it is lost.",
                "Stop and close",
                |window, _| window.remove_window(),
                window,
                cx,
            );
            false
        });
        let search = cx.new(|cx| TextField::new("Search clips, maps, weapons…", cx));
        cx.subscribe_in(&search, window, |shell, field, _: &Changed, window, cx| {
            let text = field.read(cx).text();
            shell.library.update(cx, |page, cx| page.search(&text, cx));
            if !text.is_empty() && shell.place != Place::Library {
                shell.go(Place::Library, None, window, cx);
                window.focus(&shell.search.focus_handle(cx), cx);
            }
        })
        .detach();
        cx.observe(&store(cx), |_, _, cx| cx.notify()).detach();
        // The panel over a game may have changed something meanwhile.
        cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                store(cx).update(cx, |s, cx| s.catch_up(cx));
            }
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let newest = store(cx)
            .read(cx)
            .clips()
            .next()
            .map(|(_, c)| c.file.clone());
        crate::graphics::prepare(newest, cx);
        recorder::connect(cx);
        crate::news::install(cx);
        place::watch(window, cx);
        cx.observe(&recorder::recorder(cx), |_, _, cx| cx.notify())
            .detach();
        if prefs_entity(cx).read(cx).fresh {
            window.defer(cx, welcome::open);
        }
        Self {
            place: Place::Home,
            since: motion::now(),
            begun: false,
            from: (0., 26.),
            before: None,
            past: Vec::new(),
            future: Vec::new(),
            search,
            focus,
            overlay,
            symbols: theme::symbol_font(&installed),
            text,
            home: cx.new(HomePage::new),
            library: cx.new(LibraryPage::new),
            albums: cx.new(AlbumsPage::new),
            edits: cx.new(EditsPage::new),
            stats: cx.new(StatsPage::new),
            settings: cx.new(|cx| SettingsPage::new(window, cx)),
            viewer: None,
            editor: None,
        }
    }

    fn go(
        &mut self,
        place: Place,
        from: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.place == place {
            return;
        }
        // Paging through clips is one step back, not one per clip.
        let paging = matches!((&self.place, &place), (Place::Clip(..), Place::Clip(..)));
        if !paging {
            self.past.push(self.place.clone());
        }
        self.future.clear();
        self.enter(place, from, window, cx);
    }

    fn enter(
        &mut self,
        place: Place,
        from: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::graphics::leave(None, cx);
        if let Some(editor) = self.editor.take() {
            editor.update(cx, |editor, cx| editor.close(cx));
        }
        window.focus(&self.focus, cx);
        match &place {
            Place::Clip(id, list) => {
                let viewer = Viewer::open(*id, list.clone(), from, self.viewer.take(), window, cx);
                self.viewer = viewer;
                if self.viewer.is_none() {
                    self.past.pop();
                    return;
                }
            }
            Place::Editor(id) => {
                self.viewer = self.closed_viewer(cx);
                self.editor = editor::Editor::open(*id, window, cx);
                if self.editor.is_none() {
                    self.past.pop();
                    return;
                }
            }
            Place::Album(id) => {
                let id = *id;
                self.albums.update(cx, |page, cx| page.show(Some(id), cx));
                self.viewer = self.closed_viewer(cx);
            }
            Place::Albums => {
                self.albums.update(cx, |page, cx| page.show(None, cx));
                self.viewer = self.closed_viewer(cx);
            }
            _ => self.viewer = self.closed_viewer(cx),
        }
        // Pages come from where they are on the rail, and from the right if they are inside of
        // the one before.
        let (old, new) = (self.place.line(), place.line());
        let from = match (old == 6, new == 6) {
            (_, true) => (34., 0.),
            (true, false) => (-34., 0.),
            _ if new < old => (0., -28.),
            _ => (0., 28.),
        };
        self.before = Some(std::mem::replace(&mut self.place, place));
        self.arrive(from, cx);
        cx.notify();
    }

    fn arrive(&mut self, from: (f32, f32), cx: &mut Context<Self>) {
        (self.since, self.from) = (motion::now(), from);
        let page = self
            .page(&self.place)
            .map_or(cx.entity_id(), |page| page.entity_id());
        motion::enter(page, from, cx);
    }

    /// The page of a place, unless it is a clip or an edit.
    fn page(&self, place: &Place) -> Option<AnyView> {
        Some(match place {
            Place::Home => self.home.clone().into(),
            Place::Library => self.library.clone().into(),
            Place::Albums | Place::Album(_) => self.albums.clone().into(),
            Place::Edits => self.edits.clone().into(),
            Place::Stats => self.stats.clone().into(),
            Place::Settings => self.settings.clone().into(),
            Place::Clip(..) | Place::Editor(_) => return None,
        })
    }

    fn closed_viewer(&mut self, cx: &mut Context<Self>) -> Option<Entity<Viewer>> {
        if let Some(viewer) = self.viewer.take() {
            viewer.update(cx, |viewer, cx| viewer.stop(cx));
        }
        None
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.past.pop() {
            self.future.push(self.place.clone());
            self.enter(place, None, window, cx);
        } else if self.place != Place::Home {
            self.enter(Place::Home, None, window, cx);
        }
    }

    fn forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.future.pop() {
            self.past.push(self.place.clone());
            self.enter(place, None, window, cx);
        }
    }

    fn close(&mut self, _: &Close, window: &mut Window, cx: &mut Context<Self>) {
        if overlay::close(window, cx) {
            return;
        }
        if window.is_fullscreen() {
            window.toggle_fullscreen();
        } else if self.viewer.is_some() {
            self.back(window, cx);
        } else if self.place == Place::Library {
            let library = self.library.clone();
            if !library.update(cx, |page, cx| page.let_go(cx)) {
                self.search.update(cx, |field, cx| field.set_text("", cx));
            }
        }
    }

    fn rail(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let space = self.space(window, cx);
        let here = match self.place {
            Place::Clip(..) => self.past.last().cloned().unwrap_or(Place::Library),
            Place::Album(_) => Place::Albums,
            ref place => place.clone(),
        };
        let slide = motion::slide("rail", window, cx);
        let highlight = slide.highlight(Some(here.line()), |place, strength, window| {
            let back = theme::control().opacity(strength);
            window.paint_quad(fill(place, back).corner_radii(px(12.)));
            let bar = Bounds::new(
                point(place.left() - px(8.), place.top() + px(17.)),
                size(px(3.), place.size.height - px(34.)),
            );
            let bar = fill(bar, theme::accent().opacity(strength));
            window.paint_quad(bar.corner_radii(px(1.5)));
        });
        let mut item = |place: Place, name: &'static str, picture: &'static str| {
            let on = here == place;
            let touch = motion::touch(&name.into(), window, cx);
            let (hover, press) = (touch.hover, touch.press);
            let chosen = motion::follow((name, 1usize), f32::from(on), LIVELY, window, cx);
            let part = chosen.clamp(0., 1.).max(hover);
            let color = theme::mix(theme::text_muted(), theme::text(), part);
            let picture = if on {
                format!("{picture}-fill")
            } else {
                picture.to_owned()
            };
            let grown = 1. + 0.1 * hover + 0.05 * chosen - 0.2 * press;
            let item = div()
                .id(name)
                .role(Role::Button)
                .aria_label(name)
                .aria_selected(on)
                .tab_index(2)
                .relative()
                .w(px(62.))
                .h(px(58.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .rounded(px(12.))
                .text_size(px(11.))
                .line_height(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .cursor_pointer()
                .when(!on && hover > 0.01, |s| {
                    s.bg(theme::control().opacity(0.6 * hover))
                })
                .focus_visible(|s| s.shadow(theme::ring()))
                .child(slide.mark(place.line()))
                .child(scaled(icon(picture, 23., color), grown))
                .child(name)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.go(place.clone(), None, window, cx);
                }));
            touch.attach(item)
        };
        let items = [
            item(Place::Home, "Home", "house"),
            item(Place::Library, "Library", "film-strip"),
            item(Place::Albums, "Albums", "folders"),
            item(Place::Edits, "Editor", "scissors"),
            item(Place::Stats, "Stats", "chart-bar"),
        ];
        let settings = item(Place::Settings, "Settings", "gear");
        div()
            .absolute()
            .left_0()
            .top(px(theme::TOP_BAR))
            .bottom_0()
            .w(px(theme::RAIL))
            .pb(px(14.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .child(highlight)
            .children(items)
            .child(div().flex_1())
            .child(space)
            .child(settings)
    }

    /// How full the space for clips is.
    fn space(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let bytes = store(cx).read(cx).bytes();
        let limit = u64::from(prefs(cx).storage.limit) << 30;
        let part = if limit > 0 {
            bytes as f32 / limit as f32
        } else {
            0.
        };
        let color = if part > 0.9 {
            theme::red()
        } else {
            theme::accent()
        };
        let part = motion::follow_from("space ring", 0., part.min(1.), SLOW, window, cx);
        let tip = if limit > 0 {
            format!(
                "{} of {} used by clips",
                format::bytes(bytes),
                format::bytes(limit)
            )
        } else {
            format!("{} used by clips, no limit", format::bytes(bytes))
        };
        div()
            .id("space")
            .w(px(62.))
            .py(px(8.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(5.))
            .text_size(px(10.))
            .line_height(px(13.))
            .text_color(theme::text_muted())
            .cursor_pointer()
            .tooltip(overlay::tip(tip))
            .child(ring(part, 26., 3.5, color))
            .child(format::bytes(bytes))
            .on_click(cx.listener(|shell, _, window, cx| {
                shell
                    .settings
                    .update(cx, |page, cx| page.show("Storage", cx));
                shell.go(Place::Settings, None, window, cx);
            }))
    }

    /// What the recorder is doing, and the keys that matter while playing.
    fn status(&self, wide: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let status = recorder::status(cx);
        let prefs = prefs(cx).clone();
        let (picture, color) = status.look();
        let key = |key: Option<settings::Hotkey>, text: String| {
            key.map(|key| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(keycap(key.to_string()))
                    .child(text)
            })
        };
        let quality = format!(
            "{} {} FPS",
            prefs.recording.quality.name(),
            prefs.recording.fps
        );
        let keys = prefs.keys.clone();
        div()
            .flex()
            .items_center()
            .gap(px(18.))
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::text_muted())
            .child(self.state_button(&status, (picture, color), window, cx))
            .when(wide, |s| {
                s.children(key(
                    keys.clip,
                    format!("Clip {}", format::seconds(prefs.recording.clip)),
                ))
                .children(key(keys.record, "Record".into()))
                .child(
                    div()
                        .id("quality")
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme::text()))
                        .child(icon("gear-six-fill", 16., theme::text_muted()))
                        .child(quality)
                        .on_click(cx.listener(|shell, _, window, cx| {
                            shell
                                .settings
                                .update(cx, |page, cx| page.show("Recording", cx));
                            shell.go(Place::Settings, None, window, cx);
                        })),
                )
            })
    }

    /// Says what the recorder does, and opens what can be done with it.
    fn state_button(
        &self,
        status: &recorder::Status,
        (picture, color): (&'static str, Hsla),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let touch = motion::touch(&"status".into(), window, cx);
        let (hover, press) = (touch.hover, touch.press);
        // A new state pops up.
        let pop = motion::follow_from((picture, 0usize), 0.4, 1., LIVELY, window, cx);
        let place: Rc<std::cell::Cell<Bounds<Pixels>>> = Rc::default();
        let measure = place.clone();
        let mark = scaled(icon(picture, 19., color), pop + 0.08 * hover - 0.15 * press);
        let mark = if status.is_recording() && !theme::is_still() {
            let beat = Animation::new(std::time::Duration::from_millis(1300))
                .repeat()
                .with_max_fps(30.)
                .with_easing(pulsating_between(0.35, 1.));
            div()
                .child(mark)
                .with_animation("beat", beat, |s, part| s.opacity(part))
                .into_any_element()
        } else {
            mark.into_any_element()
        };
        let body = div()
            .absolute()
            .inset(px(1.5 * press))
            .rounded(px(10.))
            .bg(theme::control().opacity(0.55 + 0.45 * hover));
        let whole = div()
            .id("status")
            .relative()
            .h(px(36.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_color(theme::text())
            .cursor_pointer()
            .child(body)
            .child(mark)
            .child(div().relative().child(status.text()))
            .child(div().relative().top(px(1.5 * hover)).child(icon(
                "caret-down-bold",
                11.,
                theme::mix(theme::text_muted(), theme::text(), hover),
            )))
            .child(
                canvas(move |bounds, _, _| measure.set(bounds), |_, _, _, _| ())
                    .absolute()
                    .inset_0(),
            )
            .tooltip(overlay::tip(status.about()))
            .on_click(move |_, window, cx| {
                let below = place.get().bottom_left() + point(px(0.), px(6.));
                overlay::menu(below, recorder::entries(cx), window, cx);
            });
        touch.attach(whole)
    }

    fn top_bar(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let drag = || div().h_full().window_control_area(WindowControlArea::Drag);
        let empty = self.search.read(cx).text().is_empty();
        let focused = self.search.focus_handle(cx).is_focused(window);
        let eager = motion::follow("search", f32::from(focused), SMOOTH, window, cx);
        let search = div()
            .w(px(if width > 1180. {
                300. + 60. * eager
            } else {
                220.
            }))
            .h(px(36.))
            .px(px(11.))
            .flex()
            .items_center()
            .gap(px(9.))
            .rounded(px(10.))
            .bg(theme::panel())
            .border_1()
            .border_color(theme::mix(
                theme::line(),
                theme::accent().opacity(0.75),
                eager,
            ))
            .child(scaled(
                icon(
                    "magnifying-glass-bold",
                    16.,
                    theme::mix(theme::text_muted(), theme::text(), eager),
                ),
                1. + 0.08 * eager,
            ))
            .child(self.search.clone())
            .map(|s| {
                if empty {
                    return s.child(keycap("Ctrl F"));
                }
                s.child(
                    Button::icon_only("clear", "x-bold", "Clear")
                        .small()
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.search.update(cx, |field, cx| field.set_text("", cx));
                        })),
                )
            });
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(theme::TOP_BAR))
            .flex()
            .items_center()
            .child(drag().w(px(16.)))
            .child(
                Button::icon_only("back", "arrow-left-bold", "Back")
                    .off(self.past.is_empty() && self.place == Place::Home)
                    .on_click(cx.listener(|shell, _, window, cx| shell.back(window, cx))),
            )
            .child(
                Button::icon_only("forward", "arrow-right-bold", "Forward")
                    .off(self.future.is_empty())
                    .on_click(cx.listener(|shell, _, window, cx| shell.forward(window, cx))),
            )
            .child(drag().w(px(16.)))
            .child(self.status(width > 1060., window, cx))
            .child(drag().flex_1())
            .child(search)
            .child(drag().w(px(8.)))
            .child(exports::button(cx))
            .child(drag().w(px(10.)))
            .child(window_buttons(self.symbols, window))
    }
}

/// Minimize, maximize and close, drawn like Windows does.
pub fn window_buttons(font: &'static str, window: &Window) -> Div {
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
            .font_family(font)
            .text_size(px(10.))
            .text_color(theme::text_muted())
            .hover(|s| s.bg(theme::control()).text_color(theme::text()))
            .active(|s| s.bg(theme::control_hover()))
            .window_control_area(area)
            .child(glyph)
    };
    let (size, name) = if window.is_maximized() {
        ("\u{e923}", "Restore")
    } else {
        ("\u{e922}", "Maximize")
    };
    div()
        .h_full()
        .flex()
        .child(button(WindowControlArea::Min, "\u{e921}", "Minimize"))
        .child(button(WindowControlArea::Max, size, name))
        .child(button(WindowControlArea::Close, "\u{e8bb}", "Close"))
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        motion::tick();
        if !self.begun {
            self.begun = true;
            self.arrive((0., 26.), cx);
        }
        pictures::trim(window, cx);
        let size = window.viewport_size();
        let (width, height) = (f32::from(size.width), f32::from(size.height));
        let fade = motion::progress(self.since, 0.22);
        let way = 1. - motion::progress(self.since, 0.4);
        if way > 0. {
            window.request_animation_frame();
        }
        let whole = window.is_fullscreen() && self.viewer.is_some();
        let page: AnyElement = match (&self.viewer, self.page(&self.place)) {
            (Some(viewer), _) => viewer.clone().into_any_element(),
            (_, Some(page)) => page.into_any_element(),
            _ => self.home.clone().into_any_element(),
        };
        if way < 0.12 {
            self.before = None;
        }
        // The page before this one goes the other way. Albums are a page inside of a page.
        let same = |old: &Place| old.line() == self.place.line() || self.viewer.is_some();
        let before = self.before.as_ref().filter(|old| !same(old));
        let before = before.and_then(|old| self.page(old));
        let before = before.map(|page| {
            let (x, y) = (
                self.from.0 * 0.5 * (way - 1.),
                self.from.1 * 0.5 * (way - 1.),
            );
            let moved = div().absolute().size_full().left(px(x)).top(px(y));
            moved.opacity(way * way).child(page)
        });
        let page = div()
            .absolute()
            .map(|s| {
                if whole {
                    s.inset_0()
                } else {
                    s.left(px(theme::RAIL))
                        .top(px(theme::TOP_BAR))
                        .w(px(width - theme::RAIL))
                        .h(px(height - theme::TOP_BAR))
                        .rounded_tl(px(14.))
                        .bg(theme::page())
                }
            })
            .overflow_hidden()
            .map(|s| {
                // A clip grows out of its picture instead.
                if self.viewer.is_some() {
                    return s.child(page);
                }
                let (x, y) = (self.from.0 * 0.4 * way, self.from.1 * 0.4 * way);
                let moved = div().absolute().size_full().left(px(x)).top(px(y));
                s.children(before)
                    .child(moved.occlude().opacity(fade).child(page))
            });
        let main = match &self.editor {
            Some(editor) => div()
                .absolute()
                .size_full()
                .top(px(18. * way))
                .opacity(fade)
                .child(editor.clone()),
            None => div().absolute().size_full().child(page).when(!whole, |s| {
                s.child(self.rail(window, cx))
                    .child(self.top_bar(width, window, cx))
            }),
        };
        div()
            .id("shell")
            .key_context("Shell")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(theme::back())
            .text_color(theme::text())
            .font_family(self.text)
            .text_size(px(13.))
            .line_height(px(18.))
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(|shell, _: &Back, window, cx| shell.back(window, cx)))
            .on_action(cx.listener(|shell, _: &Forward, window, cx| shell.forward(window, cx)))
            .on_action(cx.listener(|shell, _: &ShowHome, window, cx| {
                shell.go(Place::Home, None, window, cx)
            }))
            .on_action(cx.listener(|shell, _: &ShowLibrary, window, cx| {
                shell.go(Place::Library, None, window, cx)
            }))
            .on_action(cx.listener(|shell, _: &ShowAlbums, window, cx| {
                shell.go(Place::Albums, None, window, cx)
            }))
            .on_action(cx.listener(|shell, _: &ShowEdits, window, cx| {
                shell.go(Place::Edits, None, window, cx)
            }))
            .on_action(cx.listener(|shell, _: &ShowStats, window, cx| {
                shell.go(Place::Stats, None, window, cx)
            }))
            .on_action(cx.listener(|shell, _: &ShowSettings, window, cx| {
                shell.go(Place::Settings, None, window, cx)
            }))
            .on_action(cx.listener(|_, _: &Refresh, _, cx| {
                store(cx).update(cx, |s, cx| s.reload(cx));
            }))
            .on_action(cx.listener(|shell, _: &Search, window, cx| {
                if shell.editor.is_none() {
                    window.focus(&shell.search.focus_handle(cx), cx);
                }
            }))
            .on_action(cx.listener(|shell, _: &Leave, window, cx| {
                if !overlay::close(window, cx) {
                    window.focus(&shell.focus, cx);
                }
            }))
            .on_action(cx.listener(|shell, _: &Done, window, cx| {
                window.focus(&shell.focus, cx);
                if shell.place == Place::Library {
                    shell
                        .library
                        .update(cx, |page, cx| page.choose_first(window, cx));
                }
            }))
            .on_action(|_: &NextControl, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousControl, window, cx| window.focus_prev(cx))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|shell, _, window, cx| shell.back(window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|shell, _, window, cx| shell.forward(window, cx)),
            )
            .child(main)
            .child(self.overlay.clone())
    }
}

#[cfg(feature = "testing")]
impl Shell {
    /// One line about what the window is doing.
    pub fn describe(&self, cx: &App) -> String {
        let store = store(cx);
        let clips = store.read(cx).clips().count();
        let viewer = self.viewer.as_ref().map(|v| v.read(cx).describe());
        let editor = self.editor.as_ref().map(|e| e.read(cx).describe());
        format!(
            "{:?}, {clips} clips, viewer {viewer:?}, editor {editor:?}",
            self.place
        )
    }
}
