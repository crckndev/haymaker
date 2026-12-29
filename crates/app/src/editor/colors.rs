//! Panels for picking a color and a font.

use crate::controls::{Slider, icon};
use crate::text_field::{Changed, TextField, boxed};
use crate::{overlay, theme};
use edit::model::Color;
use gpui::prelude::*;
use gpui::*;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

const SWATCHES: [u32; 20] = [
    0xffffff, 0xc9ccd3, 0x6b7280, 0x17181c, 0x000000, 0xffd21f, 0xff9838, 0xff5a5f, 0xff3b8d,
    0xc04bff, 0x6d5cff, 0x3f8cff, 0x2ac8ff, 0x19d6b0, 0x3fdc6e, 0xb8f13c, 0x7a3b10, 0x8c1c2b,
    0x1d2f6f, 0x0f5132,
];

pub fn to_hsla(color: Color) -> Hsla {
    let [r, g, b, a] = color.0;
    rgba(u32::from_be_bytes([r, g, b, a])).into()
}

/// Hue, saturation and brightness, each from 0 to 1.
fn to_hsv(color: Color) -> [f32; 3] {
    let [r, g, b, _] = color.0.map(|v| f32::from(v) / 255.);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let range = most - least;
    let hue = if range == 0. {
        0.
    } else if most == r {
        ((g - b) / range).rem_euclid(6.)
    } else if most == g {
        (b - r) / range + 2.
    } else {
        (r - g) / range + 4.
    };
    [hue / 6., if most == 0. { 0. } else { range / most }, most]
}

fn from_hsv([h, s, v]: [f32; 3], alpha: f32) -> Color {
    let part = |n: f32| {
        let k = (n + h * 6.) % 6.;
        let value = v - v * s * k.min(4. - k).clamp(0., 1.);
        (value * 255.).round() as u8
    };
    Color([part(5.), part(3.), part(1.), (alpha * 255.).round() as u8])
}

type Pick = Rc<dyn Fn(Color, bool, &mut Window, &mut App)>;

pub struct ColorPicker {
    hsv: [f32; 3],
    alpha: f32,
    with_alpha: bool,
    hex: Entity<TextField>,
    pick: Pick,
    area: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
}

impl ColorPicker {
    fn new(color: Color, with_alpha: bool, pick: Pick, cx: &mut Context<Self>) -> Self {
        let hex = cx.new(|cx| {
            let mut field = TextField::new("RRGGBB", cx);
            field.set_text(&hex_text(color), cx);
            field
        });
        cx.subscribe(&hex, |picker, field, _: &Changed, cx| {
            let text = field.read(cx).text();
            let text = text.trim().trim_start_matches('#');
            if let Ok(value) = u32::from_str_radix(text, 16)
                && text.len() == 6
                && hex_text(picker.color()) != text.to_uppercase()
            {
                picker.hsv = to_hsv(Color::hex(value));
                cx.notify();
            }
        })
        .detach();
        Self {
            hsv: to_hsv(color),
            alpha: f32::from(color.0[3]) / 255.,
            with_alpha,
            hex,
            pick,
            area: Rc::default(),
            dragging: false,
        }
    }

    fn color(&self) -> Color {
        from_hsv(self.hsv, if self.with_alpha { self.alpha } else { 1. })
    }

    fn told(&mut self, done: bool, window: &mut Window, cx: &mut Context<Self>) {
        let color = self.color();
        self.hex
            .update(cx, |field, cx| field.set_text(&hex_text(color), cx));
        (self.pick)(color, done, window, cx);
        cx.notify();
    }

    fn drag(&mut self, at: Point<Pixels>, done: bool, window: &mut Window, cx: &mut Context<Self>) {
        let area = self.area.get();
        let part = |value: Pixels, long: Pixels| {
            (f32::from(value) / f32::from(long).max(1.)).clamp(0., 1.)
        };
        self.hsv[1] = part(at.x - area.left(), area.size.width);
        self.hsv[2] = 1. - part(at.y - area.top(), area.size.height);
        self.told(done, window, cx);
    }
}

fn hex_text(color: Color) -> String {
    let [r, g, b, _] = color.0;
    format!("{r:02X}{g:02X}{b:02X}")
}

