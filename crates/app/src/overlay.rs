//! Things that appear above the page: menus, dialogs, small panels, and short notes.

use crate::controls::{Button, icon};
use crate::text_field::{Done, TextField};
use crate::theme;
use gpui::prelude::*;
use gpui::*;
use std::rc::Rc;
use std::time::{Duration, Instant};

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
    since: Instant,
}

struct Note {
    id: u64,
    icon: &'static str,
    text: SharedString,
    action: Option<(SharedString, Act)>,
    since: Instant,
}

/// A panel attached to a control, with any content.
struct Panel {
    at: Point<Pixels>,
    corner: Anchor,
    view: AnyView,
    since: Instant,
}

struct Dialog {
    view: AnyView,
    since: Instant,
}

/// Everything above the pages. The shell draws it last.
pub struct Overlay {
    menu: Option<Menu>,
    panel: Option<Panel>,
    dialogs: Vec<Dialog>,
    notes: Vec<Note>,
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
            since: Instant::now(),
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
            since: Instant::now(),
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
            since: Instant::now(),
        });
        window.focus(&overlay.focus, cx);
    });
}

/// Closes whatever is on top. Returns whether there was anything.
pub fn close(window: &mut Window, cx: &mut App) -> bool {
    let mut closed = false;
    with(cx, |overlay, cx| {
        closed = overlay.menu.take().is_some()
            || overlay.panel.take().is_some()
            || overlay.dialogs.pop().is_some();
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
            since: Instant::now(),
        });
        if overlay.notes.len() > 3 {
            overlay.notes.remove(0);
        }
        let timer = cx.background_executor().timer(Duration::from_secs(6));
        cx.spawn(async move |overlay, cx| {
            timer.await;
            let _ = overlay.update(cx, |overlay, cx| {
                overlay.notes.retain(|note| note.id != id);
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

const OPEN: Duration = Duration::from_millis(130);

impl Overlay {
    pub fn is_open(&self) -> bool {
        self.menu.is_some() || self.panel.is_some() || !self.dialogs.is_empty()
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

    fn menu_box(&self, menu: &Menu, shown: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let pictures = menu.entries.iter().any(|entry| entry.icon.is_some());
        let checks = menu.entries.iter().any(|entry| entry.checked);
        let entries = menu.entries.iter().enumerate().map(|(index, entry)| {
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
            div()
                .id(("entry", index))
                .role(Role::MenuItem)
                .aria_label(entry.label.clone())
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(theme::SMALL_CORNER)
                .text_color(color)
                .cursor_pointer()
                .when(menu.chosen == Some(index), |s| s.bg(theme::control_hover()))
                .hover(|s| s.bg(theme::control_hover()))
                .when(pictures, |s| {
                    let name = entry.icon.clone().unwrap_or_default();
                    s.child(icon(
                        name,
                        16.,
                        if entry.danger {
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
                .on_click(cx.listener(move |overlay, _, window, cx| overlay.run(index, window, cx)))
                .into_any_element()
        });
        let entries = entries.collect::<Vec<_>>();
        let tall = entries.len() > 12;
        anchored()
            .position(menu.at + point(px(0.), px(-6. * (1. - shown))))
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
                    .children(entries),
            )
    }
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut moving = false;
        let mut shown = |since: Instant, length: Duration| {
            let shown = theme::progress(since, length);
            moving |= shown < 1.;
            shown
        };
        let behind = |dim: f32| {
            div()
                .absolute()
                .size_full()
                .bg(black().opacity(0.6 * dim))
                .occlude()
                .on_any_mouse_down(|_, window, cx| {
                    cx.stop_propagation();
                    close(window, cx);
                })
        };
        let dialogs = self.dialogs.iter().map(|dialog| {
            let shown = shown(dialog.since, Duration::from_millis(180));
            div().absolute().size_full().child(behind(shown)).child(
                div()
                    .absolute()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .pt(px(14. * (1. - shown)))
                    .child(div().occlude().opacity(shown).child(dialog.view.clone())),
            )
        });
        let dialogs = dialogs.collect::<Vec<_>>();
        let panel = self.panel.as_ref().map(|panel| {
            let shown = shown(panel.since, OPEN);
            div().absolute().size_full().child(behind(0.)).child(
                anchored()
                    .position(panel.at + point(px(0.), px(-6. * (1. - shown))))
                    .anchor(panel.corner)
                    .snap_to_window_with_margin(px(8.))
                    .child(div().occlude().opacity(shown).child(panel.view.clone())),
            )
        });
        let menu = self.menu.as_ref().map(|menu| {
            let shown = shown(menu.since, OPEN);
            let menu = self.menu_box(menu, shown, cx);
            div().absolute().size_full().child(behind(0.)).child(menu)
        });
        let notes = self.notes.iter().map(|note| {
            let shown = shown(note.since, Duration::from_millis(220));
            let action = note.action.clone().map(|(label, act)| {
                let id = note.id;
                Button::new(("note", id as usize), label)
                    .small()
                    .on_click(cx.listener(move |overlay, _, window, cx| {
                        overlay.notes.retain(|note| note.id != id);
                        cx.notify();
                        let act = act.clone();
                        window.defer(cx, move |window, cx| act(window, cx));
                    }))
            });
            div()
                .mt(px(8.))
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
                .top(px(10. * (1. - shown)))
                .child(icon(note.icon, 18., theme::accent()))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(note.text.clone()),
                )
                .children(action)
        });
        let notes = notes.collect::<Vec<_>>();
        let open = self.is_open();
        let layer = div()
            .absolute()
            .size_full()
            .children(dialogs)
            .children(panel)
            .children(menu)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(24.))
                    .flex()
                    .flex_col()
                    .items_center()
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
