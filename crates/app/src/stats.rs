//! Numbers from the clips in the library.

use crate::controls::{heading, icon, nothing, title};
use crate::home::outcome_color;
use crate::library_page::game_symbol;
use crate::motion::{self, Arrive};
use crate::scroller::Scroller;
use crate::shell;
use crate::store::{store, unix_time};
use crate::{format, theme};
use gpui::prelude::*;
use gpui::*;
use library::{Clip, Outcome};
use std::collections::HashMap;

pub struct StatsPage;

impl StatsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe(&store(cx), |_, _, cx| cx.notify()).detach();
        Self
    }
}

const DAYS: usize = 21;

fn panel(name: &'static str, about: &'static str, content: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .p(px(20.))
        .rounded(px(14.))
        .bg(theme::panel())
        .child(heading(name))
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::text_muted())
                .child(about),
        )
        .child(div().mt(px(16.)).child(content))
}

/// Lines with a bar each, the longest first.
fn bars(rows: Vec<(SharedString, usize, Option<Hsla>, SharedString)>, grown: &[f32]) -> Div {
    let most = rows.iter().map(|row| row.1).max().unwrap_or(1).max(1) as f32;
    let rows = rows
        .into_iter()
        .enumerate()
        .map(|(index, (name, value, color, text))| {
            let search = name.to_string();
            let grown = grown[index.min(grown.len() - 1)];
            div()
                .id(("bar", index))
                .h(px(32.))
                .flex()
                .items_center()
                .gap(px(12.))
                .cursor_pointer()
                .child(div().w(px(120.)).flex_none().truncate().child(name))
                .child(
                    div()
                        .flex_1()
                        .h(px(10.))
                        .rounded_full()
                        .bg(theme::control())
                        .child(
                            div()
                                .h_full()
                                .w(relative((value as f32 / most * grown).max(0.02)))
                                .rounded_full()
                                .bg(color.unwrap_or(theme::accent())),
                        ),
                )
                .child(
                    div()
                        .w(px(84.))
                        .flex_none()
                        .text_right()
                        .font_features(theme::steady_digits())
                        .text_color(theme::text_muted())
                        .child(text),
                )
                .on_click(move |_, window, cx| shell::search_for(search.clone(), window, cx))
        });
    div().children(rows.collect::<Vec<_>>())
}

