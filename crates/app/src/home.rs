//! The first page: the last match, the best clips, and what was done lately.

use crate::cards::{self, Options, clip_card};
use crate::controls::{Button, heading, icon, nothing, pill};
use crate::pictures::{self, Kind as Loaded};
use crate::scroller::Scroller;
use crate::shell::{self, Place};
use crate::store::{store, unix_time};
use crate::{editor, format, games, theme};
use gpui::prelude::*;
use gpui::*;
use library::{Clip, Match, Outcome};
use std::rc::Rc;

pub struct HomePage;

impl HomePage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe(&store(cx), |_, _, cx| cx.notify()).detach();
        games::observe(cx);
        Self
    }
}

pub fn outcome_color(outcome: Outcome) -> Hsla {
    match outcome {
        Outcome::Won => theme::green(),
        Outcome::Lost => theme::red(),
        Outcome::Draw => theme::text_muted(),
    }
}

/// The last match, large, over a soft version of its best picture.
fn last_match(found: &Match, width: f32, window: &mut Window, cx: &mut App) -> Div {
    const HEIGHT: f32 = 264.;
    let mut best: Vec<&Clip> = found.clips.iter().collect();
    best.sort_by_key(|clip| std::cmp::Reverse(clip.score()));
    let ids: Rc<Vec<i64>> = Rc::new(found.clips.iter().map(|c| c.id).collect());
    let (kills, heads) = found
        .clips
        .iter()
        .map(Clip::kills)
        .fold((0, 0), |sum, clip| (sum.0 + clip.0, sum.1 + clip.1));
    let view = window.current_view();
    let soft = best
        .first()
        .and_then(|clip| pictures::get(Loaded::Soft, &cards::poster(clip), (1, 1), view, cx));
    let fact = |picture: &'static str, value: String, name: &'static str| {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .size(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .bg(white().opacity(0.09))
                    .child(icon(picture, 19., white())),
            )
            .child(
                div()
                    .child(
                        div()
                            .text_size(px(16.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::BOLD)
                            .child(value),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(14.))
                            .text_color(white().opacity(0.65))
                            .child(name),
                    ),
            )
    };
    let share = if kills > 0 { heads * 100 / kills } else { 0 };
    let (watch, montage) = (ids.clone(), ids.clone());
    let words = div()
        .absolute()
        .left(px(30.))
        .top(px(26.))
        .bottom(px(26.))
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(white().opacity(0.75))
                .child(format!(
                    "{}, {}",
                    found.game.name(),
                    format::when(found.started, unix_time())
                )),
        )
        .child(
            div()
                .mt(px(4.))
                .flex()
                .items_center()
                .gap(px(14.))
                .child(
                    div()
                        .text_size(px(38.))
                        .line_height(px(48.))
                        .font_weight(FontWeight::BOLD)
                        .child(found.heading().to_owned()),
                )
                .children(found.result().zip(found.outcome).map(|(text, outcome)| {
                    pill(text, outcome_color(outcome)).h(px(28.)).px(px(12.))
                })),
        )
        .child(
            div()
                .mt(px(18.))
                .flex()
                .gap(px(26.))
                .child(fact(
                    "film-strip-fill",
                    found.clips.len().to_string(),
                    "Clips",
                ))
                .when(kills > 0, |s| {
                    s.child(fact("skull-fill", kills.to_string(), "Kills in clips"))
                        .child(fact("crosshair-fill", format!("{share}%"), "Headshots"))
                }),
        )
        .child(div().flex_1())
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(
                    Button::new("watch", "Watch")
                        .icon("play-fill")
                        .main()
                        .large()
                        .on_click(move |_, window, cx| {
                            if let Some(&first) = watch.first() {
                                shell::open_clip(first, watch.clone(), None, window, cx);
                            }
                        }),
                )
                .child(
                    Button::new("montage", "Make a montage")
                        .icon("magic-wand-fill")
                        .large()
                        .on_click(move |_, window, cx| editor::montage(&montage, window, cx)),
                ),
        );
    // The best pictures stand in a fan on the right.
    let shown = if width > 980. { 3 } else { 2 };
    let stack = best
        .iter()
        .take(shown)
        .enumerate()
        .rev()
        .map(|(index, clip)| {
            let shrink = 1. - 0.13 * index as f32;
            let (w, h) = ((336. * shrink).round(), (189. * shrink).round());
            let right = 34. + index as f32 * 92.;
            let (id, list) = (clip.id, ids.clone());
            let file = cards::poster(clip);
            div()
                .id(("best", index))
                .absolute()
                .right(px(right))
                .top(px((HEIGHT - h) / 2.))
                .rounded(theme::CARD_CORNER)
                .shadow(theme::shadow())
                .cursor_pointer()
                .child(pictures::cover(
                    Loaded::Whole,
                    &file,
                    theme::CARD_CORNER,
                    (w, h),
                    window,
                    cx,
                ))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(theme::CARD_CORNER)
                        .bg(black().opacity(0.26 * index as f32))
                        .border_1()
                        .border_color(white().opacity(0.12)),
                )
                .on_click(move |_, window, cx| {
                    shell::open_clip(id, list.clone(), None, window, cx);
                })
        });
    let stack: Vec<_> = stack.collect();
    let corner = px(18.);
    let dark = linear_gradient(
        90.,
        linear_color_stop(rgba(0x0b0c0ef2), 0.),
        linear_color_stop(rgba(0x0b0c0e66), 1.),
    );
    div()
        .relative()
        .w(px(width))
        .h(px(HEIGHT))
        .rounded(corner)
        .bg(theme::panel())
        .text_color(white())
        .children(soft.map(|soft| pictures::paint(soft.image, 0, corner)))
        .child(div().absolute().size_full().rounded(corner).bg(dark))
        .children(stack)
        .child(words)
}

