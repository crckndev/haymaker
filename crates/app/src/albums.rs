//! Albums: clips put together by the user.

use crate::cards::{self, Dragged, Options, clip_card};
use crate::controls::{Button, heading, icon, nothing, title};
use crate::motion::{self, Arrive};
use crate::overlay::{self, Entry};
use crate::pictures::{self, Kind as Loaded};
use crate::scroller::Scroller;
use crate::shell::{self, Place};
use crate::store::store;
use crate::{editor, format, theme};
use gpui::prelude::*;
use gpui::*;
use library::{Album, Clip, Match};
use std::rc::Rc;

pub struct AlbumsPage {
    open: Option<i64>,
}

impl AlbumsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe(&store(cx), |_, _, cx| cx.notify()).detach();
        Self { open: None }
    }

    pub fn show(&mut self, album: Option<i64>, cx: &mut Context<Self>) {
        self.open = album;
        cx.notify();
    }
}

fn ask_for_new(window: &mut Window, cx: &mut App) {
    let done = |name: String, window: &mut Window, cx: &mut App| {
        let album = store(cx).update(cx, |s, cx| s.add_album(&name, &[], cx));
        if let Some(album) = album {
            shell::go(Place::Album(album), window, cx);
        }
    };
    overlay::ask("New album", "", "Create", done, window, cx);
}

fn album_actions(album: &Album) -> Vec<Entry> {
    let (id, name) = (album.id, album.name.clone());
    vec![
        Entry::new("Rename…", move |window, cx| {
            let done = move |name: String, _: &mut Window, cx: &mut App| {
                store(cx).update(cx, |s, cx| s.rename_album(id, &name, cx));
            };
            overlay::ask("Rename album", &name, "Rename", done, window, cx);
        })
        .icon("pencil-simple"),
        Entry::new("Delete album", move |window, cx| {
            overlay::confirm(
                "Delete this album?",
                "Its clips stay in the library.",
                "Delete album",
                move |window, cx| {
                    store(cx).update(cx, |s, cx| s.remove_album(id, cx));
                    shell::go(Place::Albums, window, cx);
                },
                window,
                cx,
            );
        })
        .icon("trash")
        .danger(),
    ]
}

/// Up to four pictures from an album in one tile.
fn album_cover(clips: &[&Clip], width: f32, window: &mut Window, cx: &mut App) -> Div {
    let height = (width * 0.62).round();
    let tile = div()
        .relative()
        .w(px(width))
        .h(px(height))
        .rounded(theme::CARD_CORNER)
        .overflow_hidden()
        .bg(theme::panel());
    if clips.is_empty() {
        return tile.flex().items_center().justify_center().child(icon(
            "folder",
            34.,
            theme::text_faint(),
        ));
    }
    const GAP: f32 = 3.;
    let main = if clips.len() > 2 {
        (width * 0.66).round()
    } else {
        width
    };
    let side = width - main - GAP;
    let small = ((height - GAP) / 2.).round();
    let mut picture = |clip: &Clip, x: f32, y: f32, w: f32, h: f32| {
        pictures::cover(
            Loaded::Whole,
            &cards::poster(clip),
            px(0.),
            (w, h),
            window,
            cx,
        )
        .absolute()
        .left(px(x))
        .top(px(y))
    };
    let mut tile = tile.child(picture(clips[0], 0., 0., main, height));
    if clips.len() > 2 {
        tile = tile
            .child(picture(clips[1], main + GAP, 0., side, small))
            .child(picture(
                clips[2],
                main + GAP,
                small + GAP,
                side,
                height - small - GAP,
            ));
    }
    tile
}

