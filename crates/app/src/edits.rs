//! The editor's start page: new edits, saved ones, and finished videos.

use crate::cards::Dragged;
use crate::controls::{Button, heading, icon, nothing, title};
use crate::motion::{self, Arrive, scaled};
use crate::overlay::{self, Entry};
use crate::pictures::{self, Kind as Loaded};
use crate::scroller::Scroller;
use crate::shell::{self, Place};
use crate::store::{store, unix_time};
use crate::{editor, format, theme};
use gpui::prelude::*;
use gpui::*;
use library::Edit;

pub struct EditsPage;

impl EditsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe(&store(cx), |_, _, cx| cx.notify()).detach();
        Self
    }
}

fn edit_actions(edit: &Edit) -> Vec<Entry> {
    let (id, name) = (edit.id, edit.name.clone());
    vec![
        Entry::new("Open", move |window, cx| {
            shell::go(Place::Editor(id), window, cx)
        })
        .icon("scissors"),
        Entry::new("Rename…", move |window, cx| {
            let done = move |name: String, _: &mut Window, cx: &mut App| {
                store(cx).update(cx, |s, cx| s.rename_edit(id, &name, cx));
            };
            overlay::ask("Rename edit", &name, "Rename", done, window, cx);
        })
        .icon("pencil-simple"),
        Entry::new("Duplicate", move |_, cx| editor::duplicate(id, cx)).icon("copy"),
        Entry::heading(""),
        Entry::new("Delete edit", move |window, cx| {
            overlay::confirm(
                "Delete this edit?",
                "Your clips and exported videos stay. The edit itself cannot be brought back.",
                "Delete edit",
                move |_, cx| store(cx).update(cx, |s, cx| s.remove_edit(id, cx)),
                window,
                cx,
            );
        })
        .icon("trash")
        .danger(),
    ]
}

pub fn edit_card(edit: &Edit, width: f32, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let id = edit.id;
    let own_id = ElementId::from(("edit", id as u64));
    let touch = motion::touch(&own_id, window, cx);
    let up = 5. * touch.hover - 4. * touch.press;
    let poster = store(cx).read(cx).edit_poster(id);
    let place = (width, (width * 9. / 16.).round());
    let own = edit.clone();
    let tall = edit.size.1 > edit.size.0;
    let whole = div()
        .id(own_id)
        .w(px(width))
        .cursor_pointer()
        .child(
            pictures::cover(
                Loaded::Whole,
                &poster,
                theme::CARD_CORNER,
                place,
                window,
                cx,
            )
            .top(px(-up))
            .shadow(theme::lift(touch.hover))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(theme::CARD_CORNER)
                    .border_2()
                    .border_color(theme::accent().opacity(0.9 * touch.hover)),
            )
            .child(
                crate::controls::badge(
                    Some(if tall {
                        "device-mobile-bold"
                    } else {
                        "monitor-bold"
                    }),
                    format!("{}×{}", edit.size.0, edit.size.1),
                )
                .absolute()
                .left(px(8.))
                .top(px(8.)),
            )
            .child(
                crate::controls::badge(None, format::length(edit.length_ms))
                    .absolute()
                    .right(px(8.))
                    .bottom(px(8.)),
            ),
        )
        .child(
            div()
                .mt(px(9.))
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(edit.name.clone()),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::text_muted())
                .child(format!(
                    "Changed {}",
                    format::when(edit.changed, unix_time())
                )),
        )
        .on_click(move |_, window, cx| shell::go(Place::Editor(id), window, cx))
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            overlay::menu(event.position, edit_actions(&own), window, cx);
        });
    touch.attach(whole)
}

