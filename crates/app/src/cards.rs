//! A clip as it appears in lists: its picture, what happened in it, and what can be done with it.

use crate::controls::{Button, badge, icon};
use crate::graphics::{self, Hovered};
use crate::motion::{self, LIVELY, scaled};
use crate::overlay::{self, Entry};
use crate::pictures::{self, Kind as Loaded, strip_frame};
use crate::shell::{self, Place};
use crate::store::store;
use crate::{exports, format, theme};
use gpui::prelude::*;
use gpui::*;
use library::{Clip, Kind, Match};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

/// Height of the two lines below the picture.
pub const TEXT: f32 = 50.;

/// The file with a clip's picture.
pub fn poster(clip: &Clip) -> PathBuf {
    if clip.kind == Kind::Screenshot {
        clip.file.clone()
    } else {
        media::Preview::for_clip(&clip.file).poster
    }
}

/// An icon for what a clip shows.
pub fn symbol(clip: &Clip) -> &'static str {
    let title = clip.title.to_lowercase();
    let known = [
        ("ace", "crown-fill"),
        ("knife", "knife-fill"),
        ("zeus", "lightning-fill"),
        ("clutch", "shield-star-fill"),
        ("headshot", "crosshair-fill"),
        ("final", "trophy-fill"),
        ("kill", "skull-fill"),
        ("elimination", "skull-fill"),
    ];
    let found = known.iter().find(|(word, _)| title.contains(word));
    found.map_or(
        match clip.kind {
            Kind::Recording | Kind::Whole => "record-fill",
            Kind::Screenshot => "camera-fill",
            Kind::Imported => "download-simple-bold",
            Kind::Edited => "scissors-fill",
            _ => "bookmark-simple-fill",
        },
        |(_, icon)| icon,
    )
}