impl Render for ColorPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let [hue, strength, light] = self.hsv;
        let pure = to_hsla(from_hsv([hue, 1., 1.], 1.));
        let fade = |angle: f32, from: Hsla, to: Hsla| {
            linear_gradient(
                angle,
                linear_color_stop(from, 0.),
                linear_color_stop(to, 1.),
            )
        };
        let (me, end) = (cx.entity(), cx.entity());
        let measure = self.area.clone();
        let follow = self.dragging.then(|| {
            crate::viewer::follow_mouse(
                move |at, window, cx| {
                    me.update(cx, |picker, cx| picker.drag(at, false, window, cx))
                },
                move |window, cx| {
                    end.update(cx, |picker, cx| {
                        picker.dragging = false;
                        picker.told(true, window, cx);
                    })
                },
            )
        });
        let square = div()
            .id("square")
            .relative()
            .w_full()
            .h(px(136.))
            .rounded(px(8.))
            .bg(pure)
            .child(div().absolute().size_full().rounded(px(8.)).bg(fade(
                90.,
                white(),
                white().opacity(0.),
            )))
            .child(div().absolute().size_full().rounded(px(8.)).bg(fade(
                0.,
                black(),
                black().opacity(0.),
            )))
            .child(
                canvas(move |bounds, _, _| measure.set(bounds), |_, _, _, _| ())
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(strength))
                    .top(relative(1. - light))
                    .ml(px(-7.))
                    .mt(px(-7.))
                    .size(px(14.))
                    .rounded_full()
                    .border_2()
                    .border_color(white())
                    .shadow(theme::shadow()),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|picker, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    picker.dragging = true;
                    picker.drag(event.position, false, window, cx);
                }),
            );
        let rainbow = {
            let step = |n: u32| {
                let color = |n: u32| hsla(n as f32 / 6., 1., 0.5, 1.);
                div()
                    .flex_1()
                    .h_full()
                    .bg(fade(90., color(n), color(n + 1)))
            };
            div()
                .w_full()
                .h(px(8.))
                .flex()
                .rounded_full()
                .overflow_hidden()
                .children((0..6).map(step))
        };
        let (hues, alphas) = (cx.entity(), cx.entity());
        let swatches = SWATCHES.map(|hex| {
            div()
                .id(("swatch", hex as usize))
                .size(px(20.))
                .rounded(px(6.))
                .bg(rgb(hex))
                .border_1()
                .border_color(white().opacity(0.14))
                .cursor_pointer()
                .on_click(cx.listener(move |picker, _, window, cx| {
                    picker.hsv = to_hsv(Color::hex(hex));
                    picker.told(true, window, cx);
                }))
        });
        div()
            .w(px(264.))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(theme::PANEL_CORNER)
            .bg(theme::panel())
            .border_1()
            .border_color(theme::line_strong())
            .shadow(theme::shadow())
            .child(square)
            .child(rainbow)
            .child(Slider::new(
                "hue",
                hue,
                0. ..=1.,
                move |value, done, window, cx| {
                    hues.update(cx, |picker, cx| {
                        picker.hsv[0] = value.min(0.9999);
                        picker.told(done, window, cx);
                    })
                },
            ))
            .when(self.with_alpha, |s| {
                s.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::text_muted())
                                .child("Opacity"),
                        )
                        .child(Slider::new(
                            "alpha",
                            self.alpha,
                            0. ..=1.,
                            move |value, done, window, cx| {
                                alphas.update(cx, |picker, cx| {
                                    picker.alpha = value;
                                    picker.told(done, window, cx);
                                })
                            },
                        )),
                )
            })
            .child(div().flex().flex_wrap().gap(px(4.)).children(swatches))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .size(px(34.))
                            .flex_none()
                            .rounded(px(8.))
                            .bg(to_hsla(self.color()))
                            .border_1()
                            .border_color(white().opacity(0.14)),
                    )
                    .child(div().flex_1().child(boxed(self.hex.clone())))
                    .on_key_down(cx.listener(|picker, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "enter" {
                            picker.told(true, window, cx);
                        }
                    })),
            )
            .children(follow)
    }
}