impl Render for EditsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = store(cx);
        let (edits, exports) = {
            let store = entity.read(cx);
            (store.edits.clone(), store.exports.clone())
        };
        let width = f32::from(window.viewport_size().width) - theme::RAIL - 2. * theme::GUTTER;
        let mut nth = 0;
        let mut start = |name: &'static str, about: &'static str, picture: &'static str, size| {
            nth += 1;
            let touch = motion::touch(&name.into(), window, cx);
            let (hover, press) = (touch.hover, touch.press);
            let whole = div()
                .id(name)
                .flex_1()
                .h(px(104.))
                .p(px(16.))
                .flex()
                .items_center()
                .gap(px(14.))
                .cursor_pointer()
                .child(
                    div()
                        .absolute()
                        .inset(px(-3. * hover + 4. * press))
                        .rounded(theme::CARD_CORNER)
                        .bg(theme::mix(theme::panel(), theme::control(), hover))
                        .border_1()
                        .border_color(theme::mix(
                            theme::line(),
                            theme::accent().opacity(0.8),
                            hover,
                        ))
                        .shadow(theme::lift(hover)),
                )
                .child(
                    div()
                        .relative()
                        .size(px(48.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(12.))
                        .bg(theme::accent().opacity(0.13 + 0.09 * hover))
                        .child(scaled(
                            icon(picture, 25., theme::accent()),
                            1. + 0.16 * hover - 0.2 * press,
                        )),
                )
                .child(
                    div()
                        .relative()
                        .left(px(2. * hover))
                        .min_w_0()
                        .child(heading(name).text_size(px(14.)))
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(theme::text_muted())
                                .child(about),
                        ),
                )
                .on_click(move |_, window, cx| match size {
                    Some(size) => editor::start(size, window, cx),
                    None => editor::montage_of_best(window, cx),
                });
            touch.attach(whole).arrive(nth, window, cx)
        };
        let starts = div()
            .mt(px(18.))
            .flex()
            .gap(px(12.))
            .child(start(
                "Video",
                "16:9 for YouTube and chats",
                "monitor-fill",
                Some((1920, 1080)),
            ))
            .child(start(
                "Vertical",
                "9:16 for TikTok and Shorts",
                "device-mobile-fill",
                Some((1080, 1920)),
            ))
            .child(start(
                "Square",
                "1:1 for feeds",
                "square-fill",
                Some((1080, 1080)),
            ))
            .child(start(
                "Auto montage",
                "Your best clips, cut together",
                "magic-wand-fill",
                None,
            ));
        let count = ((width + 16.) / 276.).floor().max(1.);
        let card = ((width + 16.) / count - 16.).floor();
        let cards = edits
            .iter()
            .enumerate()
            .map(|(index, edit)| edit_card(edit, card, window, cx).arrive(5 + index, window, cx));
        let cards: Vec<_> = cards.collect();
        let files = exports.iter().take(30).map(|export| {
            let (file, shown, id) = (export.file.clone(), export.file.clone(), export.id);
            let gone = !export.file.is_file();
            let dragged = Finished(export.file.clone());
            div()
                .id(("export", id as u64))
                .h(px(52.))
                .px(px(14.))
                .flex()
                .items_center()
                .gap(px(14.))
                .rounded(px(10.))
                .hover(|s| s.bg(theme::panel()))
                .when(gone, |s| s.opacity(0.5))
                .child(icon("file-video-fill", 22., theme::text_muted()))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(export.name.clone()),
                )
                .child(
                    div()
                        .w(px(70.))
                        .text_color(theme::text_muted())
                        .child(format::length(export.length_ms)),
                )
                .child(
                    div()
                        .w(px(80.))
                        .text_color(theme::text_muted())
                        .child(format::bytes(export.bytes)),
                )
                .child(
                    div()
                        .w(px(170.))
                        .text_color(theme::text_muted())
                        .child(format::when(export.created, unix_time())),
                )
                .child(
                    Button::icon_only("copy", "copy-bold", "Copy the file")
                        .small()
                        .off(gone)
                        .on_click(move |_, _, cx| {
                            crate::exports::copy_file(&file);
                            overlay::note("check-circle-fill", "Copied. Paste it anywhere.", cx);
                        }),
                )
                .child(
                    Button::icon_only("show", "folder-open-bold", "Show in folder")
                        .small()
                        .off(gone)
                        .on_click(move |_, _, cx| cx.reveal_path(&shown)),
                )
                .child(
                    Button::icon_only("forget", "x-bold", "Remove from this list")
                        .small()
                        .on_click(move |_, _, cx| {
                            store(cx).update(cx, |s, cx| s.remove_export(id, cx));
                        }),
                )
                .on_drag(dragged, |file, _, _, cx| cx.new(|_| file.clone()))
                .external_drag_payload(|file: &Finished, _, _| file.payload())
        });
        let files: Vec<_> = files.collect();
        let empty = cards.is_empty();
        let content = div()
            .px(px(theme::GUTTER))
            .pt(px(18.))
            .pb(px(40.))
            .child(title("Editor"))
            .child(starts)
            .child(
                div()
                    .mt(px(32.))
                    .child(heading("Your edits").text_size(px(18.))),
            )
            .when(empty, |s| {
                s.child(div().h(px(230.)).child(nothing(
                    "scissors",
                    "No edits yet",
                    "Start one above, or drop a clip here.",
                )))
            })
            .child(
                div()
                    .mt(px(14.))
                    .flex()
                    .flex_wrap()
                    .gap(px(16.))
                    .children(cards),
            )
            .when(!files.is_empty(), |s| {
                s.child(
                    div()
                        .mt(px(32.))
                        .child(heading("Finished videos").text_size(px(18.))),
                )
                .child(
                    div()
                        .text_color(theme::text_muted())
                        .child("Drag one straight into a chat or a folder."),
                )
                .child(div().mt(px(10.)).children(files))
            });
        div()
            .id("edits")
            .size_full()
            .on_drop(|dragged: &Dragged, window, cx| shell::edit_clips(&[dragged.clip], window, cx))
            .child(Scroller::new("edits", content))
    }
}

/// A finished video on its way out of the window.
#[derive(Clone)]
pub struct Finished(std::path::PathBuf);

impl Finished {
    pub fn new(export: &library::Export) -> Self {
        Self(export.file.clone())
    }

    /// What other programs get when it is dropped onto them.
    pub fn payload(&self) -> Option<ExternalDragPayload> {
        let files = FileDragPaths::new([(self.0.clone(), false)]);
        Some(ExternalDragPayload::Files(files))
    }
}

impl Render for Finished {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let name = self.0.file_name().unwrap_or_default().to_string_lossy();
        crate::controls::badge(Some("file-video-fill"), name.into_owned()).h(px(32.))
    }
}