/// "Mirage, round 14, AK-47"
pub fn about(found: &Match, clip: &Clip) -> String {
    let parts = [
        Some(found.heading().to_owned()),
        clip.detail.clone(),
        clip.weapon.clone(),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// Everything that can be done with clips, for right-clicks and "more" buttons.
pub fn actions(clips: Vec<i64>, album: Option<i64>, cx: &App) -> Vec<Entry> {
    let store_now = store(cx);
    let all = store_now.read(cx);
    let Some((_, first)) = clips.first().and_then(|&id| all.find(id)) else {
        return Vec::new();
    };
    let single = clips.len() == 1;
    let (id, file, favorite) = (first.id, first.file.clone(), first.favorite);
    let video = first.kind != Kind::Screenshot;
    let mut entries = Vec::new();
    if single {
        entries.push(
            Entry::new("Open", move |window, cx| {
                shell::go(Place::clip(id), window, cx)
            })
            .icon("play"),
        );
    }
    if video {
        let own = clips.clone();
        entries.push(
            Entry::new(
                if single {
                    "Edit"
                } else {
                    "Combine in the editor"
                },
                move |window, cx| shell::edit_clips(&own, window, cx),
            )
            .icon("scissors"),
        );
    }
    if single && video {
        entries.push(
            Entry::new("Copy clip", move |window, cx| {
                exports::copy_clip(id, window, cx);
            })
            .icon("copy"),
        );
        entries.push(
            Entry::new("Export…", move |window, cx| {
                exports::ask_for_clip(id, window, cx)
            })
            .icon("export"),
        );
    }
    entries.push(Entry::heading(""));
    let own = clips.clone();
    entries.push(
        Entry::new(
            if favorite {
                "Remove from favorites"
            } else {
                "Add to favorites"
            },
            move |_, cx| store(cx).update(cx, |s, cx| s.set_favorite(&own, !favorite, cx)),
        )
        .icon(if favorite { "star-fill" } else { "star" })
        .keys("F"),
    );
    let own = clips.clone();
    entries.push(
        Entry::new("Add to album…", move |window, cx| {
            let at = window.mouse_position();
            overlay::menu(at, albums(own.clone(), cx), window, cx);
        })
        .icon("folder-plus"),
    );
    if let Some(album) = album {
        let own = clips.clone();
        entries.push(
            Entry::new("Remove from this album", move |_, cx| {
                store(cx).update(cx, |s, cx| s.put_in_album(album, &own, false, cx));
            })
            .icon("minus-circle"),
        );
    }
    if single {
        let title = first.title.clone();
        entries.push(
            Entry::new("Rename…", move |window, cx| {
                let done = move |name: String, _: &mut Window, cx: &mut App| {
                    store(cx).update(cx, |s, cx| s.set_title(id, &name, cx));
                };
                overlay::ask("Rename clip", &title, "Rename", done, window, cx);
            })
            .icon("pencil-simple"),
        );
        entries.push(
            Entry::new("Show in folder", move |_, cx| cx.reveal_path(&file)).icon("folder-open"),
        );
    }
    entries.push(Entry::heading(""));
    entries.push(
        Entry::new("Move to trash", move |_, cx| {
            store(cx).update(cx, |s, cx| s.trash(clips.clone(), cx));
        })
        .icon("trash")
        .keys("Del")
        .danger(),
    );
    entries
}

/// Albums to put clips into, and a new one.
pub fn albums(clips: Vec<i64>, cx: &App) -> Vec<Entry> {
    let own = clips.clone();
    let mut entries = vec![
        Entry::new("New album…", move |window, cx| {
            let own = own.clone();
            let done = move |name: String, _: &mut Window, cx: &mut App| {
                store(cx).update(cx, |s, cx| s.add_album(&name, &own, cx));
            };
            overlay::ask("New album", "", "Create", done, window, cx);
        })
        .icon("plus"),
        Entry::heading(""),
    ];
    for album in &store(cx).read(cx).albums {
        let (own, id) = (clips.clone(), album.id);
        let inside = clips.iter().all(|clip| album.clips.contains(clip));
        entries.push(
            Entry::new(album.name.clone(), move |_, cx| {
                store(cx).update(cx, |s, cx| s.put_in_album(id, &own, !inside, cx));
            })
            .icon("folder")
            .checked(inside),
        );
    }
    entries
}

/// One mark per kill, brighter for headshots.
pub fn pips(clip: &Clip) -> Option<Div> {
    let kills = clip.markers.iter().filter(|m| m.is_kill());
    let pips = kills.take(8).map(|marker| {
        div()
            .w(px(4.))
            .h(px(11.))
            .rounded(px(2.))
            .bg(if marker.is_headshot() {
                theme::accent()
            } else {
                white()
            })
    });
    let pips: Vec<_> = pips.collect();
    (!pips.is_empty()).then(|| badge(None, "").gap(px(3.)).children(pips))
}

/// How a card behaves in the list it is part of.
#[derive(Clone, Default)]
pub struct Options {
    /// The list, if the same clip can be in several at once.
    pub scope: &'static str,
    /// The clips to page through in the player.
    pub list: Rc<Vec<i64>>,
    /// Chosen with the keyboard.
    pub chosen: bool,
    /// Ticked, while several clips are being picked.
    pub ticked: Option<bool>,
    pub album: Option<i64>,
    /// What a click does instead of opening the clip.
    pub tick: Option<Rc<dyn Fn(i64, bool, &mut App)>>,
}

pub fn clip_card(
    found: &Match,
    clip: &Clip,
    width: f32,
    options: Options,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = clip.id;
    let height = (width * 9. / 16.).round();
    let view = window.current_view();
    let scale = window.scale_factor();
    let size = (
        (width * scale).round() as u32,
        (height * scale).round() as u32,
    );
    let own_id = ElementId::from((ElementId::from(options.scope), id.to_string()));
    let touch = motion::touch(&own_id, window, cx);
    let (warm, press) = (touch.hover, touch.press);
    let hover = graphics::hovered(id, cx).filter(|_| touch.over);
    let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let picture = picture(clip, (width, height), hover.as_ref(), view, window, cx);
    let measure = place.clone();
    // It comes closer under the mouse, and gives way when it is pressed.
    let grown = 4. * warm - 4.5 * press;
    let liked = ElementId::from((own_id.clone(), "liked"));
    let liked = motion::follow(liked, f32::from(clip.favorite), LIVELY, window, cx);
    let (over, picking) = (warm > 0.02, options.ticked.is_some());
    let ticked = options.ticked == Some(true);
    let ring = (options.chosen || ticked).then(|| {
        let color = if ticked {
            theme::accent()
        } else {
            theme::text()
        };
        div()
            .absolute()
            .inset(px(-4.))
            .rounded(theme::CARD_CORNER + px(4.))
            .border_2()
            .border_color(color)
    });
    let star = (over || clip.favorite) && !picking;
    let star = star.then(|| {
        let (name, color) = if clip.favorite {
            ("star-fill", theme::accent())
        } else {
            ("star-bold", white())
        };
        div()
            .id("star")
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::CONTROL_CORNER)
            .bg(theme::shade())
            .hover(|s| s.bg(black()))
            .when(!clip.favorite, |s| s.opacity(warm))
            .child(scaled(
                icon(name, 16., color),
                if clip.favorite { 0.3 + 0.7 * liked } else { 1. },
            ))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                store(cx).update(cx, |s, cx| s.toggle_favorite(id, cx));
            })
    });
    let tick = options.tick.clone().filter(|_| over || picking).map(|act| {
        div()
            .id("tick")
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::CONTROL_CORNER)
            .bg(if ticked {
                theme::accent()
            } else {
                theme::shade()
            })
            .when(!picking, |s| s.opacity(warm))
            .child(if ticked {
                icon("check-bold", 16., theme::on_accent())
            } else {
                icon("square-bold", 16., white())
            })
            .on_click(move |event, _, cx| {
                cx.stop_propagation();
                act(id, event.modifiers().shift, cx);
            })
    });
    let top = div()
        .absolute()
        .top(px(8.))
        .left(px(8.))
        .right(px(8.))
        .flex()
        .gap(px(6.))
        .children(tick)
        .child(badge(Some(symbol(clip)), "").h(px(28.)))
        .child(div().flex_1())
        .children(star);
    let length = (clip.kind != Kind::Screenshot)
        .then(|| badge(None, format::length(clip.kept_ms())).font_features(theme::steady_digits()));
    let bottom = div()
        .absolute()
        .bottom(px(8.))
        .left(px(8.))
        .right(px(8.))
        .flex()
        .items_end()
        .children(pips(clip))
        .child(div().flex_1())
        .children(length);
    let line = hover.as_ref().and_then(|hover| {
        let part = hover.scrub.unwrap_or(hover.part);
        (hover.scrub.is_some() || hover.video.is_some()).then(|| {
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .h(px(3.))
                .w(relative(part.clamp(0., 1.)))
                .bg(theme::accent())
        })
    });

    let own = clip.clone();
    let (bounds, scrubbed) = (place.clone(), place.clone());
    let (list, act) = (options.list.clone(), options.tick.clone());
    let album = options.album;
    let menu = move |at: Point<Pixels>, window: &mut Window, cx: &mut App| {
        overlay::menu(at, actions(vec![id], album, cx), window, cx);
    };
    let more = menu;
    let footage = div()
        .id("footage")
        .relative()
        .w(px(width))
        .h(px(height))
        .child(
            canvas(move |area, _, _| measure.set(area), |_, _, _, _| ())
                .absolute()
                .size_full(),
        )
        .children(ring)
        .child(
            div()
                .absolute()
                .inset(px(-grown))
                .rounded(theme::CARD_CORNER)
                .when(warm > 0.01, |s| s.shadow(theme::lift(warm)))
                .child(picture)
                .child(shade_edges())
                .child(
                    div()
                        .absolute()
                        .size_full()
                        .rounded(theme::CARD_CORNER)
                        .overflow_hidden()
                        .children(line),
                )
                .when(warm > 0.01, |s| {
                    s.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(theme::CARD_CORNER)
                            .border_2()
                            .border_color(theme::accent().opacity(0.9 * warm)),
                    )
                }),
        )
        .child(top)
        .child(bottom)
        .on_mouse_move(move |event, _, cx| {
            // The lower part of the picture scrubs, the rest lets the clip play.
            let area = scrubbed.get();
            let at = event.position - area.origin;
            let scrubs = at.y > area.size.height * 0.68;
            let part = f32::from(at.x) / f32::from(area.size.width).max(1.);
            graphics::scrub(id, scrubs.then_some(part.clamp(0., 1.)), cx);
        });
    let title = div()
        .flex_1()
        .truncate()
        .font_weight(FontWeight::SEMIBOLD)
        .child(clip.title.clone());
    let details = about(found, clip);
    let buttons = over.then(|| {
        div()
            .relative()
            .left(px(10. * (1. - warm)))
            .opacity(warm)
            .flex()
            .gap(px(2.))
            .when(clip.kind != Kind::Screenshot, |s| {
                s.child(
                    Button::icon_only("copy", "copy-bold", "Copy clip")
                        .small()
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            exports::copy_clip(id, window, cx);
                        }),
                )
                .child(
                    Button::icon_only("edit", "scissors-bold", "Edit")
                        .small()
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            shell::edit_clips(&[id], window, cx);
                        }),
                )
            })
            .child(
                Button::icon_only("more", "dots-three-bold", "More")
                    .small()
                    .on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        more(event.position(), window, cx);
                    }),
            )
    });
    let dragged = Dragged::new(clip);
    let feels = touch.clone();
    let whole = div()
        .id(own_id)
        .role(Role::Button)
        .aria_label(format!("{}, {}", clip.title, about(found, clip)))
        .w(px(width))
        .cursor_pointer()
        .child(footage)
        .child(
            div()
                .h(px(TEXT))
                .pt(px(9.))
                .flex()
                .gap(px(6.))
                .child(
                    div().flex_1().min_w_0().child(title).child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(theme::text_muted())
                            .child(details),
                    ),
                )
                .children(buttons),
        )
        .on_hover(move |inside, _, cx| {
            feels.hovering(*inside, cx);
            if *inside {
                graphics::enter(&own, size, view, cx);
            } else {
                graphics::leave(Some(id), cx);
            }
        })
        .on_click(move |event, window, cx| {
            if let Some(act) = act
                .as_ref()
                .filter(|_| picking || event.modifiers().control)
            {
                return act(id, event.modifiers().shift, cx);
            }
            shell::open_clip(id, list.clone(), Some(bounds.get()), window, cx);
        })
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            menu(event.position, window, cx);
        })
        .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()));
    touch.attach_press(whole)
}

