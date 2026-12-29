//! Buttons, switches, sliders and the other small parts everything is built from.

use crate::motion::{self, LIVELY, SMOOTH, scaled};
use crate::overlay::{self, Entry};
use crate::theme;
use gpui::prelude::*;
use gpui::*;
use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

/// Hands the icons to the framework. Paths are the names in the `icons` crate.
pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(icons::svg(path).map(|svg| Cow::Borrowed(svg.as_bytes())))
    }

    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub fn icon(name: impl Into<SharedString>, size: f32, color: Hsla) -> Svg {
    svg()
        .path(name)
        .size(px(size))
        .flex_none()
        .text_color(color)
}

type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, Copy, PartialEq)]
enum Look {
    /// The one thing most people want to do next.
    Main,
    Normal,
    Quiet,
    Danger,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    icon: Option<SharedString>,
    after: Option<&'static str>,
    look: Look,
    small: bool,
    large: bool,
    on: bool,
    off: bool,
    wide: bool,
    tip: Option<SharedString>,
    click: Option<Click>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            label: Some(label.into()),
            ..Self::bare(id)
        }
    }

    /// Only an icon. `tip` says what it does.
    pub fn icon_only(
        id: impl Into<ElementId>,
        icon: impl Into<SharedString>,
        tip: impl Into<SharedString>,
    ) -> Self {
        Self {
            icon: Some(icon.into()),
            tip: Some(tip.into()),
            look: Look::Quiet,
            ..Self::bare(id)
        }
    }

    fn bare(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            icon: None,
            after: None,
            look: Look::Normal,
            small: false,
            large: false,
            on: false,
            off: false,
            wide: false,
            tip: None,
            click: None,
        }
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// An icon behind the label.
    pub fn after(mut self, icon: &'static str) -> Self {
        self.after = Some(icon);
        self
    }

    pub fn main(mut self) -> Self {
        self.look = Look::Main;
        self
    }

    pub fn normal(mut self) -> Self {
        self.look = Look::Normal;
        self
    }

    pub fn quiet(mut self) -> Self {
        self.look = Look::Quiet;
        self
    }

    pub fn danger(mut self) -> Self {
        self.look = Look::Danger;
        self
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn large(mut self) -> Self {
        self.large = true;
        self
    }

    /// Shown as switched on.
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    /// Cannot be used right now.
    pub fn off(mut self, off: bool) -> Self {
        self.off = off;
        self
    }

    /// As wide as its parent.
    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    pub fn on_click(
        mut self,
        click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.click = Some(Rc::new(click));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (back, over, down, text) = match self.look {
            Look::Main => (
                theme::accent(),
                theme::accent_hover(),
                theme::accent(),
                theme::on_accent(),
            ),
            Look::Normal => (
                theme::control(),
                theme::control_hover(),
                theme::control_down(),
                theme::text(),
            ),
            Look::Quiet => (
                transparent_black(),
                theme::control(),
                theme::control_hover(),
                theme::text_muted(),
            ),
            Look::Danger => (
                transparent_black(),
                theme::red().opacity(0.14),
                theme::red().opacity(0.24),
                theme::red(),
            ),
        };
        let (back, text) = if self.on && self.look != Look::Main {
            (theme::control_hover(), theme::text())
        } else {
            (back, text)
        };
        let bright = match self.look {
            Look::Quiet => theme::text(),
            _ => text,
        };
        let height = if self.small {
            28.
        } else if self.large {
            40.
        } else {
            34.
        };
        let size = if self.small { 15. } else { 17. };
        let only_icon = self.label.is_none();
        let touch = motion::touch(&self.id, window, cx);
        let (hover, press) = if self.off {
            (0., 0.)
        } else {
            (touch.hover, touch.press)
        };
        let color = theme::mix(text, bright, hover);
        let back = theme::mix(theme::mix(back, over, hover), down, press);
        let picture = |name: SharedString, size: f32| {
            let grown = if only_icon { 0.1 } else { 0.06 };
            scaled(icon(name, size, color), 1. + grown * hover - 0.18 * press)
        };
        let corner = if self.small {
            theme::SMALL_CORNER
        } else {
            theme::CONTROL_CORNER
        };
        // The body gets smaller when it is pressed. Nothing around it moves.
        let main = self.look == Look::Main;
        let inset = 1.8 * press - if main { hover } else { 0. };
        let body = div()
            .absolute()
            .inset(px(inset))
            .rounded(corner)
            .bg(back)
            .when(main && hover > 0.01, |s| {
                s.shadow(theme::glow(hover * (1. - 0.6 * press.clamp(0., 1.))))
            });
        let name = self.label.clone().or(self.tip.clone()).unwrap_or_default();
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(name)
            .tab_index(0)
            .relative()
            .flex_none()
            .h(px(height))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(if self.small { 6. } else { 8. }))
            .map(|s| {
                if only_icon {
                    s.w(px(height))
                } else {
                    s.px(px(if self.small { 9. } else { 12. }))
                }
            })
            .when(self.wide, |s| s.w_full())
            .rounded(corner)
            .text_color(color)
            .text_size(px(if self.small { 12. } else { 13. }))
            .font_weight(FontWeight::SEMIBOLD)
            .when(self.off, |s| s.opacity(0.4))
            .when(!self.off, |s| touch.attach(s.cursor_pointer()))
            .focus_visible(|s| s.shadow(theme::ring()))
            .child(body)
            .children(self.icon.map(|name| picture(name, size)))
            .children(self.label.map(|label| {
                div()
                    .relative()
                    .top(px(0.6 * press))
                    .truncate()
                    .child(label)
            }))
            .children(self.after.map(|name| {
                div()
                    .relative()
                    .left(px(2. * hover))
                    .child(picture(name.into(), size - 3.))
            }))
            .when_some(self.tip, |s, tip| s.tooltip(overlay::tip(tip)))
            .when_some(self.click.filter(|_| !self.off), |s, click| {
                s.on_click(move |event, window, cx| click(event, window, cx))
            })
    }
}

