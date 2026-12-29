//! The library: matches as headings, with their clips in rows below.

use crate::grid::{Grid, Rect};
use crate::pictures::{Kind, Picture};
use crate::root::{self, Hover, Root, Section, plain_page, unix_time};
use crate::{format, theme};
use gpui::prelude::*;
use gpui::*;
use library::{Clip, Match};
use std::time::Instant;

/// Space above the first match and below the last one.
const TOP: f32 = 6.;
const BOTTOM: f32 = 40.;

impl Root {
    pub fn library_page(
        &mut self,
        view: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let width = view.0 - theme::SIDEBAR - theme::GUTTER;
        let height = view.1 - theme::TOP_BAR;
        let shown = self.shown.clone();
        if shown.is_empty() {
            return self.empty_page(cx);
        }
        self.grid = Grid::new(width, shown.iter().map(|m| m.clips.len()));
        let end = TOP + self.grid.height() + BOTTOM - height;
        if self.scroll.step(Instant::now(), end) {
            self.moving = true;
            // The clips move under a mouse that stays where it is.
            self.hover = self.hovered(window.mouse_position());
        }
        if cx.reduce_motion() {
            while self.scroll.step(Instant::now(), end) {}
        }

        let offset =
            TOP - (self.scroll.at() * window.scale_factor()).round() / window.scale_factor();
        let now = unix_time();
        let mut page = div();
        for index in self.grid.visible(-offset, height - offset) {
            let found = &shown[index];
            let heading = heading(found, now)
                .top(px(offset + self.grid.heading(index)))
                .w(px(width));
            page = page.child(heading);
            for (number, clip) in found.clips.iter().enumerate() {
                let card = self.grid.card(index, number);
                if offset + card.y + card.h > 0. && offset + card.y < height {
                    let picture = self.grid.picture(index, number);
                    page = page.child(self.card(clip, picture, offset, window, cx));
                }
            }
        }
        page.child(self.scrollbar(view, end, cx))
            .on_mouse_move(cx.listener(|root, event: &MouseMoveEvent, _, cx| {
                let hover = root.hovered(event.position);
                if hover != root.hover {
                    root.hover = hover;
                    cx.notify();
                }
            }))
            .on_mouse_exit(cx.listener(|root, _, _, cx| {
                root.hover = None;
                cx.notify();
            }))
            .on_scroll(cx.listener(|root, event: &ScrollEvent, _, cx| {
                // One notch is three lines, and moves by about half a row of clips.
                let distance = f32::from(event.delta.pixel_delta(px(40.)).y);
                root.scroll.by(-distance);
                cx.notify();
            }))
    }

    fn empty_page(&self, cx: &App) -> Div {
        let text = self.search.read(cx).text();
        if !text.trim().is_empty() {
            return plain_page(
                "Nothing found",
                format!("No clips match “{}”.", text.trim()),
            );
        }
        match self.section {
            Section::Favorites => plain_page(
                "No favorites yet",
                "Press F while watching a clip, or right-click one in the library.",
            ),
            _ => plain_page("No clips yet", "The clips you save show up here."),
        }
    }

