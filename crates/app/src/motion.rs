//! Movement. Values glide to where they should be, things arrive one after the other, and
//! whatever is under the mouse reacts.
//!
//! All of it runs on a clock of its own. If one picture takes long to draw, movements go on from
//! where they were, and do not jump ahead.

use crate::theme;
use gpui::prelude::*;
use gpui::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

/// The most that a movement goes on from one picture to the next, in seconds.
const STEP: f64 = 0.034;

thread_local! {
    static CLOCK: Cell<(Option<Instant>, f64)> = const { Cell::new((None, 0.)) };
}

/// Has to be called once for every picture that is drawn.
pub fn tick() {
    CLOCK.with(|clock| {
        let (last, now) = clock.get();
        let passed = last.map_or(0., |last| last.elapsed().as_secs_f64().min(STEP));
        clock.set((Some(Instant::now()), now + passed));
    });
}

/// Seconds on the clock for movements.
pub fn now() -> f64 {
    CLOCK.with(|clock| clock.get().1)
}

/// How far something has come that began at `since`, from 0 to 1. Starts fast and lands softly.
pub fn progress(since: f64, length: f64) -> f32 {
    if theme::is_still() {
        return 1.;
    }
    let part = ((now() - since) / length).clamp(0., 1.) as f32;
    1. - (1. - part).powi(4)
}

/// How a value moves.
#[derive(Clone, Copy, Debug)]
pub struct Feel {
    pace: f32,
    /// From 1 on, it goes straight to its target. Below, it swings a little beyond.
    calm: f32,
}

/// Colors and small things under the mouse.
pub const QUICK: Feel = Feel {
    pace: 40.,
    calm: 1.,
};
/// From one place to another.
pub const SMOOTH: Feel = Feel {
    pace: 20.,
    calm: 1.,
};
/// The same with a little swing at the end.
pub const LIVELY: Feel = Feel {
    pace: 25.,
    calm: 0.6,
};
/// Numbers that count up, and bars that fill.
pub const SLOW: Feel = Feel { pace: 7., calm: 1. };

/// A value on its way to a target that may change at any time.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spring {
    at: f32,
    speed: f32,
    seen: Option<f64>,
}

impl Spring {
    pub fn new(at: f32) -> Self {
        Self {
            at,
            ..Self::default()
        }
    }

    pub fn jump(&mut self, to: f32) {
        (self.at, self.speed, self.seen) = (to, 0., Some(now()));
    }

    /// Goes on towards `to`. Returns whether it is still on its way.
    pub fn step(&mut self, to: f32, feel: Feel) -> bool {
        let now = now();
        let time = self.seen.replace(now).map_or(0., |seen| now - seen);
        self.go(to, feel, time.min(STEP) as f32)
    }

    /// The exact solution for a damped spring, so it is steady however long a step takes.
    fn go(&mut self, to: f32, feel: Feel, time: f32) -> bool {
        let near = (to.abs() * 0.0002).max(0.0006);
        let away = self.at - to;
        if theme::is_still() || away.abs() < near && self.speed.abs() < near * 30. {
            (self.at, self.speed) = (to, 0.);
            return false;
        }
        let Feel { pace, calm } = feel;
        let fade = (-pace * calm.min(1.) * time).exp();
        if calm >= 1. {
            let pull = self.speed + pace * away;
            self.at = to + fade * (away + pull * time);
            self.speed = fade * (self.speed - pull * pace * time);
        } else {
            let swing = pace * (1. - calm * calm).sqrt();
            let (sin, cos) = (swing * time).sin_cos();
            let pull = (self.speed + calm * pace * away) / swing;
            let turn = (self.speed * calm * pace + pace * pace * away) / swing;
            self.at = to + fade * (away * cos + pull * sin);
            self.speed = fade * (self.speed * cos - turn * sin);
        }
        true
    }
}

/// A number that glides to `to`, known by its id.
pub fn follow(
    id: impl Into<ElementId>,
    to: f32,
    feel: Feel,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    follow_from(id, to, to, feel, window, cx)
}