/// A switch that slides.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    on: bool,
    change: Rc<dyn Fn(bool, &mut Window, &mut App)>,
}

impl Switch {
    pub fn new(
        id: impl Into<ElementId>,
        on: bool,
        change: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            on,
            change: Rc::new(change),
        }
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (on, change) = (self.on, self.change);
        let touch = motion::touch(&self.id, window, cx);
        let way = ElementId::from((self.id.clone(), "way"));
        let at = motion::follow(way, f32::from(on), LIVELY, window, cx);
        let full = at.clamp(0., 1.);
        let track = theme::mix(theme::control_down(), theme::accent(), full);
        let track = theme::mix(track, theme::text(), 0.1 * touch.hover);
        // The knob gets longer while it is held, and leans to the side it will go to.
        let wide = 16. + 4. * touch.press.clamp(0., 1.);
        let left = 3. + (32. - wide) * at;
        let knob = div()
            .absolute()
            .top(px(3.))
            .left(px(left))
            .w(px(wide))
            .h(px(16.))
            .rounded_full()
            .bg(theme::mix(theme::text_muted(), theme::on_accent(), full));
        let track = div()
            .id(self.id)
            .role(Role::Switch)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .tab_index(0)
            .flex_none()
            .relative()
            .w(px(38.))
            .h(px(22.))
            .rounded_full()
            .bg(track)
            .cursor_pointer()
            .focus_visible(|s| s.shadow(theme::ring()))
            .child(knob);
        touch
            .attach(track)
            .on_click(move |_, window, cx| change(!on, window, cx))
    }
}

/// Called with the new value, and whether the mouse was let go.
type Slide = Rc<dyn Fn(f32, bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    value: f32,
    from: f32,
    to: f32,
    step: f32,
    /// Double-clicking goes back here, and the colored part starts here.
    rest: Option<f32>,
    accent: bool,
    change: Slide,
}