/// A clip on its way to an album or into the editor. It never leaves the window as it is: the file
/// holds every voice on a track of its own, also muted ones.
#[derive(Clone)]
pub struct Dragged {
    pub clip: i64,
    title: SharedString,
    poster: PathBuf,
}

impl Dragged {
    pub fn new(clip: &Clip) -> Self {
        Self {
            title: clip.title.clone().into(),
            poster: poster(clip),
            clip: clip.id,
        }
    }
}

impl Render for Dragged {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let place = (160., 90.);
        let corner = theme::CONTROL_CORNER;
        div()
            .relative()
            .opacity(0.92)
            .rounded(corner)
            .shadow(theme::shadow())
            .child(pictures::cover(
                Loaded::Whole,
                &self.poster,
                corner,
                place,
                window,
                cx,
            ))
            .child(
                badge(None, self.title.clone())
                    .absolute()
                    .left(px(6.))
                    .bottom(px(6.)),
            )
    }
}

/// Darkens the top and bottom of a picture a little, so labels stay readable.
fn shade_edges() -> Div {
    let part = |angle: f32| {
        linear_gradient(
            angle,
            linear_color_stop(black().opacity(0.34), 0.),
            linear_color_stop(black().opacity(0.), 1.),
        )
    };
    let edge = || div().absolute().left_0().right_0().h(px(56.));
    div()
        .absolute()
        .size_full()
        .child(edge().top_0().rounded_t(theme::CARD_CORNER).bg(part(180.)))
        .child(edge().bottom_0().rounded_b(theme::CARD_CORNER).bg(part(0.)))
}

fn picture(
    clip: &Clip,
    place: (f32, f32),
    hover: Option<&Hovered>,
    view: EntityId,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let corner = theme::CARD_CORNER;
    if let Some(at) = hover.and_then(|hover| hover.scrub) {
        let file = media::Preview::for_clip(&clip.file).strip;
        if let Some(strip) = pictures::get(Loaded::Strip, &file, (1, 1), view, cx) {
            let frame = pictures::paint(strip.image, strip_frame(at), corner);
            return div().absolute().size_full().child(frame);
        }
    }
    let poster = pictures::cover(Loaded::Whole, &poster(clip), corner, place, window, cx);
    let video = hover.and_then(|hover| hover.video.clone());
    // As large as the card is right now, which grows a little under the mouse.
    poster
        .absolute()
        .size_full()
        .children(video.map(|image| pictures::paint(image, 0, corner)))
}