/// The same for something that has just appeared: it starts at `from`.
pub fn follow_from(
    id: impl Into<ElementId>,
    from: f32,
    to: f32,
    feel: Feel,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let spring = window.use_keyed_state(id, cx, |_, _| Spring::new(from));
    let (at, moving) = spring.update(cx, |spring, _| {
        let moving = spring.step(to, feel);
        (spring.at, moving)
    });
    if moving {
        window.request_animation_frame();
    }
    at
}

/// The same for something that can be held. While it is, it is exactly where it is put.
pub fn glide(
    id: impl Into<ElementId>,
    to: f32,
    held: bool,
    feel: Feel,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let spring = window.use_keyed_state(id, cx, |_, _| Spring::new(to));
    let (at, moving) = spring.update(cx, |spring, _| {
        if held {
            spring.jump(to);
        }
        let moving = spring.step(to, feel);
        (spring.at, moving)
    });
    if moving {
        window.request_animation_frame();
    }
    at
}

#[derive(Default)]
struct Touched {
    over: bool,
    down: bool,
    hover: Spring,
    press: Spring,
}

/// How much an element feels the mouse right now.
#[derive(Clone)]
pub struct Touch {
    pub over: bool,
    /// 1 while the mouse is over it.
    pub hover: f32,
    /// 1 while it is held down. Swings a little when it is let go.
    pub press: f32,
    state: Entity<Touched>,
}

pub fn touch(id: &ElementId, window: &mut Window, cx: &mut App) -> Touch {
    let own = ElementId::from((id.clone(), "touch"));
    let state = window.use_keyed_state(own, cx, |_, _| Touched::default());
    let (over, hover, press, moving) = state.update(cx, |t, _| {
        let hovering = t.hover.step(f32::from(t.over), QUICK);
        let feel = if t.down { QUICK } else { LIVELY };
        let pressing = t.press.step(f32::from(t.down), feel);
        (t.over, t.hover.at, t.press.at, hovering || pressing)
    });
    if moving {
        window.request_animation_frame();
    }
    Touch {
        over,
        hover,
        press,
        state,
    }
}

impl Touch {
    fn set(&self, over: Option<bool>, down: Option<bool>, cx: &mut App) {
        self.state.update(cx, |touched, cx| {
            let over = over.unwrap_or(touched.over);
            let down = down.unwrap_or(touched.down) && over;
            if (over, down) != (touched.over, touched.down) {
                (touched.over, touched.down) = (over, down);
                cx.notify();
            }
        });
    }

    /// For elements that listen to the mouse themselves.
    pub fn hovering(&self, over: bool, cx: &mut App) {
        self.set(Some(over), None, cx);
    }

    /// Makes an element feel the mouse.
    pub fn attach(&self, element: Stateful<Div>) -> Stateful<Div> {
        self.attach_press(self.attach_hover(element))
    }

    pub fn attach_hover(&self, element: Stateful<Div>) -> Stateful<Div> {
        let hover = self.clone();
        element.on_hover(move |over, _, cx| hover.hovering(*over, cx))
    }

    pub fn attach_press(&self, element: Stateful<Div>) -> Stateful<Div> {
        let (down, up, out) = (self.clone(), self.clone(), self.clone());
        element
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                down.set(Some(true), Some(true), cx);
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up.set(None, Some(false), cx)
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                out.set(None, Some(false), cx);
            })
    }
}

/// An icon that is larger or smaller than usual, without moving anything around it.
pub fn scaled(icon: Svg, scale: f32) -> Svg {
    if (scale - 1.).abs() < 0.002 {
        return icon;
    }
    icon.with_transformation(Transformation::scale(size(scale, scale)))
}

/// When the page that is shown was entered, and from which side its parts come.
struct Arrival {
    /// The page. The one before it may still be visible, and stays as it is.
    view: EntityId,
    since: f64,
    from: (f32, f32),
}

impl Global for Arrival {}

/// Between one part of a page and the next.
const LATER: f64 = 0.032;
const ARRIVING: f64 = 0.46;

/// A new page is shown. Its parts come in one after the other, from this far away.
pub fn enter(view: EntityId, from: (f32, f32), cx: &mut App) {
    let since = now();
    cx.set_global(Arrival { view, since, from });
}

