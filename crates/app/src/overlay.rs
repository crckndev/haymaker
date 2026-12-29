//! Things that appear above the page: menus, dialogs, small panels, and short notes.

use crate::controls::{Button, icon};
use crate::motion::{self, LIVELY, scaled};
use crate::text_field::{Done, TextField};
use crate::theme;
use gpui::prelude::*;
use gpui::*;
use std::rc::Rc;
use std::time::Duration;

type Act = Rc<dyn Fn(&mut Window, &mut App)>;

/// One line of a menu.
#[derive(Clone)]
pub struct Entry {
    label: SharedString,
    icon: Option<SharedString>,
    keys: Option<&'static str>,
    checked: bool,
    danger: bool,
    act: Option<Act>,
}

impl Entry {
    pub fn new(
        label: impl Into<SharedString>,
        act: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            icon: None,
            keys: None,
            checked: false,
            danger: false,
            act: Some(Rc::new(act)),
        }
    }

    /// A line between groups, or a title above one.
    pub fn heading(label: impl Into<SharedString>) -> Self {
        Self {
            act: None,
            ..Self::new(label, |_, _| ())
        }
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn keys(mut self, keys: &'static str) -> Self {
        self.keys = Some(keys);
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

struct Menu {
    at: Point<Pixels>,
    corner: Anchor,
    width: f32,
    entries: Vec<Entry>,
    chosen: Option<usize>,
    since: f64,
}

struct Note {
    id: u64,
    icon: &'static str,
    text: SharedString,
    action: Option<(SharedString, Act)>,
    since: f64,
}

/// A panel attached to a control, with any content.
struct Panel {
    at: Point<Pixels>,
    corner: Anchor,
    view: AnyView,
    since: f64,
}

struct Dialog {
    view: AnyView,
    since: f64,
}

enum Layer {
    Menu(Menu),
    Panel(Panel),
    Dialog(Dialog),
    /// A note, and how far above the lowest one it was.
    Note(Note, f32),
}

/// Something that was closed a moment ago, and is still fading away.
struct Leaving {
    layer: Layer,
    since: f64,
}

/// Everything above the pages. The shell draws it last.
pub struct Overlay {
    menu: Option<Menu>,
    panel: Option<Panel>,
    dialogs: Vec<Dialog>,
    notes: Vec<Note>,
    leaving: Vec<Leaving>,
    next_note: u64,
    focus: FocusHandle,
    /// Gets the focus back once nothing is open.
    before: Option<FocusHandle>,
    pub font: &'static str,
}

struct Shared(Entity<Overlay>);

impl Global for Shared {}

pub fn install(font: &'static str, cx: &mut App) -> Entity<Overlay> {
    let overlay = cx.new(|cx| Overlay {
        menu: None,
        panel: None,
        dialogs: Vec::new(),
        notes: Vec::new(),
        leaving: Vec::new(),
        next_note: 0,
        focus: cx.focus_handle(),
        before: None,
        font,
    });
    cx.set_global(Shared(overlay.clone()));
    overlay
}

fn with(cx: &mut App, change: impl FnOnce(&mut Overlay, &mut Context<Overlay>)) {
    let overlay = cx.global::<Shared>().0.clone();
    overlay.update(cx, |overlay, cx| {
        change(overlay, cx);
        cx.notify();
    });
}

/// Opens a menu with its top left corner at a point.
pub fn menu(at: Point<Pixels>, entries: Vec<Entry>, window: &mut Window, cx: &mut App) {
    open_menu(at, Anchor::TopLeft, 224., entries, window, cx);
}

pub fn menu_below(place: Bounds<Pixels>, entries: Vec<Entry>, window: &mut Window, cx: &mut App) {
    let width = f32::from(place.size.width).max(168.);
    let below = place.bottom_left() + point(px(0.), px(6.));
    open_menu(below, Anchor::TopLeft, width, entries, window, cx);
}

fn open_menu(
    at: Point<Pixels>,
    corner: Anchor,
    width: f32,
    entries: Vec<Entry>,
    window: &mut Window,
    cx: &mut App,
) {
    let before = window.focused(cx);
    with(cx, |overlay, cx| {
        overlay.before = overlay.before.take().or(before);
        let chosen = entries.iter().position(|entry| entry.checked);
        overlay.menu = Some(Menu {
            at,
            corner,
            width,
            entries,
            chosen,
            since: motion::now(),
        });
        window.focus(&overlay.focus, cx);
    });
}

/// Opens a small panel below a control.
pub fn panel_below(place: Bounds<Pixels>, view: AnyView, window: &mut Window, cx: &mut App) {
    let at = place.bottom_left() + point(px(0.), px(6.));
    let before = window.focused(cx);
    with(cx, |overlay, cx| {
        overlay.before = overlay.before.take().or(before);
        overlay.panel = Some(Panel {
            at,
            corner: Anchor::TopLeft,
            view,
            since: motion::now(),
        });
        window.focus(&overlay.focus, cx);
    });
}

pub fn dialog(view: AnyView, window: &mut Window, cx: &mut App) {
    let before = window.focused(cx);
    with(cx, |overlay, cx| {
        overlay.before = overlay.before.take().or(before);
        overlay.dialogs.push(Dialog {
            view,
            since: motion::now(),
        });
        window.focus(&overlay.focus, cx);
    });
}

/// Closes whatever is on top. Returns whether there was anything.
pub fn close(window: &mut Window, cx: &mut App) -> bool {
    let mut closed = false;
    with(cx, |overlay, cx| {
        let menu = overlay.menu.take().map(Layer::Menu);
        let panel = || overlay.panel.take().map(Layer::Panel);
        let top = menu.or_else(panel);
        let top = top.or_else(|| overlay.dialogs.pop().map(Layer::Dialog));
        closed = top.is_some();
        overlay.leaving.extend(top.map(Leaving::new));
        if !overlay.is_open()
            && let Some(before) = overlay.before.take().filter(|_| closed)
        {
            window.focus(&before, cx);
        }
    });
    closed
}

/// Shows a short line at the bottom for a few seconds.
pub fn note(icon: &'static str, text: impl Into<SharedString>, cx: &mut App) {
    add_note(icon, text.into(), None, cx);
}

/// The same with something to click, such as "Undo".
pub fn note_with(
    icon: &'static str,
    text: impl Into<SharedString>,
    label: impl Into<SharedString>,
    act: impl Fn(&mut Window, &mut App) + 'static,
    cx: &mut App,
) {
    add_note(icon, text.into(), Some((label.into(), Rc::new(act))), cx);
}

fn add_note(
    icon: &'static str,
    text: SharedString,
    action: Option<(SharedString, Act)>,
    cx: &mut App,
) {
    with(cx, |overlay, cx| {
        let id = overlay.next_note;
        overlay.next_note += 1;
        overlay.notes.push(Note {
            id,
            icon,
            text,
            action,
            since: motion::now(),
        });
        if overlay.notes.len() > 3 {
            let oldest = overlay.notes[0].id;
            overlay.drop_note(oldest);
        }
        let timer = cx.background_executor().timer(Duration::from_secs(6));
        cx.spawn(async move |overlay, cx| {
            timer.await;
            let _ = overlay.update(cx, |overlay, cx| {
                overlay.drop_note(id);
                cx.notify();
            });
        })
        .detach();
    });
}

/// Asks for a line of text, such as a new name.
pub fn ask(
    title: impl Into<SharedString>,
    text: &str,
    confirm: &'static str,
    done: impl Fn(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let title = title.into();
    let question = cx.new(|cx| {
        let field = cx.new(|cx| {
            let mut field = TextField::new("", cx);
            field.set_text(text, cx);
            field.select_everything(cx);
            field
        });
        Question {
            title,
            field,
            confirm,
            done: Rc::new(done),
        }
    });
    let field = question.read(cx).field.focus_handle(cx);
    dialog(question.into(), window, cx);
    window.focus(&field, cx);
}

/// Asks before doing something that cannot be taken back.
pub fn confirm(
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    label: &'static str,
    act: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, text) = (title.into(), text.into());
    let view = cx.new(|_| Warning {
        title,
        text,
        label,
        act: Rc::new(act),
    });
    dialog(view.into(), window, cx);
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| {
        let (text, font) = (text.clone(), cx.global::<Shared>().0.read(cx).font);
        cx.new(|_| Tip { text, font }).into()
    }
}

/// Says what something is after the mouse has rested on it.
struct Tip {
    text: SharedString,
    font: &'static str,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(9.))
            .py(px(5.))
            .rounded(theme::SMALL_CORNER)
            .bg(theme::control_down())
            .text_color(theme::text())
            .font_family(self.font)
            .text_size(px(12.))
            .line_height(px(16.))
            .shadow(theme::shadow())
            .child(self.text.clone())
    }
}

/// The box every dialog is made of.
pub fn dialog_box(width: f32, title: impl Into<SharedString>) -> Div {
    div()
        .w(px(width))
        .p(px(22.))
        .flex()
        .flex_col()
        .gap(px(16.))
        .rounded(px(16.))
        .bg(theme::panel())
        .border_1()
        .border_color(theme::line_strong())
        .shadow(theme::shadow())
        .child(
            div()
                .text_size(px(18.))
                .line_height(px(24.))
                .font_weight(FontWeight::BOLD)
                .child(title.into()),
        )
}

struct Question {
    title: SharedString,
    field: Entity<TextField>,
    confirm: &'static str,
    done: Rc<dyn Fn(String, &mut Window, &mut App)>,
}

impl Question {
    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.field.read(cx).text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let done = self.done.clone();
        window.defer(cx, move |window, cx| {
            close(window, cx);
            done(text, window, cx);
        });
    }
}