impl Render for StatsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Bars grow one after the other when the page comes in.
        let grown: Vec<f32> = (0..15).map(|n| motion::arrived(n, window, cx)).collect();
        let entity = store(cx);
        let store = entity.read(cx);
        let clips: Vec<&Clip> = store.clips().map(|(_, c)| c).collect();
        if clips.is_empty() {
            return div().size_full().child(nothing(
                "chart-bar",
                "No numbers yet",
                "They come from your clips: kills, weapons, maps and how often you win.",
            ));
        }
        let (kills, heads) = clips
            .iter()
            .map(|c| c.kills())
            .fold((0, 0), |sum, clip| (sum.0 + clip.0, sum.1 + clip.1));
        let decided = |wanted: Outcome| {
            store
                .matches
                .iter()
                .filter(|m| m.outcome == Some(wanted))
                .count()
        };
        let (won, lost) = (decided(Outcome::Won), decided(Outcome::Lost));
        let length: u64 = clips.iter().map(|c| u64::from(c.kept_ms())).sum();
        let counting = grown[4];
        let tile = |picture: &'static str, value: String, name: &'static str| {
            div()
                .flex_1()
                .min_w_0()
                .p(px(18.))
                .rounded(px(14.))
                .bg(theme::panel())
                .child(icon(picture, 22., theme::accent()))
                .child(
                    div()
                        .mt(px(12.))
                        .text_size(px(28.))
                        .line_height(px(34.))
                        .font_weight(FontWeight::BOLD)
                        .font_features(theme::steady_digits())
                        .child(value),
                )
                .child(div().truncate().text_color(theme::text_muted()).child(name))
        };
        let up = |value: usize| (value as f32 * counting).round() as usize;
        let part = |a: usize, b: usize| {
            let share = (a * 100).checked_div(b);
            share.map_or_else(|| "–".into(), |share| format!("{}%", up(share)))
        };
        let tiles = div()
            .mt(px(18.))
            .flex()
            .gap(px(14.))
            .child(tile(
                "film-strip-fill",
                up(clips.len()).to_string(),
                "Clips",
            ))
            .child(tile("skull-fill", up(kills).to_string(), "Kills in clips"))
            .child(tile("crosshair-fill", part(heads, kills), "Headshots"))
            .child(tile("trophy-fill", part(won, won + lost), "Matches won"))
            .child(tile(
                "timer-fill",
                format::length(length as u32),
                "Length of all clips",
            ));

        // Clips per day, today on the right.
        let today = unix_time() / 86_400;
        let mut days = [0usize; DAYS];
        for clip in &clips {
            let ago = (today - clip.created / 86_400).max(0) as usize;
            if ago < DAYS {
                days[DAYS - 1 - ago] += 1;
            }
        }
        let most = days.iter().copied().max().unwrap_or(1).max(1) as f32;
        let columns = days.iter().enumerate().map(|(index, &count)| {
            let ago = DAYS - 1 - index;
            div()
                .flex_1()
                .h_full()
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .gap(px(6.))
                .when(count > 0, |s| {
                    s.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme::text_muted())
                            .child(count.to_string()),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .max_w(px(26.))
                        .h(px((count as f32 / most * 110. * grown[index / 2]).max(4.)))
                        .rounded(px(5.))
                        .bg(if count > 0 {
                            theme::accent()
                        } else {
                            theme::control()
                        }),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(theme::text_faint())
                        .child(if ago == 0 {
                            "Today".to_owned()
                        } else if ago.is_multiple_of(5) {
                            format!("−{ago} d")
                        } else {
                            String::new()
                        }),
                )
        });
        let columns = div()
            .h(px(164.))
            .flex()
            .gap(px(6.))
            .children(columns.collect::<Vec<_>>());

        let mut weapons: HashMap<&str, usize> = HashMap::new();
        for clip in &clips {
            if let Some(weapon) = &clip.weapon {
                *weapons.entry(weapon).or_default() += clip.kills().0;
            }
        }
        let mut weapons: Vec<_> = weapons.into_iter().filter(|w| w.1 > 0).collect();
        weapons.sort_by_key(|w| (std::cmp::Reverse(w.1), w.0));
        let weapons = weapons.into_iter().take(8).map(|(name, count)| {
            (
                name.to_owned().into(),
                count,
                None,
                format::count(count, "kill").into(),
            )
        });
        let mut maps: HashMap<&str, (usize, usize, usize)> = HashMap::new();
        for found in &store.matches {
            let map = maps.entry(found.heading()).or_default();
            map.0 += 1;
            map.1 += usize::from(found.outcome == Some(Outcome::Won));
            map.2 += usize::from(found.outcome == Some(Outcome::Lost));
        }
        let mut maps: Vec<_> = maps.into_iter().collect();
        maps.sort_by_key(|m| (std::cmp::Reverse(m.1.0), m.0));
        let maps = maps.into_iter().take(8).map(|(name, (played, won, lost))| {
            let better = if won >= lost {
                Outcome::Won
            } else {
                Outcome::Lost
            };
            let text = format!("{won} won, {lost} lost");
            (
                name.to_owned().into(),
                played,
                Some(outcome_color(better)),
                text.into(),
            )
        });
        let mut moments: HashMap<&str, usize> = HashMap::new();
        for clip in &clips {
            *moments.entry(&clip.title).or_default() += 1;
        }
        let mut moments: Vec<_> = moments.into_iter().collect();
        moments.sort_by_key(|m| (std::cmp::Reverse(m.1), m.0));
        let moments = moments.into_iter().take(8).map(|(name, count)| {
            (
                name.to_owned().into(),
                count,
                Some(theme::blue()),
                format::count(count, "clip").into(),
            )
        });
        let mut games: HashMap<&str, (usize, u64, &'static str)> = HashMap::new();
        for found in &store.matches {
            let game = games.entry(found.game.name()).or_default();
            game.0 += found.clips.len();
            game.1 += found.clips.iter().map(|c| c.bytes).sum::<u64>();
            game.2 = game_symbol(&found.game);
        }
        let mut games: Vec<_> = games.into_iter().collect();
        games.sort_by_key(|g| std::cmp::Reverse(g.1.0));
        let games = games.into_iter().map(|(name, (count, bytes, picture))| {
            div()
                .h(px(44.))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(icon(picture, 20., theme::text_muted()))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name.to_owned()),
                )
                .child(div().text_color(theme::text_muted()).child(format!(
                    "{}, {}",
                    format::count(count, "clip"),
                    format::bytes(bytes)
                )))
        });
        let games = div().children(games.collect::<Vec<_>>());
        let line = || div().mt(px(14.)).flex().gap(px(14.));
        let content = div()
            .px(px(theme::GUTTER))
            .pt(px(18.))
            .pb(px(40.))
            .child(title("Stats"))
            .child(tiles.arrive(1, window, cx))
            .child(
                line()
                    .child(panel("Clips per day", "The last three weeks", columns))
                    .arrive(3, window, cx),
            )
            .child(
                line()
                    .arrive(5, window, cx)
                    .child(panel(
                        "Weapons",
                        "Kills in your clips",
                        bars(weapons.collect(), &grown),
                    ))
                    .child(panel(
                        "Maps",
                        "Matches with clips",
                        bars(maps.collect(), &grown),
                    )),
            )
            .child(
                line()
                    .arrive(7, window, cx)
                    .child(panel(
                        "Moments",
                        "What you clip most",
                        bars(moments.collect(), &grown),
                    ))
                    .child(panel("Games", "Clips and the space they take", games)),
            );
        div().size_full().child(Scroller::new("stats", content))
    }
}