impl Slider {
    pub fn new(
        id: impl Into<ElementId>,
        value: f32,
        range: std::ops::RangeInclusive<f32>,
        change: impl Fn(f32, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            value,
            from: *range.start(),
            to: *range.end(),
            step: 0.,
            rest: None,
            accent: false,
            change: Rc::new(change),
        }
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    pub fn rest(mut self, rest: f32) -> Self {
        self.rest = Some(rest);
        self
    }

    pub fn accent(mut self) -> Self {
        self.accent = true;
        self
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const KNOB: f32 = 14.;
        let dragging = window.use_keyed_state(self.id.clone(), cx, |_, _| false);
        let touch = motion::touch(&self.id, window, cx);
        let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let (from, to, step) = (self.from, self.to, self.step);
        let part = move |value: f32| ((value - from) / (to - from)).clamp(0., 1.);
        let at = {
            let place = place.clone();
            move |x: Pixels| {
                let area = place.get();
                let width = f32::from(area.size.width) - KNOB;
                let part = (f32::from(x - area.left()) - KNOB / 2.) / width.max(1.);
                let value = from + part.clamp(0., 1.) * (to - from);
                if step > 0. {
                    ((value / step).round() * step).clamp(from, to)
                } else {
                    value
                }
            }
        };
        let active = *dragging.read(cx);
        let start = part(self.rest.unwrap_or(from));
        // It stays right under the mouse, and glides when something else has changed it.
        let way = ElementId::from((self.id.clone(), "way"));
        let value = motion::glide(way, part(self.value), active, SMOOTH, window, cx);
        let size = ElementId::from((self.id.clone(), "size"));
        let grown = if active { 5. } else { 2.5 * touch.hover };
        let size = KNOB + motion::follow(size, grown, LIVELY, window, cx);
        let fill = if self.accent {
            theme::accent()
        } else {
            theme::text()
        };
        let line = canvas(
            {
                let place = place.clone();
                move |bounds, _, _| place.set(bounds)
            },
            {
                let (change, at, dragging) = (self.change.clone(), at.clone(), dragging.clone());
                move |area, _, window, _| {
                    let width = area.size.width - px(KNOB);
                    let x = |part: f32| area.left() + px(KNOB / 2.) + width * part;
                    let middle = area.center().y;
                    let bar = |a: Pixels, b: Pixels, color: Hsla| {
                        let place = Bounds::from_corners(
                            point(a.min(b), middle - px(2.)),
                            point(a.max(b), middle + px(2.)),
                        );
                        gpui::fill(place, color).corner_radii(px(2.))
                    };
                    window.paint_quad(bar(area.left(), area.right(), theme::control_down()));
                    window.paint_quad(bar(x(start), x(value), fill));
                    let knob = Bounds::centered_at(point(x(value), middle), size_of_side(size));
                    window.paint_quad(gpui::fill(knob, theme::text()).corner_radii(px(size / 2.)));
                    if active {
                        let (moved, spot) = (change.clone(), at.clone());
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                moved(spot(event.position.x), false, window, cx);
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture && event.button == MouseButton::Left
                            {
                                dragging.update(cx, |dragging, cx| {
                                    *dragging = false;
                                    cx.notify();
                                });
                                change(at(event.position.x), true, window, cx);
                            }
                        });
                    }
                }
            },
        )
        .size_full();
        let change = self.change;
        let rest = self.rest;
        let (key_change, now) = (change.clone(), self.value);
        let nudge = if step > 0. { step } else { (to - from) / 50. };
        let whole = div()
            .id(self.id)
            .role(Role::Slider)
            .aria_numeric_value(f64::from(now))
            .aria_min_numeric_value(f64::from(from))
            .aria_max_numeric_value(f64::from(to))
            .tab_index(0)
            .w_full()
            .h(px(20.))
            .rounded(px(4.))
            .cursor_pointer()
            .focus_visible(|s| s.bg(theme::control()))
            .on_key_down(move |event, window, cx| {
                let by = match event.keystroke.key.as_str() {
                    "left" | "down" => -nudge,
                    "right" | "up" => nudge,
                    _ => return,
                };
                cx.stop_propagation();
                key_change((now + by).clamp(from, to), true, window, cx);
            })
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                cx.stop_propagation();
                if let Some(rest) = rest.filter(|_| event.click_count == 2) {
                    return change(rest, true, window, cx);
                }
                dragging.update(cx, |dragging, cx| {
                    *dragging = true;
                    cx.notify();
                });
                change(at(event.position.x), false, window, cx);
            })
            .child(line);
        touch.attach_hover(whole)
    }
}

fn size_of_side(side: f32) -> Size<Pixels> {
    size(px(side), px(side))
}

/// A button that opens a list to pick from.
#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    /// Stands in front of the choice, for filters.
    title: Option<SharedString>,
    icon: Option<&'static str>,
    options: Vec<SharedString>,
    current: Option<usize>,
    width: Option<f32>,
    small: bool,
    pick: Rc<dyn Fn(usize, &mut Window, &mut App)>,
}