impl Render for Question {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dialog_box(400., self.title.clone())
            .on_action(cx.listener(|this, _: &Done, window, cx| this.finish(window, cx)))
            .child(crate::text_field::boxed(self.field.clone()))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(Button::new("cancel", "Cancel").on_click(|_, window, cx| {
                        close(window, cx);
                    }))
                    .child(
                        Button::new("confirm", self.confirm)
                            .main()
                            .on_click(cx.listener(|this, _, window, cx| this.finish(window, cx))),
                    ),
            )
    }
}

struct Warning {
    title: SharedString,
    text: SharedString,
    label: &'static str,
    act: Act,
}

impl Render for Warning {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let act = self.act.clone();
        dialog_box(400., self.title.clone())
            .child(
                div()
                    .text_color(theme::text_muted())
                    .child(self.text.clone()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(Button::new("cancel", "Cancel").on_click(|_, window, cx| {
                        close(window, cx);
                    }))
                    .child(Button::new("confirm", self.label).danger().on_click(
                        move |_, window, cx| {
                            close(window, cx);
                            act(window, cx);
                        },
                    )),
            )
    }
}

/// Seconds until something is there, and until it is gone.
const OPEN: f64 = 0.26;
const GONE: f64 = 0.15;
/// From one note to the next.
const NOTE: f32 = 52.;