/// Whether a page was entered a moment ago.
pub fn is_new(cx: &App) -> bool {
    cx.try_global::<Arrival>()
        .is_some_and(|arrival| now() - arrival.since < 0.12)
}

/// How far a part of the page has arrived, from 0 to 1. `index` parts come before it.
pub fn arrived(index: usize, window: &Window, cx: &App) -> f32 {
    let arrival = cx.try_global::<Arrival>();
    let Some(arrival) = arrival.filter(|arrival| arrival.view == window.current_view()) else {
        return 1.;
    };
    let since = arrival.since + LATER * index.min(14) as f64;
    let part = progress(since, ARRIVING);
    if part < 1. {
        window.request_animation_frame();
    }
    part
}

pub trait Arrive: Styled + Sized {
    /// Lets this come in as one part of the page. It must not have a position of its own.
    fn arrive(self, index: usize, window: &Window, cx: &App) -> Self {
        let part = arrived(index, window, cx);
        if part >= 1. {
            return self;
        }
        let (x, y) = cx.global::<Arrival>().from;
        self.relative()
            .left(px(x * (1. - part)))
            .top(px(y * (1. - part)))
            .opacity(part)
    }
}

impl<E: Styled> Arrive for E {}

/// Opens and closes something in a page, so that what is below it glides instead of jumping.
pub fn unfold(
    id: impl Into<ElementId>,
    open: bool,
    content: impl FnOnce() -> Div,
    window: &mut Window,
    cx: &mut App,
) -> Option<Div> {
    let id = id.into();
    let part = follow((id.clone(), "part"), f32::from(open), SMOOTH, window, cx);
    if part < 0.004 {
        return None;
    }
    let height = window.use_keyed_state((id, "height"), cx, |_, _| Rc::new(Cell::new(0f32)));
    let height = height.read(cx).clone();
    let whole = div().w_full().relative();
    if part > 0.996 {
        let note = height.clone();
        let measure = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| {
            note.set(bounds.size.height.into());
        };
        let measure = canvas(measure, |_, _, _, _| ()).absolute().inset_0();
        return Some(whole.child(measure).child(content()));
    }
    let (note, view) = (height.clone(), window.current_view());
    let measure = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
        note.set(bounds.size.height.into());
        window.on_next_frame(move |_, cx| cx.notify(view));
    };
    let inner = div()
        .absolute()
        .left_0()
        .right_0()
        .top(px(-14. * (1. - part)))
        .opacity(part)
        .child(canvas(measure, |_, _, _, _| ()).absolute().inset_0())
        .child(content());
    Some(
        whole
            .h(px(height.get() * part))
            .overflow_hidden()
            .child(inner),
    )
}

/// The four edges of a highlight, and how visible it is.
#[derive(Default)]
struct Edges {
    left: Spring,
    top: Spring,
    right: Spring,
    bottom: Spring,
    strength: Spring,
    known: bool,
}

type Places = Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>;

/// A highlight that slides to whatever is chosen. It lies behind the choices.
pub struct Slide {
    places: Places,
    state: Entity<Edges>,
    view: EntityId,
}

