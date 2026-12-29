//! Things that appear above the page: the menu of a clip, and short notes.

use crate::root::Root;
use crate::theme;
use gpui::prelude::*;
use gpui::*;
use std::time::{Duration, Instant};

pub struct Menu {
    pub clip: i64,
    pub at: Point<Pixels>,
}

pub struct Note {
    text: SharedString,
    /// The clip that comes back when the user takes it back.
    pub undo: Option<i64>,
    since: Instant,
}

const MENU: Size<Pixels> = size(px(196.), px(116.));
const NOTE_TIME: Duration = Duration::from_secs(5);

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
            .rounded(px(6.))
            .bg(theme::control_hover())
            .text_color(theme::text())
            .font_family(self.font)
            .text_size(px(12.))
            .line_height(px(16.))
            .shadow(shadow())
            .child(self.text.clone())
    }
}

fn shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0., 0., 0., 0.35),
        offset: point(px(0.), px(6.)),
        blur_radius: px(20.),
        spread_radius: px(0.),
        inset: false,
    }]
}

impl Root {
    pub fn tip(
        &self,
        text: impl Into<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let (text, font) = (text.into(), self.text);
        move |_, cx| {
            let text = text.clone();
            cx.new(|_| Tip { text, font }).into()
        }
    }

    pub fn show_menu(&mut self, clip: i64, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.menu = Some(Menu { clip, at });
        cx.notify();
    }

    pub fn show_note(
        &mut self,
        text: impl Into<SharedString>,
        undo: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        let since = Instant::now();
        self.note = Some(Note {
            text: text.into(),
            undo,
            since,
        });
        cx.notify();
        let timer = cx.background_executor().timer(NOTE_TIME);
        cx.spawn(async move |root, cx| {
            timer.await;
            let _ = root.update(cx, |root, cx| {
                if root.note.as_ref().is_some_and(|note| note.since == since) {
                    root.note = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn menu_box(&self, view: (f32, f32), cx: &mut Context<Self>) -> Option<Div> {
        let menu = self.menu.as_ref()?;
        let clip = menu.clip;
        let (_, found) = self.find(clip)?;
        let entry = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .role(Role::MenuItem)
                .aria_label(label)
                .px(px(10.))
                .py(px(8.))
                .rounded(px(6.))
                .hover(|s| s.bg(theme::control_hover()))
                .cursor_pointer()
                .child(label)
        };
        let favorite = if found.favorite {
            "Remove from favorites"
        } else {
            "Add to favorites"
        };
        let file = found.file.clone();
        let room = |at: Pixels, length: Pixels, end: f32| at.min(px(end - 8.) - length);
        let menu = div()
            .absolute()
            .left(room(menu.at.x, MENU.width, view.0))
            .top(room(menu.at.y, MENU.height, view.1))
            .w(MENU.width)
            .p(px(4.))
            .rounded(px(10.))
            .bg(theme::control())
            .shadow(shadow())
            .occlude()
            .child(
                entry("favorite", favorite).on_click(cx.listener(move |root, _, _, cx| {
                    root.menu = None;
                    root.toggle_favorite(clip, cx);
                })),
            )
            .child(entry("reveal", "Show in folder").on_click(cx.listener(
                move |root, _, _, cx| {
                    root.menu = None;
                    cx.reveal_path(&file);
                    cx.notify();
                },
            )))
            .child(entry("trash", "Move to trash").on_click(cx.listener(
                move |root, _, window, cx| {
                    root.menu = None;
                    root.trash(clip, window, cx);
                },
            )));
        // Catches the click that closes the menu.
        let behind = div()
            .absolute()
            .size_full()
            .occlude()
            .on_any_mouse_down(cx.listener(|root, _, _, cx| {
                root.menu = None;
                cx.notify();
            }));
        Some(div().absolute().size_full().child(behind).child(menu))
    }

    pub fn note_box(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let note = self.note.as_ref()?;
        let shown = theme::progress(note.since, Duration::from_millis(200));
        self.moving |= shown < 1.;
        let undo = div()
            .id("undo")
            .role(Role::Button)
            .aria_label("Undo")
            .px(px(10.))
            .py(px(5.))
            .rounded(px(6.))
            .font_weight(FontWeight::MEDIUM)
            .hover(|s| s.bg(theme::control_hover()))
            .cursor_pointer()
            .child("Undo")
            .on_click(cx.listener(|root, _, _, cx| root.undo(cx)));
        let note = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(40.))
            .pl(px(16.))
            .pr(px(if note.undo.is_some() { 6. } else { 16. }))
            .rounded(px(10.))
            .bg(theme::control())
            .shadow(shadow())
            .occlude()
            .child(note.text.clone())
            .when(note.undo.is_some(), |s| s.child(undo));
        Some(
            div()
                .absolute()
                .left(px(theme::SIDEBAR))
                .right_0()
                .bottom(px(theme::between(16., 24., shown)))
                .flex()
                .justify_center()
                .opacity(shown)
                .child(note),
        )
    }
}
