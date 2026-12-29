//! Smooth scrolling for pages, panels and lists.

use crate::theme;
use gpui::prelude::*;
use gpui::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// A position that glides to where it should be.
#[derive(Default)]
pub struct Scroll {
    at: f32,
    target: f32,
    moved: Option<Instant>,
}

impl Scroll {
    /// Covers most of the way in this time.
    const PACE: Duration = Duration::from_millis(55);

    pub fn at(&self) -> f32 {
        self.at
    }

    pub fn by(&mut self, distance: f32) {
        self.target += distance;
    }

    /// Goes there at once.
    pub fn jump(&mut self, to: f32) {
        (self.at, self.target, self.moved) = (to, to, None);
    }

    /// Moves just enough to show everything from `top` to `bottom`.
    pub fn reveal(&mut self, top: f32, bottom: f32, view: f32) {
        self.target = self.target.min(top).max(bottom - view);
    }

    /// Takes the next step. Returns whether there is more to go.
    pub fn step(&mut self, now: Instant, end: f32) -> bool {
        self.target = self.target.clamp(0., end.max(0.));
        let rest = self.target - self.at;
        if rest.abs() < 0.5 || theme::is_still() {
            self.at = self.target;
            self.moved = None;
            return false;
        }
        let first = Duration::from_millis(8);
        let passed = self
            .moved
            .map_or(first, |t| now - t)
            .min(Duration::from_millis(50));
        self.at += rest * (1. - (-passed.as_secs_f32() / Self::PACE.as_secs_f32()).exp());
        self.moved = Some(now);
        true
    }
}

#[derive(Default)]
struct Area {
    scroll: Scroll,
    /// Heights of the content and of the part that is visible, from the last frame.
    content: Rc<Cell<f32>>,
    view: Rc<Cell<f32>>,
}

/// Shows a tall child through a window that scrolls. Fills its parent.
#[derive(IntoElement)]
pub struct Scroller {
    id: ElementId,
    child: AnyElement,
    /// Starts at the top again whenever this changes.
    key: u64,
}

impl Scroller {
    pub fn new(id: impl Into<ElementId>, child: impl IntoElement) -> Self {
        Self {
            id: id.into(),
            child: child.into_any_element(),
            key: 0,
        }
    }

    pub fn key(mut self, key: u64) -> Self {
        self.key = key;
        self
    }
}

impl RenderOnce for Scroller {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = ElementId::from((self.id.clone(), self.key.to_string()));
        let area = window.use_keyed_state(id, cx, |_, _| Area::default());
        let (at, end, moving, content, view) = area.update(cx, |area, _| {
            let end = area.content.get() - area.view.get();
            let moving = area.scroll.step(Instant::now(), end);
            let (content, view) = (area.content.clone(), area.view.clone());
            (area.scroll.at(), end, moving, content, view)
        });
        if moving {
            window.request_animation_frame();
        }
        let scale = window.scale_factor();
        let offset = (at * scale).round() / scale;
        let measured = |height: Rc<Cell<f32>>, area: Entity<Area>| {
            canvas(
                move |bounds, _, cx| {
                    let now = f32::from(bounds.size.height);
                    if (height.replace(now) - now).abs() > 0.5 {
                        cx.defer(move |cx| area.update(cx, |_, cx| cx.notify()));
                    }
                },
                |_, _, _, _| (),
            )
            .absolute()
            .size_full()
        };
        let wheel = area.clone();
        div()
            .id(self.id)
            .relative()
            .size_full()
            .overflow_hidden()
            .on_scroll(move |event, _, cx| {
                let distance = f32::from(event.delta.pixel_delta(px(40.)).y);
                if end > 0. && distance != 0. {
                    cx.stop_propagation();
                    wheel.update(cx, |area, cx| {
                        area.scroll.by(-distance);
                        cx.notify();
                    });
                }
            })
            .child(measured(view.clone(), area.clone()))
            .child(
                div()
                    .absolute()
                    .top(px(-offset))
                    .left_0()
                    .right_0()
                    .child(measured(content, area.clone()))
                    .child(self.child),
            )
            .children((end > 1.).then(|| {
                let moved = area.clone();
                bar(view.get(), end, at, move |at, cx| {
                    moved.update(cx, |area, cx| {
                        area.scroll.jump(at);
                        cx.notify();
                    });
                })
            }))
    }
}

/// The handle at the right side. `view` is the visible height and `end` the furthest position.
pub fn bar(view: f32, end: f32, at: f32, go: impl Fn(f32, &mut App) + 'static) -> impl IntoElement {
    const EDGE: f32 = 4.;
    let track = (view - 2. * EDGE).max(1.);
    let length = (track * track / (track + end)).max(36.).min(track);
    let top = EDGE + (track - length) * (at / end).clamp(0., 1.);
    let origin = Rc::new(Cell::new(0f32));
    let measure = origin.clone();
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(px(14.))
        .child(
            canvas(
                move |bounds, _, _| measure.set(f32::from(bounds.origin.y)),
                |_, _, _, _| (),
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .id("handle")
                .group("bar")
                .absolute()
                .top(px(top))
                .right_0()
                .w(px(14.))
                .h(px(length))
                .flex()
                .justify_end()
                .pr(px(4.))
                .child(
                    div()
                        .w(px(6.))
                        .h_full()
                        .rounded_full()
                        .bg(theme::control_hover())
                        .group_hover("bar", |s| s.bg(theme::line_strong())),
                )
                .on_drag((), |_, _, _, cx| cx.new(|_| Empty))
                .on_drag_move::<()>(move |event, _, cx| {
                    let y = f32::from(event.event.position.y) - origin.get() - EDGE;
                    let part = (y - length / 2.) / (track - length).max(1.);
                    go(part.clamp(0., 1.) * end, cx);
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::{Duration, Instant, Scroll};

    #[test]
    fn scrolls_all_the_way_and_stops() {
        let mut scroll = Scroll::default();
        scroll.by(300.);
        let start = Instant::now();
        let mut frames = 0;
        while scroll.step(start + Duration::from_millis(8) * frames, 250.) {
            frames += 1;
            assert!(frames < 100);
        }
        assert_eq!(scroll.at(), 250.);
        assert!(frames > 10, "glides");
        scroll.reveal(20., 60., 100.);
        assert!(scroll.step(start, 250.));
        assert_eq!(scroll.target, 20.);
    }
}