impl Render for AlbumsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = store(cx);
        let (albums, matches) = {
            let store = entity.read(cx);
            (store.albums.clone(), store.matches.clone())
        };
        let find = |id: &i64| -> Option<(&Match, &Clip)> {
            let mut all = matches
                .iter()
                .flat_map(|m| m.clips.iter().map(move |c| (m, c)));
            all.find(|(_, c)| c.id == *id)
        };
        let width = f32::from(window.viewport_size().width) - theme::RAIL - 2. * theme::GUTTER;
        let open = self.open.and_then(|id| albums.iter().find(|a| a.id == id));
        let page = div().px(px(theme::GUTTER)).pt(px(18.)).pb(px(40.));
        let Some(album) = open else {
            let count = ((width + 16.) / 276.).floor().max(1.);
            let card = ((width + 16.) / count - 16.).floor();
            let cards = albums.iter().enumerate().map(|(index, album)| {
                let id = album.id;
                let own = ElementId::from(("album", id as u64));
                let touch = motion::touch(&own, window, cx);
                let up = 5. * touch.hover - 4. * touch.press;
                let clips: Vec<&Clip> = album
                    .clips
                    .iter()
                    .filter_map(find)
                    .map(|(_, c)| c)
                    .collect();
                let entries = album.clone();
                let whole = div()
                    .id(own)
                    .w(px(card))
                    .cursor_pointer()
                    .child(
                        div()
                            .relative()
                            .top(px(-up))
                            .rounded(theme::CARD_CORNER)
                            .shadow(theme::lift(touch.hover))
                            .child(album_cover(&clips, card, window, cx))
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .rounded(theme::CARD_CORNER)
                                    .border_2()
                                    .border_color(theme::accent().opacity(0.9 * touch.hover)),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(10.))
                            .child(heading(album.name.clone()).text_size(px(14.))),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::text_muted())
                            .child(format::count(clips.len(), "clip")),
                    )
                    .drag_over::<Dragged>(|s, _, _, _| s.opacity(0.7))
                    .on_drop(move |dragged: &Dragged, _, cx| {
                        let clip = dragged.clip;
                        store(cx).update(cx, |s, cx| s.put_in_album(id, &[clip], true, cx));
                    })
                    .on_click(move |_, window, cx| shell::go(Place::Album(id), window, cx))
                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                        overlay::menu(event.position, album_actions(&entries), window, cx);
                    });
                touch.attach(whole).arrive(1 + index, window, cx)
            });
            let cards: Vec<_> = cards.collect();
            let new = Button::new("new", "New album")
                .icon("folder-plus-bold")
                .main()
                .on_click(|_, window, cx| ask_for_new(window, cx));
            let top = div()
                .flex()
                .items_center()
                .child(title("Albums"))
                .child(div().flex_1())
                .child(new);
            if cards.is_empty() {
                return div().size_full().child(page.child(top)).child(
                    div().absolute().inset_0().top(px(60.)).child(nothing(
                        "folders",
                        "No albums yet",
                        "Collect clips that belong together, like your best aces or one evening.",
                    )),
                );
            }
            let grid = div()
                .mt(px(20.))
                .flex()
                .flex_wrap()
                .gap(px(16.))
                .children(cards);
            return div()
                .size_full()
                .child(Scroller::new("albums", page.child(top).child(grid)));
        };

        let clips: Vec<(&Match, &Clip)> = album.clips.iter().filter_map(find).collect();
        let ids: Rc<Vec<i64>> = Rc::new(clips.iter().map(|(_, c)| c.id).collect());
        let count = ((width + 16.) / 296.).floor().max(1.);
        let card = ((width + 16.) / count - 16.).floor();
        let id = album.id;
        let cards = clips.iter().enumerate().map(|(index, (found, clip))| {
            let options = Options {
                scope: "album",
                list: ids.clone(),
                album: Some(id),
                ..Default::default()
            };
            clip_card(found, clip, card, options, window, cx).arrive(1 + index, window, cx)
        });
        let cards: Vec<_> = cards.collect();
        let (play, montage, entries) = (ids.clone(), ids.clone(), album.clone());
        let length: u32 = clips.iter().map(|(_, c)| c.kept_ms()).sum();
        let top = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(icon("folder-open-fill", 26., theme::accent()))
            .child(title(album.name.clone()))
            .child(
                div()
                    .ml(px(6.))
                    .text_color(theme::text_muted())
                    .child(format!(
                        "{}, {}",
                        format::count(clips.len(), "clip"),
                        format::length(length)
                    )),
            )
            .child(div().flex_1())
            .when(!clips.is_empty(), |s| {
                s.child(
                    Button::new("play", "Play all")
                        .icon("play-fill")
                        .main()
                        .on_click(move |_, window, cx| {
                            shell::open_clip(play[0], play.clone(), None, window, cx);
                        }),
                )
                .child(
                    Button::new("montage", "Make a montage")
                        .icon("magic-wand-fill")
                        .on_click(move |_, window, cx| editor::montage(&montage, window, cx)),
                )
            })
            .child(
                Button::icon_only("more", "dots-three-bold", "More").on_click(
                    move |event, window, cx| {
                        overlay::menu(event.position(), album_actions(&entries), window, cx);
                    },
                ),
            );
        if cards.is_empty() {
            return div().size_full().child(page.child(top)).child(
                div().absolute().inset_0().top(px(60.)).child(nothing(
                    "folder-open",
                    "Nothing in here yet",
                    "Right-click a clip and choose “Add to album”, or drag it onto the album.",
                )),
            );
        }
        let grid = div()
            .mt(px(22.))
            .flex()
            .flex_wrap()
            .gap(px(16.))
            .children(cards);
        let content = page.child(top).child(grid);
        div()
            .size_full()
            .child(Scroller::new("album", content).key(id as u64))
    }
}