pub fn slide(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> Slide {
    let own = ElementId::from((id.into(), "slide"));
    Slide {
        places: Rc::default(),
        state: window.use_keyed_state(own, cx, |_, _| Edges::default()),
        view: window.current_view(),
    }
}

impl Slide {
    /// Goes into every choice, to know where it is.
    pub fn mark(&self, index: usize) -> impl IntoElement + use<> {
        let places = self.places.clone();
        let note = move |bounds, _: &mut Window, _: &mut App| {
            places.borrow_mut().insert(index, bounds);
        };
        canvas(note, |_, _, _, _| ()).absolute().inset_0()
    }

    /// Goes in front of the choices. `paint` gets the place, and how visible it is.
    pub fn highlight(
        &self,
        chosen: Option<usize>,
        paint: impl Fn(Bounds<Pixels>, f32, &mut Window) + 'static,
    ) -> AnyElement {
        let (places, state, view) = (self.places.clone(), self.state.clone(), self.view);
        canvas(
            |_, _, _| (),
            move |area, _, window, cx| {
                // Every choice has said where it is by now.
                let wanted = chosen.and_then(|index| places.borrow().get(&index).copied());
                let (place, strength, moving) = state.update(cx, |edges, _| {
                    let moving = edges.go(wanted.map(|place| place - area.origin));
                    let corners = (
                        point(px(edges.left.at), px(edges.top.at)),
                        point(px(edges.right.at), px(edges.bottom.at)),
                    );
                    let place = Bounds::from_corners(corners.0, corners.1);
                    (place + area.origin, edges.strength.at, moving)
                });
                if strength > 0.004 {
                    paint(place, strength.clamp(0., 1.), window);
                }
                if moving {
                    window.on_next_frame(move |_, cx| cx.notify(view));
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
}

impl Edges {
    fn go(&mut self, wanted: Option<Bounds<Pixels>>) -> bool {
        let mut moving = self.strength.step(f32::from(wanted.is_some()), QUICK);
        let Some(place) = wanted else {
            return moving;
        };
        let wanted = [
            (&mut self.left, place.left()),
            (&mut self.top, place.top()),
            (&mut self.right, place.right()),
            (&mut self.bottom, place.bottom()),
        ]
        .map(|(spring, edge)| (spring, f32::from(edge)));
        // Something that was not visible does not come flying from where it was.
        if !self.known || self.strength.at < 0.05 {
            self.known = true;
            wanted.into_iter().for_each(|(spring, to)| spring.jump(to));
            return moving;
        }
        // The edge in front is faster than the one behind it, so the highlight stretches.
        let [left, top, right, bottom] = wanted;
        for (first, second) in [(left, right), (top, bottom)] {
            let forward = second.1 > second.0.at;
            let paces = if forward { (19., 32.) } else { (32., 19.) };
            for ((spring, to), pace) in [(first, paces.0), (second, paces.1)] {
                moving |= spring.step(to, Feel { pace, calm: 0.86 });
            }
        }
        moving
    }
}

#[cfg(test)]
mod tests {
    use super::{Feel, LIVELY, QUICK, SMOOTH, Spring};

    /// Where a spring is after every step of `time` seconds.
    fn way(feel: Feel, time: f32) -> Vec<f32> {
        let mut spring = Spring::new(0.);
        let steps = (2. / time) as usize;
        let mut way = Vec::new();
        for _ in 0..steps {
            let moving = spring.go(100., feel, time);
            way.push(spring.at);
            if !moving {
                break;
            }
        }
        way
    }

    #[test]
    fn arrives_at_any_rate() {
        for feel in [QUICK, SMOOTH, LIVELY] {
            for rate in [240., 144., 60., 30.] {
                let way = way(feel, 1. / rate);
                assert_eq!(way.last(), Some(&100.), "{feel:?} at {rate}");
                assert!((way.len() as f32) < rate * 0.9, "{feel:?} at {rate}");
            }
        }
    }

    #[test]
    fn looks_the_same_at_any_rate() {
        let (slow, fast) = (way(SMOOTH, 1. / 60.), way(SMOOTH, 1. / 240.));
        for (index, at) in slow.iter().enumerate().take(12) {
            let same = fast[index * 4 + 3];
            assert!((at - same).abs() < 0.05, "{at} and {same}");
        }
    }

    #[test]
    fn swings_only_where_it_should() {
        let most = |feel| way(feel, 1. / 240.).into_iter().fold(0., f32::max);
        assert!(most(QUICK) <= 100.001 && most(SMOOTH) <= 100.001);
        assert!((103. ..115.).contains(&most(LIVELY)), "{}", most(LIVELY));
    }

    #[test]
    fn turns_around_without_a_jump() {
        let mut spring = Spring::new(0.);
        for _ in 0..12 {
            spring.go(100., SMOOTH, 1. / 240.);
        }
        let before = spring.at;
        spring.go(0., SMOOTH, 1. / 240.);
        assert!((spring.at - before).abs() < 8., "{}", spring.at);
    }
}