    fn card(
        &mut self,
        clip: &Clip,
        place: Rect,
        offset: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = clip.id;
        let scale = window.scale_factor();
        let pixels = |length: f32| (length * scale).round() as u32;
        let size = (pixels(place.w), pixels(place.h));
        // The open clip's picture is in the player.
        let away = self.open.as_ref().is_some_and(|open| open.clip.id == id);
        let poster = self.pictures.get(Kind::Poster, clip, size, cx);
        self.moving |= poster.as_ref().is_some_and(|p| p.opacity < 1.);
        let hover = self.hover.filter(|hover| hover.clip == id && !away);
        let strip = hover.and_then(|_| self.pictures.get(Kind::Strip, clip, size, cx));
        let picture = match (&hover, strip) {
            (Some(hover), Some(strip)) => Some((strip, strip_frame(hover.at))),
            _ => poster.map(|poster| (poster, 0)),
        };
        let chosen = self.selected == Some(id);
        let label = div()
            .flex()
            .mt(px(8.))
            .gap(px(8.))
            .child(div().flex_1().truncate().child(clip.title.clone()))
            .child(
                div()
                    .font_features(theme::steady_digits())
                    .text_color(theme::text_muted())
                    .child(format::length(clip.kept_ms())),
            );
        div()
            .id(("clip", id as u64))
            .role(Role::Button)
            .aria_label(format!(
                "{}, {}",
                clip.title,
                format::length(clip.kept_ms())
            ))
            .absolute()
            .left(px(theme::BLEED + place.x))
            .top(px(offset + place.y))
            .w(px(place.w))
            .cursor_pointer()
            .child(thumbnail(picture.filter(|_| !away), hover.map(|h| h.at), chosen).h(px(place.h)))
            .child(label)
            .on_click(cx.listener(move |root, _, window, cx| root.open_clip(id, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |root, event: &MouseDownEvent, _, cx| {
                    root.show_menu(id, event.position, cx);
                }),
            )
    }

    /// The clip whose picture is at a point of the window.
    fn hovered(&self, at: Point<Pixels>) -> Option<Hover> {
        if self.menu.is_some() || self.open.is_some() || at.y < px(theme::TOP_BAR) {
            return None;
        }
        let x = f32::from(at.x) - theme::SIDEBAR;
        let y = f32::from(at.y) - theme::TOP_BAR - TOP + self.scroll.at();
        for index in self.grid.visible(y, y + 1.) {
            for (number, clip) in self.shown.get(index)?.clips.iter().enumerate() {
                let place = self.grid.picture(index, number);
                let (across, down) = ((x - place.x) / place.w, y - place.y);
                if (0. ..1.).contains(&across) && (0. ..place.h).contains(&down) {
                    return Some(Hover {
                        clip: clip.id,
                        at: across,
                    });
                }
            }
        }
        None
    }

    /// Where a clip's picture is in the window, if the library shows it.
    pub fn place_of(&self, clip: i64, view: (f32, f32)) -> Option<Rect> {
        let (index, number) = self.position_of(clip)?;
        let place = self.grid.picture(index, number);
        let y = place.y + theme::TOP_BAR + TOP - self.scroll.at();
        (y + place.h > theme::TOP_BAR && y < view.1).then_some(Rect {
            x: place.x + theme::SIDEBAR,
            y,
            ..place
        })
    }

    fn position_of(&self, clip: i64) -> Option<(usize, usize)> {
        let mut all = self.shown.iter().enumerate();
        all.find_map(|(index, m)| {
            let number = m.clips.iter().position(|c| c.id == clip)?;
            Some((index, number))
        })
    }

    fn scrollbar(&self, view: (f32, f32), end: f32, cx: &mut Context<Self>) -> Div {
        let track = view.1 - theme::TOP_BAR - 12.;
        let bar = div().absolute().top_0().bottom_0().right_0().w(px(14.));
        if end <= 0. {
            return bar;
        }
        let whole = track + end;
        let length = (track * track / whole).max(36.);
        let top = 4. + (track - length) * (self.scroll.at() / end).clamp(0., 1.);
        let entity = cx.entity();
        bar.child(
            div()
                .id("scrollbar")
                .absolute()
                .top(px(top))
                .right(px(4.))
                .w(px(6.))
                .h(px(length))
                .rounded_full()
                .bg(theme::line())
                .hover(|s| s.bg(theme::wave_cut()))
                .on_drag((), |_, _, _, cx| cx.new(|_| Empty))
                .on_drag_move::<()>(move |event, _, cx| {
                    entity.update(cx, |root, cx| {
                        let y = f32::from(event.event.position.y) - theme::TOP_BAR - 4.;
                        let at = (y - length / 2.) / (track - length);
                        root.scroll.jump(at.clamp(0., 1.) * end);
                        cx.notify();
                    });
                }),
        )
    }

    pub fn select(&mut self, index: usize, number: usize, window: &Window, cx: &mut Context<Self>) {
        let Some(clip) = self.shown.get(index).and_then(|m| m.clips.get(number)) else {
            return;
        };
        self.selected = Some(clip.id);
        let card = self.grid.card(index, number);
        // The first row of a match brings its heading along.
        let top = if number < self.grid.columns() {
            self.grid.heading(index)
        } else {
            card.y - 12.
        };
        let height = f32::from(window.viewport_size().height) - theme::TOP_BAR;
        self.scroll.reveal(top, card.y + card.h + TOP + 12., height);
        cx.notify();
    }

    /// Moves the choice by whole rows, across matches.
    fn move_row(&mut self, down: bool, window: &Window, cx: &mut Context<Self>) {
        let shown = self.shown.clone();
        let Some((index, number)) = self.selected.and_then(|clip| self.position_of(clip)) else {
            return self.select(0, 0, window, cx);
        };
        let columns = self.grid.columns();
        let (row, column) = (number / columns, number % columns);
        let rows = |index: usize| shown[index].clips.len().div_ceil(columns);
        let (index, row) = match (down, row) {
            (true, row) if row + 1 < rows(index) => (index, row + 1),
            (true, _) if index + 1 < shown.len() => (index + 1, 0),
            (false, row) if row > 0 => (index, row - 1),
            (false, _) if index > 0 => (index - 1, rows(index - 1) - 1),
            _ => return,
        };
        let number = (row * columns + column).min(shown[index].clips.len() - 1);
        self.select(index, number, window, cx);
    }

    /// Moves the choice to the next or previous clip.
    pub fn move_clip(&mut self, forward: bool, window: &Window, cx: &mut Context<Self>) {
        let shown = self.shown.clone();
        let Some((index, number)) = self.selected.and_then(|clip| self.position_of(clip)) else {
            return self.select(0, 0, window, cx);
        };
        let (index, number) = match forward {
            true if number + 1 < shown[index].clips.len() => (index, number + 1),
            true if index + 1 < shown.len() => (index + 1, 0),
            false if number > 0 => (index, number - 1),
            false if index > 0 => (index - 1, shown[index - 1].clips.len() - 1),
            _ => return,
        };
        self.select(index, number, window, cx);
    }

    pub fn library_up(&mut self, _: &root::Up, window: &mut Window, cx: &mut Context<Self>) {
        self.move_row(false, window, cx);
    }

    pub fn library_down(&mut self, _: &root::Down, window: &mut Window, cx: &mut Context<Self>) {
        self.move_row(true, window, cx);
    }

    pub fn open_selected(&mut self, _: &root::Open, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(clip) = self.selected {
            self.open_clip(clip, window, cx);
        }
    }

    /// The clip that keys act on: the open one, else the chosen one, else the one under the mouse.
    fn current(&self) -> Option<i64> {
        let open = self.open.as_ref().map(|open| open.clip.id);
        open.or(self.selected)
            .or(self.hover.map(|hover| hover.clip))
    }

    pub fn favorite_current(&mut self, _: &root::Favorite, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(clip) = self.current() {
            self.toggle_favorite(clip, cx);
        }
    }

    pub fn trash_current(&mut self, _: &root::Trash, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(clip) = self.current() {
            self.trash(clip, window, cx);
        }
    }
}

/// The picture of a scrub strip for a place between 0 and 1.
pub fn strip_frame(at: f32) -> usize {
    let last = media::STRIP_FRAMES as usize - 1;
    ((at * media::STRIP_FRAMES as f32) as usize).min(last)
}

fn heading(found: &Match, now: i64) -> Div {
    let game = match found.map {
        Some(_) => format!("{}, ", found.game.name()),
        None => String::new(),
    };
    div()
        .absolute()
        .left(px(theme::BLEED))
        .h(px(24.))
        .flex()
        .items_baseline()
        .gap(px(10.))
        .child(
            div()
                .text_size(px(17.))
                .line_height(px(24.))
                .font_weight(FontWeight::MEDIUM)
                .child(found.heading().to_owned()),
        )
        .children(found.result())
        .child(div().flex_1())
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::text_muted())
                .child(game + &format::when(found.started, now)),
        )
}