/// A button that shows a color and lets people pick another one.
pub fn color_button(
    id: impl Into<ElementId>,
    color: Color,
    with_alpha: bool,
    pick: impl Fn(Color, bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let place = Rc::new(Cell::new(Bounds::default()));
    let measure = place.clone();
    let pick: Pick = Rc::new(pick);
    div()
        .id(id)
        .relative()
        .w(px(58.))
        .h(px(26.))
        .rounded(px(7.))
        .bg(to_hsla(color))
        .border_1()
        .border_color(white().opacity(0.2))
        .cursor_pointer()
        .hover(|s| s.border_color(white().opacity(0.6)))
        .child(
            canvas(move |bounds, _, _| measure.set(bounds), |_, _, _, _| ())
                .absolute()
                .size_full(),
        )
        .on_click(move |_, window, cx| {
            let pick = pick.clone();
            let view = cx.new(|cx| ColorPicker::new(color, with_alpha, pick, cx));
            overlay::panel_below(place.get(), view.into(), window, cx);
        })
}

type Chosen = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// A list of fonts, each written in itself.
pub struct FontPicker {
    fonts: Arc<Vec<String>>,
    current: String,
    search: Entity<TextField>,
    pick: Chosen,
}

impl Render for FontPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self.search.read(cx).text().to_lowercase();
        let found = self
            .fonts
            .iter()
            .filter(|f| f.to_lowercase().contains(text.trim()));
        let rows = found.take(300).enumerate().map(|(index, font)| {
            let (name, on) = (font.clone(), *font == self.current);
            div()
                .id(("font", index))
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(7.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::control()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(15.))
                        .font_family(font.clone())
                        .child(font.clone()),
                )
                .when(on, |s| s.child(icon("check-bold", 13., theme::accent())))
                .on_click(cx.listener(move |picker, _, window, cx| {
                    picker.current.clone_from(&name);
                    (picker.pick)(&name, window, cx);
                    cx.notify();
                }))
        });
        let rows: Vec<_> = rows.collect();
        div()
            .w(px(284.))
            .p(px(10.))
            .rounded(theme::PANEL_CORNER)
            .bg(theme::panel())
            .border_1()
            .border_color(theme::line_strong())
            .shadow(theme::shadow())
            .child(boxed(self.search.clone()))
            .child(
                div()
                    .id("fonts")
                    .mt(px(8.))
                    .h(px(320.))
                    .overflow_y_scroll()
                    .children(rows),
            )
    }
}

pub fn font_button(
    current: String,
    fonts: Arc<Vec<String>>,
    pick: impl Fn(&str, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let place = Rc::new(Cell::new(Bounds::default()));
    let measure = place.clone();
    let pick: Chosen = Rc::new(pick);
    div()
        .id("font")
        .relative()
        .w_full()
        .h(px(36.))
        .px(px(11.))
        .flex()
        .items_center()
        .rounded(theme::CONTROL_CORNER)
        .bg(theme::control())
        .hover(|s| s.bg(theme::control_hover()))
        .cursor_pointer()
        .child(
            canvas(move |bounds, _, _| measure.set(bounds), |_, _, _, _| ())
                .absolute()
                .size_full(),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(15.))
                .font_family(current.clone())
                .child(current.clone()),
        )
        .child(icon("caret-down-bold", 13., theme::text_muted()))
        .on_click(move |_, window, cx| {
            let (pick, fonts, current) = (pick.clone(), fonts.clone(), current.clone());
            let view = cx.new(|cx| {
                let search = cx.new(|cx| TextField::new("Search fonts", cx));
                cx.subscribe(&search, |_, _, _: &Changed, cx| cx.notify())
                    .detach();
                FontPicker {
                    fonts,
                    current,
                    search,
                    pick,
                }
            });
            let field = view.read(cx).search.focus_handle(cx);
            overlay::panel_below(place.get(), view.into(), window, cx);
            window.focus(&field, cx);
        })
}

#[cfg(test)]
mod tests {
    use super::{from_hsv, to_hsv};
    use edit::model::Color;

    #[test]
    fn converts_colors_both_ways() {
        for hex in super::SWATCHES {
            let color = Color::hex(hex);
            let back = from_hsv(to_hsv(color), 1.);
            for (a, b) in color.0.iter().zip(back.0) {
                assert!(a.abs_diff(b) <= 1, "{hex:06x}: {color:?} became {back:?}");
            }
        }
        assert_eq!(from_hsv([0.5, 1., 1.], 0.5).0, [0, 255, 255, 128]);
    }
}