impl Select {
    pub fn new(
        id: impl Into<ElementId>,
        options: impl IntoIterator<Item = impl Into<SharedString>>,
        current: Option<usize>,
        pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            title: None,
            icon: None,
            options: options.into_iter().map(Into::into).collect(),
            current,
            width: None,
            small: false,
            pick: Rc::new(pick),
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let touch = motion::touch(&self.id, window, cx);
        let (hover, press) = (touch.hover, touch.press);
        let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let measure = place.clone();
        let label = self
            .current
            .and_then(|index| self.options.get(index).cloned())
            .or(self.title.clone())
            .unwrap_or_default();
        let (options, current, pick) = (self.options, self.current, self.pick);
        let body = div()
            .absolute()
            .inset(px(1.5 * press))
            .rounded(theme::CONTROL_CORNER)
            .bg(theme::mix(theme::control(), theme::control_hover(), hover));
        let whole = div()
            .id(self.id)
            .role(Role::ComboBox)
            .aria_label(self.title.unwrap_or_else(|| label.clone()))
            .tab_index(0)
            .relative()
            .flex_none()
            .map(|s| match self.width {
                Some(width) => s.w(px(width)),
                None => s,
            })
            .h(px(if self.small { 28. } else { 34. }))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded(theme::CONTROL_CORNER)
            .text_color(theme::text())
            .text_size(px(if self.small { 12. } else { 13. }))
            .cursor_pointer()
            .focus_visible(|s| s.shadow(theme::ring()))
            .child(body)
            .children(self.icon.map(|name| icon(name, 16., theme::text_muted())))
            .child(div().relative().flex_1().truncate().child(label))
            .child(div().relative().top(px(1.5 * hover + press)).child(icon(
                "caret-down-bold",
                11.,
                theme::mix(theme::text_muted(), theme::text(), hover),
            )))
            .child(
                canvas(move |bounds, _, _| measure.set(bounds), |_, _, _, _| ())
                    .absolute()
                    .inset_0(),
            )
            .on_click(move |_, window, cx| {
                let entries = options.iter().enumerate().map(|(index, option)| {
                    let pick = pick.clone();
                    Entry::new(option.clone(), move |window, cx| pick(index, window, cx))
                        .checked(current == Some(index))
                });
                overlay::menu_below(place.get(), entries.collect(), window, cx);
            });
        touch.attach(whole)
    }
}

/// A row of choices of which one is on.
#[derive(IntoElement)]
pub struct Segments {
    id: ElementId,
    options: Vec<(SharedString, Option<&'static str>)>,
    current: usize,
    wide: bool,
    pick: Rc<dyn Fn(usize, &mut Window, &mut App)>,
}

impl Segments {
    /// Options with an empty label show only their icon.
    pub fn new(
        id: impl Into<ElementId>,
        options: impl IntoIterator<Item = (impl Into<SharedString>, Option<&'static str>)>,
        current: usize,
        pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        let options = options
            .into_iter()
            .map(|(label, icon)| (label.into(), icon));
        Self {
            id: id.into(),
            options: options.collect(),
            current,
            wide: false,
            pick: Rc::new(pick),
        }
    }

    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }
}

impl RenderOnce for Segments {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let slide = motion::slide(self.id.clone(), window, cx);
        let highlight = slide.highlight(Some(self.current), |place, strength, window| {
            let color = theme::control_down().opacity(strength);
            window.paint_quad(fill(place, color).corner_radii(theme::SMALL_CORNER));
        });
        let options = self.options.into_iter().enumerate();
        let parts = options.map(|(index, (label, picture))| {
            let on = index == self.current;
            let color = if on {
                theme::text()
            } else {
                theme::text_muted()
            };
            let pick = self.pick.clone();
            div()
                .id(("segment", index))
                .role(Role::Tab)
                .aria_selected(on)
                .tab_index(0)
                .when(self.wide, |s| s.flex_1())
                .h(px(28.))
                .px(px(if label.is_empty() { 8. } else { 11. }))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .rounded(theme::SMALL_CORNER)
                .text_color(color)
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .relative()
                .hover(|s| s.text_color(theme::text()))
                .focus_visible(|s| s.shadow(theme::ring()))
                .child(slide.mark(index))
                .children(picture.map(|name| icon(name, 15., color)))
                .when(!label.is_empty(), |s| s.child(label))
                .on_click(move |_, window, cx| pick(index, window, cx))
        });
        div()
            .id(self.id)
            .role(Role::TabList)
            .relative()
            .when(!self.wide, |s| s.flex_none())
            .flex()
            .gap(px(2.))
            .p(px(3.))
            .rounded(theme::CONTROL_CORNER)
            .bg(theme::control())
            .text_size(px(12.))
            .child(highlight)
            .children(parts.collect::<Vec<_>>())
    }
}