/// A clip's picture, with a line where the mouse is.
fn thumbnail(picture: Option<(Picture, usize)>, line: Option<f32>, chosen: bool) -> Div {
    let opacity = picture.as_ref().map_or(0., |(p, _)| p.opacity);
    let base = canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            if chosen {
                let ring = quad(
                    area.dilate(px(4.)),
                    theme::CLIP_CORNER + px(4.),
                    transparent_black(),
                    px(2.),
                    theme::text(),
                    BorderStyle::Solid,
                );
                window.paint_quad(ring);
            }
            if opacity < 1. {
                window.paint_quad(fill(area, theme::empty()).corner_radii(theme::CLIP_CORNER));
            }
        },
    );
    let picture = picture.map(|(picture, frame)| {
        let image = canvas(
            |_, _, _| (),
            move |area, _, window, _| {
                let corners = Corners::all(theme::CLIP_CORNER);
                let _ = window.paint_image(area, area, corners, picture.image, frame, false);
                if let Some(at) = line {
                    window.paint_quad(fill(line_inside(area, at), theme::text()));
                }
            },
        );
        div()
            .absolute()
            .size_full()
            .opacity(opacity)
            .child(image.size_full())
    });
    div()
        .relative()
        .w_full()
        .child(base.absolute().size_full())
        .children(picture)
}

/// A thin upright line across a picture, shortened where the corners are round.
fn line_inside(area: Bounds<Pixels>, at: f32) -> Bounds<Pixels> {
    const WIDTH: f32 = 2.;
    let (width, corner) = (f32::from(area.size.width), f32::from(theme::CLIP_CORNER));
    let x = (at * width - WIDTH / 2.).round().clamp(0., width - WIDTH);
    let from_side = x.min(width - WIDTH - x);
    let missing = (corner - from_side).max(0.);
    let short = corner - (corner * corner - missing * missing).sqrt();
    Bounds::new(
        area.origin + point(px(x), px(short)),
        size(px(WIDTH), area.size.height - px(short * 2.)),
    )
}