/// A row of clips as wide as the page.
fn clip_row(
    clips: &[(&Match, &Clip)],
    width: f32,
    ranked: bool,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    const GAP: f32 = 16.;
    let count = ((width + GAP) / (252. + GAP)).floor().max(2.);
    let card = ((width + GAP) / count - GAP).floor();
    let list: Rc<Vec<i64>> = Rc::new(clips.iter().map(|(_, c)| c.id).collect());
    let cards = clips.iter().take(count as usize).enumerate();
    let cards = cards.map(|(index, (found, clip))| {
        let options = Options {
            list: list.clone(),
            ..Default::default()
        };
        let number = ranked.then(|| {
            div()
                .absolute()
                .right(px(10.))
                .top(px(card * 9. / 16. - 12.))
                .text_size(px(54.))
                .line_height(px(54.))
                .font_weight(FontWeight::BLACK)
                .text_color(theme::accent())
                .child((index + 1).to_string())
        });
        div()
            .relative()
            .child(clip_card(found, clip, card, options, window, cx))
            .children(number)
    });
    let cards: Vec<_> = cards.collect();
    div().mt(px(14.)).flex().gap(px(GAP)).children(cards)
}

impl Render for HomePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = store(cx);
        let width = f32::from(window.viewport_size().width) - theme::RAIL - 2. * theme::GUTTER;
        let matches = store.read(cx).matches.clone();
        let edits = store.read(cx).edits.clone();
        let Some(last) = matches.first() else {
            return div()
                .size_full()
                .relative()
                .child(nothing(
                    "film-strip",
                    "No clips yet",
                    "Start a game and press your clip key, or drop video files into this window.",
                ))
                .child(
                    div()
                        .absolute()
                        .top(px(22.))
                        .left(px(theme::GUTTER))
                        .right(px(theme::GUTTER))
                        .children(games::hint(cx)),
                );
        };
        let all = || {
            matches
                .iter()
                .flat_map(|m| m.clips.iter().map(move |c| (m, c)))
        };
        let mut recent: Vec<_> = all().collect();
        recent.sort_by_key(|(_, clip)| std::cmp::Reverse((clip.created, clip.id)));
        let mut best: Vec<_> = all().filter(|(_, clip)| clip.score() >= 20).collect();
        best.sort_by_key(|(_, clip)| std::cmp::Reverse(clip.score()));
        let section = |title: &'static str, about: &'static str, place: Place| {
            div()
                .mt(px(34.))
                .flex()
                .items_end()
                .child(
                    div()
                        .child(heading(title).text_size(px(18.)))
                        .child(div().text_color(theme::text_muted()).child(about)),
                )
                .child(div().flex_1())
                .child(
                    Button::new(title, "See all")
                        .quiet()
                        .after("caret-right-bold")
                        .on_click(move |_, window, cx| shell::go(place.clone(), window, cx)),
                )
        };
        let edits = (!edits.is_empty()).then(|| {
            let row = edits.iter().take(5).map(|edit| {
                crate::edits::edit_card(edit, ((width + 16.) / 5. - 16.).floor(), window, cx)
            });
            let row: Vec<_> = row.collect();
            div()
                .child(section("Keep editing", "Your latest edits", Place::Edits))
                .child(div().mt(px(14.)).flex().gap(px(16.)).children(row))
        });
        let content = div()
            .px(px(theme::GUTTER))
            .pt(px(22.))
            .pb(px(40.))
            .children(games::hint(cx))
            .child(last_match(last, width, window, cx))
            .child(section("Recent clips", "The newest first", Place::Library))
            .child(clip_row(&recent, width, false, window, cx))
            .when(best.len() > 3, |s| {
                s.child(section(
                    "Best of all",
                    "By kills, headshots and what you like",
                    Place::Stats,
                ))
                .child(clip_row(&best, width, true, window, cx))
            })
            .children(edits);
        div().size_full().child(Scroller::new("home", content))
    }
}