/// A key on the keyboard.
pub fn keycap(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .min_w(px(22.))
        .h(px(22.))
        .px(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .bg(theme::control())
        .border_1()
        .border_color(theme::line_strong())
        .text_size(px(11.))
        .line_height(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text())
        .child(text.into())
}

/// A small label on top of footage.
pub fn badge(picture: Option<&'static str>, text: impl Into<SharedString>) -> Div {
    let text: SharedString = text.into();
    div()
        .flex_none()
        .h(px(22.))
        .px(px(7.))
        .flex()
        .items_center()
        .gap(px(5.))
        .rounded(theme::SMALL_CORNER)
        .bg(theme::shade())
        .text_size(px(11.))
        .line_height(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(white())
        .children(picture.map(|name| icon(name, 13., white())))
        .when(!text.is_empty(), |s| s.child(text))
}

/// A rounded label in a color, such as the result of a match.
pub fn pill(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .flex_none()
        .h(px(22.))
        .px(px(9.))
        .flex()
        .items_center()
        .rounded_full()
        .bg(color.opacity(0.14))
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(text.into())
}

pub fn progress_bar(part: f32) -> Div {
    div()
        .w_full()
        .h(px(4.))
        .rounded_full()
        .bg(theme::control_down())
        .child(
            div()
                .h_full()
                .w(relative(part.clamp(0., 1.)))
                .rounded_full()
                .bg(theme::accent()),
        )
}

/// A ring that is filled clockwise from the top.
pub fn ring(part: f32, side: f32, width: f32, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            let center = area.center();
            let radius = f32::from(area.size.width) / 2. - width / 2.;
            let spot = |part: f32| {
                let angle = part * std::f32::consts::TAU;
                center + point(px(angle.sin() * radius), px(-angle.cos() * radius))
            };
            let mut arc = |to: f32, color: Hsla| {
                let steps = (to * 64.).ceil().max(2.) as usize;
                let mut path = PathBuilder::stroke(px(width));
                path.move_to(spot(0.));
                for step in 1..=steps {
                    path.line_to(spot(to * step as f32 / steps as f32));
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            };
            arc(1., theme::control_down());
            if part > 0.005 {
                arc(part.min(1.), color);
            }
        },
    )
    .size(px(side))
    .flex_none()
}

/// A line with a name, an explanation, and a control on the right. Settings are made of these.
pub fn row(
    title: impl Into<SharedString>,
    about: impl Into<SharedString>,
    control: impl IntoElement,
) -> Div {
    let about: SharedString = about.into();
    div()
        .w_full()
        .min_h(px(60.))
        .px(px(18.))
        .py(px(12.))
        .flex()
        .items_center()
        .gap(px(24.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.into()))
                .when(!about.is_empty(), |s| {
                    s.child(
                        div()
                            .mt(px(2.))
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(theme::text_muted())
                            .child(about),
                    )
                }),
        )
        .child(div().flex_none().child(control))
}

/// Rows in one box, divided by lines.
pub fn rows(rows: impl IntoIterator<Item = impl IntoElement>) -> Div {
    lines(rows, 0)
        .rounded(theme::PANEL_CORNER)
        .bg(theme::panel())
}

/// Rows without a box, `before` of which come before the first one here.
pub fn lines(rows: impl IntoIterator<Item = impl IntoElement>, before: usize) -> Div {
    let rows = rows.into_iter().enumerate().map(|(index, row)| {
        div()
            .when(index + before > 0, |s| {
                s.border_t_1().border_color(theme::line())
            })
            .child(row)
    });
    div().children(rows.collect::<Vec<_>>())
}

/// The big line at the top of a page.
pub fn title(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(26.))
        .line_height(px(34.))
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}

/// The line above a part of a page.
pub fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(16.))
        .line_height(px(22.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

/// Shown where a list has nothing in it.
pub fn nothing(
    picture: &'static str,
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .child(
            div()
                .size(px(64.))
                .mb(px(10.))
                .rounded(px(18.))
                .bg(theme::panel())
                .flex()
                .items_center()
                .justify_center()
                .child(icon(picture, 30., theme::text_muted())),
        )
        .child(heading(title))
        .child(
            div()
                .max_w(px(360.))
                .text_center()
                .text_color(theme::text_muted())
                .child(text.into()),
        )
}