impl Leaving {
    fn new(layer: Layer) -> Self {
        Self {
            layer,
            since: motion::now(),
        }
    }

    /// How much of it is still there.
    fn rest(&self) -> f32 {
        let part = ((motion::now() - self.since) / GONE).clamp(0., 1.) as f32;
        if theme::is_still() { 0. } else { 1. - part }
    }
}

impl Overlay {
    pub fn is_open(&self) -> bool {
        self.menu.is_some() || self.panel.is_some() || !self.dialogs.is_empty()
    }

    fn drop_note(&mut self, id: u64) {
        if let Some(index) = self.notes.iter().position(|note| note.id == id) {
            let above = (self.notes.len() - 1 - index) as f32 * NOTE;
            let note = self.notes.remove(index);
            self.leaving.push(Leaving::new(Layer::Note(note, above)));
        }
    }

    fn run(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let act = self
            .menu
            .as_ref()
            .and_then(|menu| menu.entries.get(index)?.act.clone());
        if let Some(act) = act {
            window.defer(cx, move |window, cx| {
                close(window, cx);
                act(window, cx);
            });
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.menu else {
            return;
        };
        let can = |index: usize| menu.entries[index].act.is_some();
        let count = menu.entries.len();
        match event.keystroke.key.as_str() {
            "down" => {
                let first = menu.chosen.map_or(0, |n| n + 1);
                menu.chosen = (first..count).find(|&n| can(n)).or(menu.chosen);
            }
            "up" => {
                let last = menu.chosen.unwrap_or(count);
                menu.chosen = (0..last).rev().find(|&n| can(n)).or(menu.chosen);
            }
            "enter" | "space" => {
                if let Some(index) = menu.chosen {
                    self.run(index, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// A menu that is leaving no longer reacts to anything.
    fn menu_box(
        &self,
        menu: &Menu,
        leaving: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let live = leaving.is_none();
        let shown = leaving.unwrap_or_else(|| motion::progress(menu.since, OPEN));
        let slide = motion::slide(("menu", live as usize), window, cx);
        let marked = menu.chosen.filter(|_| live);
        let highlight = slide.highlight(marked, |place, strength, window| {
            let color = theme::control_hover().opacity(strength);
            window.paint_quad(fill(place, color).corner_radii(theme::SMALL_CORNER));
        });
        let pictures = menu.entries.iter().any(|entry| entry.icon.is_some());
        let checks = menu.entries.iter().any(|entry| entry.checked);
        let entries = menu.entries.iter().enumerate().map(|(index, entry)| {
            // One line after the other.
            let part = match leaving {
                None => motion::progress(menu.since + 0.018 * index.min(12) as f64, OPEN),
                Some(_) => 1.,
            };
            let shift = px(-10. * (1. - part));
            if entry.act.is_none() {
                return if entry.label.is_empty() {
                    div()
                        .h(px(1.))
                        .my(px(5.))
                        .mx(px(6.))
                        .bg(theme::line_strong())
                        .into_any_element()
                } else {
                    div()
                        .px(px(10.))
                        .pt(px(8.))
                        .pb(px(4.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_faint())
                        .child(entry.label.clone())
                        .into_any_element()
                };
            }
            let color = if entry.danger {
                theme::red()
            } else {
                theme::text()
            };
            let on = marked == Some(index);
            div()
                .id(("entry", index))
                .role(Role::MenuItem)
                .aria_label(entry.label.clone())
                .relative()
                .left(shift)
                .opacity(part)
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(theme::SMALL_CORNER)
                .text_color(color)
                .cursor_pointer()
                .child(slide.mark(index))
                .when(pictures, |s| {
                    let name = entry.icon.clone().unwrap_or_default();
                    s.child(icon(
                        name,
                        16.,
                        if entry.danger || on {
                            color
                        } else {
                            theme::text_muted()
                        },
                    ))
                })
                .child(div().flex_1().truncate().child(entry.label.clone()))
                .children(entry.keys.map(|keys| {
                    div()
                        .text_size(px(11.))
                        .text_color(theme::text_faint())
                        .child(keys)
                }))
                .when(checks && entry.checked, |s| {
                    s.child(icon("check-bold", 14., theme::accent()))
                })
                .when(live, |s| {
                    s.on_hover(cx.listener(move |overlay, over, _, cx| {
                        if let Some(menu) = &mut overlay.menu {
                            let own = menu.chosen == Some(index);
                            if *over || own {
                                menu.chosen = over.then_some(index);
                                cx.notify();
                            }
                        }
                    }))
                    .on_click(
                        cx.listener(move |overlay, _, window, cx| overlay.run(index, window, cx)),
                    )
                })
                .into_any_element()
        });
        let entries = entries.collect::<Vec<_>>();
        let tall = entries.len() > 12;
        anchored()
            .position(menu.at + point(px(0.), px(-12. * (1. - shown))))
            .anchor(menu.corner)
            .snap_to_window_with_margin(px(8.))
            .child(
                div()
                    .id("menu")
                    .role(Role::Menu)
                    .w(px(menu.width))
                    .p(px(5.))
                    .rounded(px(10.))
                    .bg(theme::panel())
                    .border_1()
                    .border_color(theme::line_strong())
                    .shadow(theme::shadow())
                    .opacity(shown)
                    .occlude()
                    .when(tall, |s| s.max_h(px(400.)).overflow_y_scroll())
                    .child(div().relative().child(highlight).children(entries)),
            )
    }
}

impl Overlay {
    fn note_box(
        &self,
        note: &Note,
        above: f32,
        leaving: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = note.id as usize;
        let shown = leaving.unwrap_or_else(|| motion::progress(note.since, 0.3));
        // Notes move up when a new one comes, and down when one goes.
        let at = match leaving {
            Some(rest) => above - 16. * (1. - rest),
            None => motion::follow_from(("note", id), above - 40., above, LIVELY, window, cx),
        };
        let pop = motion::follow_from(("note icon", id), 0.3, 1., LIVELY, window, cx);
        let action = note.action.clone().map(|(label, act)| {
            let id = note.id;
            Button::new(("note", id as usize), label)
                .small()
                .on_click(cx.listener(move |overlay, _, window, cx| {
                    overlay.drop_note(id);
                    cx.notify();
                    let act = act.clone();
                    window.defer(cx, move |window, cx| act(window, cx));
                }))
        });
        let line = div()
            .h(px(44.))
            .pl(px(14.))
            .pr(px(if action.is_some() { 8. } else { 18. }))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(12.))
            .bg(theme::control())
            .border_1()
            .border_color(theme::line_strong())
            .shadow(theme::shadow())
            .occlude()
            .opacity(shown)
            .child(scaled(icon(note.icon, 18., theme::accent()), pop))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(note.text.clone()),
            )
            .children(action);
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(at))
            .flex()
            .justify_center()
            .child(line)
    }
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.leaving.retain(|leaving| leaving.rest() > 0.);
        let mut moving = !self.leaving.is_empty();
        let mut shown = |since: f64, length: f64| {
            let shown = motion::progress(since, length);
            moving |= shown < 1.;
            shown
        };
        let behind = |dim: f32, live: bool| {
            let whole = div().absolute().size_full().bg(black().opacity(0.62 * dim));
            whole.when(live, |s| {
                s.occlude().on_any_mouse_down(|_, window, cx| {
                    cx.stop_propagation();
                    close(window, cx);
                })
            })
        };
        // Whatever is leaving must not be clicked a second time.
        let cover = || div().absolute().inset_0().occlude();
        let middle = |dialog: AnyElement, below: f32| {
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(div().relative().top(px(below)).child(dialog))
        };
        let mut layers: Vec<AnyElement> = Vec::new();
        for (index, dialog) in self.dialogs.iter().enumerate() {
            let shown = shown(dialog.since, OPEN);
            let below = motion::follow_from(("dialog", index), 34., 0., LIVELY, window, cx);
            let view = div().occlude().opacity(shown).child(dialog.view.clone());
            let whole = div().absolute().size_full().child(behind(shown, true));
            let whole = whole.child(middle(view.into_any_element(), below));
            layers.push(whole.into_any_element());
        }
        for leaving in &self.leaving {
            if let Layer::Dialog(dialog) = &leaving.layer {
                let rest = leaving.rest();
                let view = div().relative().opacity(rest).child(dialog.view.clone());
                let view = view.child(cover()).into_any_element();
                let whole = div().absolute().size_full().child(behind(rest, false));
                let whole = whole.child(middle(view, 14. * (1. - rest)));
                layers.push(whole.into_any_element());
            }
        }
        let panel_box = |panel: &Panel, shown: f32, live: bool| {
            let view = div().relative().occlude().opacity(shown);
            let view = view.child(panel.view.clone());
            anchored()
                .position(panel.at + point(px(0.), px(-12. * (1. - shown))))
                .anchor(panel.corner)
                .snap_to_window_with_margin(px(8.))
                .child(view.when(!live, |s| s.child(cover())))
        };
        if let Some(panel) = &self.panel {
            let shown = shown(panel.since, OPEN);
            let whole = div().absolute().size_full().child(behind(0., true));
            let whole = whole.child(panel_box(panel, shown, true));
            layers.push(whole.into_any_element());
        }
        if let Some(menu) = &self.menu {
            // Its last line comes a little later than the menu itself.
            shown(menu.since, OPEN + 0.24);
            let menu = self.menu_box(menu, None, window, cx);
            let whole = div().absolute().size_full().child(behind(0., true));
            layers.push(whole.child(menu).into_any_element());
        }
        for leaving in &self.leaving {
            let rest = leaving.rest();
            let layer = match &leaving.layer {
                Layer::Panel(panel) => panel_box(panel, rest, false).into_any_element(),
                Layer::Menu(menu) => self
                    .menu_box(menu, Some(rest), window, cx)
                    .into_any_element(),
                _ => continue,
            };
            layers.push(layer);
        }
        let count = self.notes.len();
        let mut notes = Vec::new();
        for (index, note) in self.notes.iter().enumerate() {
            shown(note.since, 0.3);
            let above = (count - 1 - index) as f32 * NOTE;
            notes.push(self.note_box(note, above, None, window, cx));
        }
        for leaving in &self.leaving {
            if let Layer::Note(note, above) = &leaving.layer {
                notes.push(self.note_box(note, *above, Some(leaving.rest()), window, cx));
            }
        }
        let open = self.is_open();
        let layer = div()
            .absolute()
            .size_full()
            .children(layers)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(24.))
                    .children(notes),
            )
            .when(open, |s| {
                s.track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key))
            });
        if moving {
            window.request_animation_frame();
        }
        layer
    }
}
