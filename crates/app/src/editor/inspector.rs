//! Everything that can be changed about whatever is chosen.

use super::colors::{color_button, font_button};
use super::samples::Sample;
use super::*;
use crate::controls::{Button, Segments, Select, Slider, Switch, heading, icon};
use crate::overlay::{Entry, menu};
use crate::scroller::Scroller;
use crate::text_field::boxed;
use crate::{format, pictures};

/// A number of an item that can change over time.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Prop {
    X,
    Y,
    Scale,
    Rotation,
    Opacity,
    Volume,
    /// Strength of an effect block.
    Amount,
    /// Strength of one of the item's own effects.
    Effect(usize),
}

impl Prop {
    fn of(self, item: &Item) -> Option<&Value> {
        Some(match self {
            Self::X => &item.place.x,
            Self::Y => &item.place.y,
            Self::Scale => &item.place.scale,
            Self::Rotation => &item.place.rotation,
            Self::Opacity => &item.place.opacity,
            Self::Volume => &item.sound.volume,
            Self::Amount => match &item.content {
                Content::Effect(effect) => &effect.amount,
                _ => return None,
            },
            Self::Effect(n) => &item.effects.get(n)?.amount,
        })
    }

    fn of_mut(self, item: &mut Item) -> Option<&mut Value> {
        Some(match self {
            Self::X => &mut item.place.x,
            Self::Y => &mut item.place.y,
            Self::Scale => &mut item.place.scale,
            Self::Rotation => &mut item.place.rotation,
            Self::Opacity => &mut item.place.opacity,
            Self::Volume => &mut item.sound.volume,
            Self::Amount => match &mut item.content {
                Content::Effect(effect) => &mut effect.amount,
                _ => return None,
            },
            Self::Effect(n) => &mut item.effects.get_mut(n)?.amount,
        })
    }
}

/// How a number is shown.
#[derive(Clone, Copy)]
enum Unit {
    Percent,
    Degrees,
    Seconds,
    Times,
}

impl Unit {
    fn write(self, value: f32) -> String {
        match self {
            Self::Percent => format!("{:.0}%", value * 100.),
            Self::Degrees => format!("{value:.0}°"),
            Self::Seconds => format!("{value:.1} s"),
            Self::Times => format!("{}×", tracks::trim_zeros(value)),
        }
    }
}

/// Speed curves to start from: name, and points of place and speed.
const CURVES: [(&str, &[(f32, f32)]); 6] = [
    (
        "Slow middle",
        &[
            (0., 1.6),
            (0.32, 1.6),
            (0.44, 0.4),
            (0.58, 0.4),
            (0.7, 1.6),
            (1., 1.6),
        ],
    ),
    (
        "Fast middle",
        &[
            (0., 0.6),
            (0.3, 0.6),
            (0.45, 3.),
            (0.6, 3.),
            (0.75, 0.6),
            (1., 0.6),
        ],
    ),
    (
        "Slow end",
        &[(0., 1.5), (0.55, 1.5), (0.72, 0.4), (1., 0.4)],
    ),
    (
        "Slow start",
        &[(0., 0.4), (0.28, 0.4), (0.45, 1.5), (1., 1.5)],
    ),
    (
        "Pulses",
        &[
            (0., 2.),
            (0.2, 0.5),
            (0.4, 2.),
            (0.6, 0.5),
            (0.8, 2.),
            (1., 0.5),
        ],
    ),
    (
        "Bullet time",
        &[
            (0., 2.5),
            (0.38, 2.5),
            (0.42, 0.18),
            (0.62, 0.18),
            (0.66, 2.5),
            (1., 2.5),
        ],
    ),
];

const SPEEDS: [f32; 6] = [0.25, 0.5, 1., 1.5, 2., 4.];

fn line(label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div()
        .min_h(px(34.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(div().text_color(theme::text_muted()).child(label.into()))
        .child(control)
}

fn readout(text: impl Into<SharedString>) -> Div {
    div()
        .font_features(theme::steady_digits())
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .child(text.into())
}

fn chips(all: Vec<Stateful<Div>>) -> Div {
    div().flex().flex_wrap().gap(px(6.)).children(all)
}

fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .bg(if on {
            theme::accent()
        } else {
            theme::control()
        })
        .text_color(if on {
            theme::on_accent()
        } else {
            theme::text()
        })
        .when(!on, |s| s.hover(|s| s.bg(theme::control_hover())))
        .child(label.into())
}

impl Editor {
    /// The moment that values of an item are shown for.
    fn moment(&self, item: &Item) -> Time {
        (self.now() - item.start).clamp(0, item.length)
    }

    // ------------------------------------------------------------ building blocks

    /// A row for a number that can have keys.
    fn animated(
        &self,
        prop: Prop,
        label: &'static str,
        range: (f32, f32),
        rest: f32,
        unit: Unit,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(item) = self.lead() else {
            return div();
        };
        let Some(value) = prop.of(item) else {
            return div();
        };
        let time = self.moment(item);
        let frame = self.project.frame();
        let now = value.at(time);
        let here = value
            .keys
            .iter()
            .find(|k| (k.at - time).abs() <= frame / 2)
            .copied();
        let animated = value.is_animated();
        let id = item.id;
        let start = item.start;
        let name: SharedString = format!("{prop:?}").into();
        let me = cx.entity();
        let slider = Slider::new(
            SharedString::from(format!("value {name}")),
            now,
            range.0..=range.1,
            move |value, done, _, cx| {
                me.update(cx, |editor, cx| {
                    let now = editor.now();
                    editor.change_chosen(done, cx, |item| {
                        let time = here.map_or((now - item.start).clamp(0, item.length), |k| k.at);
                        if let Some(there) = prop.of_mut(item) {
                            there.set(time, value);
                        }
                    });
                });
            },
        )
        .rest(rest);
        let to = |forward: bool| {
            let keys = value.keys.iter().map(|k| k.at);
            if forward {
                keys.filter(|&k| k > time + frame / 2).min()
            } else {
                keys.filter(|&k| k < time - frame / 2).max()
            }
        };
        let step = |name: &'static str, picture: &'static str, to: Option<Time>| {
            div()
                .id(name)
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .when_some(to, |s, to| {
                    s.cursor_pointer()
                        .on_click(cx.listener(move |editor, _, _, cx| editor.seek(start + to, cx)))
                })
                .child(icon(
                    picture,
                    10.,
                    if to.is_some() {
                        theme::text_muted()
                    } else {
                        theme::line_strong()
                    },
                ))
        };
        let diamond = div()
            .id("key")
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::control_hover()))
            .child(icon(
                if here.is_some() {
                    "diamond-fill"
                } else {
                    "diamond"
                },
                13.,
                if here.is_some() {
                    theme::accent()
                } else if animated {
                    theme::text()
                } else {
                    theme::text_faint()
                },
            ))
            .tooltip(overlay::tip(if here.is_some() {
                "Remove this key. Right-click for more"
            } else {
                "Set a key here, so that the value can change over time"
            }))
            .on_click(cx.listener(move |editor, _, _, cx| {
                editor.change(cx, |project| {
                    if let Some(value) = project.item_mut(id).and_then(|i| prop.of_mut(i)) {
                        match here {
                            Some(key) => drop(value.remove_key(key.at, 0)),
                            None => value.set_key(time, now),
                        }
                    }
                });
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |editor, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    editor.key_menu(id, prop, here, event.position, window, cx);
                }),
            );
        let row = div()
            .id(SharedString::from(format!("row {name}")))
            .child(
                div()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(div().flex_1().text_color(theme::text_muted()).child(label))
                    .child(readout(unit.write(now)))
                    .when(animated, |s| {
                        s.child(step("earlier key", "caret-left-bold", to(false)))
                    })
                    .child(diamond)
                    .when(animated, |s| {
                        s.child(step("later key", "caret-right-bold", to(true)))
                    }),
            )
            .child(slider);
        div().child(row)
    }

    fn key_menu(
        &mut self,
        id: u64,
        prop: Prop,
        here: Option<Key>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let me = cx.entity();
        let mut entries = Vec::new();
        if let Some(key) = here {
            entries.push(Entry::heading("Until the next key"));
            for ease in Ease::ALL {
                let me = me.clone();
                entries.push(
                    Entry::new(ease.name(), move |_, cx| {
                        me.update(cx, |editor, cx| {
                            editor.change(cx, |project| {
                                let value = project.item_mut(id).and_then(|i| prop.of_mut(i));
                                if let Some(known) =
                                    value.and_then(|v| v.keys.iter_mut().find(|k| k.at == key.at))
                                {
                                    known.ease = ease;
                                }
                            });
                        })
                    })
                    .checked(ease == key.ease),
                );
            }
            entries.push(Entry::heading(""));
        }
        entries.push(
            Entry::new("Remove all keys", move |_, cx| {
                me.update(cx, |editor, cx| {
                    let now = editor.now();
                    editor.change(cx, |project| {
                        if let Some(item) = project.item_mut(id) {
                            let time = (now - item.start).clamp(0, item.length);
                            if let Some(value) = prop.of_mut(item) {
                                *value = Value::fixed(value.at(time));
                            }
                        }
                    });
                })
            })
            .icon("trash"),
        );
        menu(at, entries, window, cx);
    }

    /// A row for a number that stays the same.
    fn plain(
        &self,
        label: &'static str,
        value: f32,
        range: (f32, f32),
        rest: f32,
        unit: Unit,
        cx: &mut Context<Self>,
        set: impl Fn(&mut Item, f32) + 'static,
    ) -> Div {
        self.number(
            label,
            value,
            range,
            rest,
            unit,
            cx,
            move |editor, value, done, cx| editor.change_chosen(done, cx, |item| set(item, value)),
        )
    }

    fn number(
        &self,
        label: &'static str,
        value: f32,
        range: (f32, f32),
        rest: f32,
        unit: Unit,
        cx: &mut Context<Self>,
        set: impl Fn(&mut Self, f32, bool, &mut Context<Self>) + 'static,
    ) -> Div {
        let me = cx.entity();
        div()
            .child(
                div()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_color(theme::text_muted()).child(label))
                    .child(readout(unit.write(value))),
            )
            .child(
                Slider::new(
                    label,
                    value,
                    range.0..=range.1,
                    move |value, done, _, cx| {
                        me.update(cx, |editor, cx| set(editor, value, done, cx));
                    },
                )
                .rest(rest),
            )
    }

    /// Properties under a heading that folds. With a switch, the whole group can be off.
    fn group(
        &self,
        name: &'static str,
        on: Option<bool>,
        content: Div,
        cx: &mut Context<Self>,
        switch: impl Fn(&mut Item, bool) + 'static,
    ) -> Div {
        let open = match on {
            Some(on) => on,
            None => self.unfolded.contains(&name),
        };
        let me = cx.entity();
        let switch = std::rc::Rc::new(switch);
        div()
            .border_t_1()
            .border_color(theme::line())
            .child(
                div()
                    .id(name)
                    .h(px(46.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name)
                    .map(|s| match on {
                        Some(on) => s.child(Switch::new(
                            SharedString::from(format!("switch {name}")),
                            on,
                            move |on, _, cx| {
                                let switch = switch.clone();
                                me.update(cx, |editor, cx| {
                                    editor.change_chosen(true, cx, |item| switch(item, on))
                                });
                            },
                        )),
                        None => s
                            .cursor_pointer()
                            .child(icon(
                                if open {
                                    "caret-up-bold"
                                } else {
                                    "caret-down-bold"
                                },
                                12.,
                                theme::text_muted(),
                            ))
                            .on_click(cx.listener(move |editor, _, _, cx| {
                                match editor.unfolded.iter().position(|n| *n == name) {
                                    Some(place) => drop(editor.unfolded.remove(place)),
                                    None => editor.unfolded.push(name),
                                }
                                cx.notify();
                            })),
                    }),
            )
            .when(open, |s| {
                s.child(content.pb(px(16.)).flex().flex_col().gap(px(6.)))
            })
    }

    fn fold(&self, name: &'static str, content: Div, cx: &mut Context<Self>) -> Div {
        self.group(name, None, content, cx, |_, _| ())
    }

    fn color(
        &self,
        label: &'static str,
        color: Color,
        alpha: bool,
        cx: &mut Context<Self>,
        set: impl Fn(&mut Item, Color) + 'static,
    ) -> Div {
        let me = cx.entity();
        line(
            label,
            color_button(label, color, alpha, move |color, done, _, cx| {
                me.update(cx, |editor, cx| {
                    editor.change_chosen(done, cx, |item| set(item, color))
                });
            }),
        )
    }

    fn switch(
        &self,
        label: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        set: impl Fn(&mut Item, bool) + 'static,
    ) -> Div {
        let me = cx.entity();
        line(
            label,
            Switch::new(label, on, move |on, _, cx| {
                me.update(cx, |editor, cx| {
                    editor.change_chosen(true, cx, |item| set(item, on))
                });
            }),
        )
    }

    // ------------------------------------------------------------ the panel

    pub(super) fn inspector(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Div {
        let content = if let Some(id) = self.cut {
            self.transition_page(id, cx)
        } else if let Some(item) = self.lead().cloned() {
            self.item_page(&item, cx)
        } else {
            self.project_page(cx)
        };
        let key = self.cut.or(self.chosen.first().copied()).unwrap_or(0) * 8 + self.tab as u64;
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::page())
            .border_l_1()
            .border_color(theme::line())
            .children(content.0)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(Scroller::new("inspector", content.1.px(px(18.)).pb(px(28.))).key(key)),
            )
    }

    /// Heading with tabs, and the page itself.
    fn item_page(&mut self, item: &Item, cx: &mut Context<Self>) -> (Option<Div>, Div) {
        let tabs: &[(Tab, &str, &str)] = match &item.content {
            Content::Video(v) if v.freeze => &[
                (Tab::Main, "resize", "Place"),
                (Tab::Color, "palette", "Color"),
                (Tab::Effects, "sparkle", "Effects"),
                (Tab::Motion, "wind", "Motion"),
            ],
            Content::Video(_) => &[
                (Tab::Main, "resize", "Place"),
                (Tab::Sound, "speaker-high", "Sound"),
                (Tab::Speed, "speedometer", "Speed"),
                (Tab::Color, "palette", "Color"),
                (Tab::Effects, "sparkle", "Effects"),
                (Tab::Motion, "wind", "Motion"),
            ],
            Content::Image(_) => &[
                (Tab::Main, "resize", "Place"),
                (Tab::Color, "palette", "Color"),
                (Tab::Effects, "sparkle", "Effects"),
                (Tab::Motion, "wind", "Motion"),
            ],
            Content::Text(_) => &[
                (Tab::Main, "text-t", "Text"),
                (Tab::Speed, "resize", "Place"),
                (Tab::Motion, "wind", "Motion"),
                (Tab::Effects, "sparkle", "Effects"),
            ],
            Content::Shape(_) => &[
                (Tab::Main, "shapes", "Shape"),
                (Tab::Speed, "resize", "Place"),
                (Tab::Motion, "wind", "Motion"),
                (Tab::Effects, "sparkle", "Effects"),
            ],
            Content::Area(_) => &[
                (Tab::Main, "resize", "Area"),
                (Tab::Motion, "wind", "Motion"),
            ],
            Content::Sound(_) => &[
                (Tab::Main, "speaker-high", "Sound"),
                (Tab::Speed, "speedometer", "Speed"),
            ],
            Content::Effect(_) => &[(Tab::Main, "sparkle", "Effect")],
        };
        if !tabs.iter().any(|t| t.0 == self.tab) {
            self.tab = Tab::Main;
        }
        let (picture, name, color) = tracks::block_look(item);
        let count = self.chosen.len();
        let head = div()
            .h(px(50.))
            .px(px(18.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .size(px(26.))
                    .flex_none()
                    .rounded(px(7.))
                    .bg(color)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(picture, 14., white())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if count > 1 {
                        format!("{count} blocks")
                    } else {
                        name.to_string()
                    }),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::text_faint())
                    .child(format!("{:.1} s", item.length as f64 / 1e6)),
            );
        let buttons = tabs.iter().map(|&(tab, picture, name)| {
            let on = tab == self.tab;
            let color = if on {
                theme::text()
            } else {
                theme::text_muted()
            };
            let picture = if on {
                format!("{picture}-fill")
            } else {
                picture.to_owned()
            };
            div()
                .id(name)
                .group("tab")
                .relative()
                .flex_1()
                .h(px(46.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(3.))
                .cursor_pointer()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .hover(|s| s.text_color(theme::text()))
                .child(
                    icon(picture, 17., color).group_hover("tab", |s| s.text_color(theme::text())),
                )
                .child(name)
                .when(on, |s| {
                    s.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .w(px(26.))
                            .h(px(2.))
                            .rounded_full()
                            .bg(theme::accent()),
                    )
                })
                .on_click(cx.listener(move |editor, _, _, cx| {
                    editor.tab = tab;
                    cx.notify();
                }))
        });
        let head = div().flex_none().child(head).when(tabs.len() > 1, |s| {
            s.child(
                div()
                    .px(px(8.))
                    .flex()
                    .border_b_1()
                    .border_color(theme::line())
                    .children(buttons.collect::<Vec<_>>()),
            )
        });
        let text = matches!(item.content, Content::Text(_) | Content::Shape(_));
        let page = match self.tab {
            Tab::Main => match &item.content {
                Content::Video(_) | Content::Image(_) => self.place_page(item, cx),
                Content::Text(content) => self.text_page(content, cx),
                Content::Shape(shape) => self.shape_page(shape, cx),
                Content::Area(area) => self.area_page(item, area, cx),
                Content::Sound(sound) => self.sound_page(item, Some(sound), cx),
                Content::Effect(effect) => self.effect_page(effect, cx),
            },
            Tab::Speed if text => self.place_page(item, cx),
            Tab::Speed => self.speed_page(item, cx),
            Tab::Sound => self.sound_page(item, None, cx),
            Tab::Color => self.color_page(item, cx),
            Tab::Effects => self.own_effects_page(item, cx),
            Tab::Motion => self.motion_page(item, cx),
        };
        (Some(head), page.pt(px(8.)))
    }

    fn place_page(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let film = matches!(item.content, Content::Video(_) | Content::Image(_));
        let place = &item.place;
        let me = cx.entity();
        let fit = Segments::new(
            "fit",
            [
                ("Show all", Some("arrows-in")),
                ("Fill", Some("arrows-out")),
            ],
            usize::from(place.fit == Fit::Cover),
            move |index, _, cx| {
                me.update(cx, |editor, cx| {
                    editor.change_chosen(true, cx, |item| {
                        item.place.fit = if index == 1 { Fit::Cover } else { Fit::Inside };
                        item.place.scale = Value::fixed(1.);
                    })
                })
            },
        )
        .wide();
        let act = |name: &'static str,
                   picture: &'static str,
                   tip: &'static str,
                   on: bool,
                   act: fn(&mut Item)| {
            Button::icon_only(name, picture, tip)
                .normal()
                .on(on)
                .on_click(cx.listener(move |editor, _, _, cx| editor.change_chosen(true, cx, act)))
        };
        let quick = div()
            .flex()
            .gap(px(6.))
            .child(act(
                "center",
                "align-center-horizontal",
                "Center",
                false,
                |i| {
                    (i.place.x, i.place.y) = (Value::fixed(0.), Value::fixed(0.));
                },
            ))
            .child(act(
                "flip x",
                "flip-horizontal",
                "Flip left and right",
                place.flip_x,
                |i| i.place.flip_x = !i.place.flip_x,
            ))
            .child(act(
                "flip y",
                "flip-vertical",
                "Flip up and down",
                place.flip_y,
                |i| i.place.flip_y = !i.place.flip_y,
            ))
            .child(act(
                "turn",
                "arrow-clockwise",
                "Turn by 90 degrees",
                false,
                |i| {
                    let turned = i.place.rotation.at(0) + 90.;
                    i.place.rotation =
                        Value::fixed(if turned > 180. { turned - 360. } else { turned });
                },
            ))
            .child(act(
                "reset",
                "arrow-counter-clockwise",
                "Reset everything here",
                false,
                |i| {
                    i.place = Place {
                        fit: i.place.fit,
                        ..Place::default()
                    }
                },
            ));
        let position = div()
            .when(film, |s| s.child(fit).child(div().h(px(4.))))
            .child(self.animated(Prop::Scale, "Size", (0.05, 4.), 1., Unit::Percent, cx))
            .child(self.animated(Prop::X, "Left and right", (-1., 1.), 0., Unit::Percent, cx))
            .child(self.animated(Prop::Y, "Up and down", (-1., 1.), 0., Unit::Percent, cx))
            .child(self.animated(
                Prop::Rotation,
                "Rotation",
                (-180., 180.),
                0.,
                Unit::Degrees,
                cx,
            ))
            .child(self.animated(Prop::Opacity, "Opacity", (0., 1.), 1., Unit::Percent, cx))
            .child(div().h(px(4.)))
            .child(quick);
        let crop = place.crop;
        let side =
            |label: &'static str, value: f32, set: fn(&mut Crop, f32), cx: &mut Context<Self>| {
                self.plain(
                    label,
                    value,
                    (0., 0.9),
                    0.,
                    Unit::Percent,
                    cx,
                    move |item, value| set(&mut item.place.crop, value),
                )
            };
        let crop = div()
            .child(side(
                "Left side",
                crop.left,
                |c, v| c.left = v.min(0.95 - c.right),
                cx,
            ))
            .child(side(
                "Right side",
                crop.right,
                |c, v| c.right = v.min(0.95 - c.left),
                cx,
            ))
            .child(side(
                "Top",
                crop.top,
                |c, v| c.top = v.min(0.95 - c.bottom),
                cx,
            ))
            .child(side(
                "Bottom",
                crop.bottom,
                |c, v| c.bottom = v.min(0.95 - c.top),
                cx,
            ));
        let me = cx.entity();
        let blend = Select::new(
            "blend",
            Blend::ALL.map(Blend::name),
            Blend::ALL.iter().position(|b| *b == item.blend),
            move |index, _, cx| {
                me.update(cx, |editor, cx| {
                    editor.change_chosen(true, cx, |item| item.blend = Blend::ALL[index])
                });
            },
        )
        .width(150.);
        let shape = div()
            .child(self.plain(
                "Round corners",
                place.corner,
                (0., 1.),
                0.,
                Unit::Percent,
                cx,
                |i, v| i.place.corner = v,
            ))
            .child(self.plain(
                "Stretch",
                place.stretch,
                (0.2, 3.),
                1.,
                Unit::Percent,
                cx,
                |i, v| i.place.stretch = v,
            ))
            .child(line("Blending", blend));
        div()
            .child(self.fold("Position", position, cx).border_t_0())
            .when(film, |s| s.child(self.fold("Crop", crop, cx)))
            .child(self.fold("Shape and blending", shape, cx))
    }

    // ------------------------------------------------------------ sound and speed

    fn sound_page(&self, item: &Item, clip: Option<&SoundClip>, cx: &mut Context<Self>) -> Div {
        let sound = &item.sound;
        let longest = (item.length as f32 / 2e6).clamp(0.2, 10.);
        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(self.animated(Prop::Volume, "Volume", (0., 2.), 1., Unit::Percent, cx))
            .child(self.plain(
                "Fade in",
                sound.fade_in as f32 / 1e6,
                (0., longest),
                0.,
                Unit::Seconds,
                cx,
                |i, v| i.sound.fade_in = (v * 1e6) as Time,
            ))
            .child(self.plain(
                "Fade out",
                sound.fade_out as f32 / 1e6,
                (0., longest),
                0.,
                Unit::Seconds,
                cx,
                |i, v| i.sound.fade_out = (v * 1e6) as Time,
            ))
            .child(self.switch("Mute", sound.muted, cx, |i, on| i.sound.muted = on))
            .child(
                self.switch("Remove background noise", sound.clean, cx, |i, on| {
                    i.sound.clean = on
                }),
            );
        if let Some(clip) = clip {
            let roles = [Role::Music, Role::Effect, Role::Voice, Role::Game];
            let me = cx.entity();
            let role = Select::new(
                "role",
                ["Music", "Sound effect", "Voice", "Game"],
                roles.iter().position(|r| *r == clip.role),
                move |index, _, cx| {
                    me.update(cx, |editor, cx| {
                        editor.change_chosen(true, cx, |item| {
                            if let Content::Sound(sound) = &mut item.content {
                                sound.role = roles[index];
                            }
                        })
                    });
                },
            )
            .width(150.);
            page = page.child(line("This is", role));
            if clip.role == Role::Music {
                let id = item.id;
                let found = clip.beats.len();
                page = page
                    .child(self.duck(cx))
                    .child(div().h(px(6.)))
                    .child(
                        Button::new("beats", if found > 0 { "Find the beats again" } else { "Find the beats" })
                            .icon("wave-sine")
                            .normal()
                            .wide()
                            .on_click(cx.listener(move |editor, _, _, cx| editor.find_beats(id, cx))),
                    )
                    .when(found > 0, |s| {
                        s.child(
                            Button::new("cut to beats", "Cut the clips to the beat")
                                .icon("scissors")
                                .normal()
                                .wide()
                                .on_click(cx.listener(move |editor, _, _, cx| editor.cut_to_beats(id, cx))),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(theme::text_faint())
                                .child(format!("{found} beats are marked on the block. Everything you move sticks to them.")),
                        )
                    });
            }
        }
        if let Content::Video(video) = &item.content {
            let rows = video.streams.iter().enumerate().map(|(index, stream)| {
                let me = cx.entity();
                let name = if stream.name.is_empty() {
                    format!("Track {}", index + 1)
                } else {
                    stream.name.clone()
                };
                let speaker = if stream.muted {
                    "speaker-slash-fill"
                } else {
                    "speaker-high-fill"
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(40.))
                    .child(
                        div()
                            .id(("stream", index))
                            .size(px(28.))
                            .flex_none()
                            .rounded(px(7.))
                            .bg(theme::control())
                            .hover(|s| s.bg(theme::control_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(
                                speaker,
                                15.,
                                if stream.muted {
                                    theme::text_faint()
                                } else {
                                    tracks::role_color(stream.role)
                                },
                            ))
                            .on_click(cx.listener(move |editor, _, _, cx| {
                                editor.change_chosen(true, cx, |item| {
                                    if let Content::Video(video) = &mut item.content
                                        && let Some(stream) = video.streams.get_mut(index)
                                    {
                                        stream.muted = !stream.muted;
                                    }
                                });
                            })),
                    )
                    .child(div().w(px(74.)).truncate().text_size(px(12.5)).child(name))
                    .child(
                        div().flex_1().child(
                            Slider::new(
                                ("stream volume", index),
                                stream.volume,
                                0. ..=2.,
                                move |value, done, _, cx| {
                                    me.update(cx, |editor, cx| {
                                        editor.change_chosen(done, cx, |item| {
                                            if let Content::Video(video) = &mut item.content
                                                && let Some(stream) = video.streams.get_mut(index)
                                            {
                                                stream.volume = value;
                                            }
                                        });
                                    });
                                },
                            )
                            .rest(1.),
                        ),
                    )
            });
            let rows: Vec<_> = rows.collect();
            if !rows.is_empty() {
                page = page
                    .child(
                        div()
                            .mt(px(10.))
                            .child(heading("Tracks of this clip").text_size(px(13.))),
                    )
                    .children(rows)
                    .child(
                        div().mt(px(6.)).child(
                            Button::new("detach", "Detach the sound")
                                .icon("link-break")
                                .normal()
                                .wide()
                                .on_click(cx.listener(|editor, _, _, cx| editor.detach_sound(cx))),
                        ),
                    );
            }
        }
        page
    }

    fn duck(&self, cx: &mut Context<Self>) -> Div {
        self.number(
            "Quieter while someone talks",
            self.project.master.duck,
            (0., 1.),
            0.,
            Unit::Percent,
            cx,
            |editor, value, done, cx| {
                editor.adjust(done, cx, |project| project.master.duck = value)
            },
        )
    }

    /// Moves the end of every clip on the main track to the nearest beat of a song.
    fn cut_to_beats(&mut self, song: u64, cx: &mut Context<Self>) {
        let Some(beats) = self
            .project
            .item(song)
            .map(|i| i.moments().into_iter().map(|m| m.0).collect::<Vec<_>>())
        else {
            return;
        };
        let Some(track) = self.main_track().filter(|_| beats.len() > 1) else {
            return overlay::note("music-notes", "Add a few clips first", cx);
        };
        let mut moved = 0;
        self.change(cx, |project| {
            let ids: Vec<u64> = project.tracks[track].items.iter().map(|i| i.id).collect();
            let mut at = project.tracks[track].items.first().map_or(0, |i| i.start);
            for id in ids {
                let Some(item) = project.item_mut(id) else {
                    continue;
                };
                item.start = at;
                let end = item.end();
                // Clips only get shorter, and never to nothing.
                let beat = beats
                    .iter()
                    .copied()
                    .filter(|b| *b <= end && *b - at > SECOND / 3)
                    .max();
                if let Some(beat) = beat.filter(|b| end - b < 3 * SECOND) {
                    project.trim(id, false, beat);
                    moved += 1;
                }
                at = project.item(id).map_or(at, Item::end);
            }
            project.tidy();
        });
        overlay::note(
            "music-notes-fill",
            format!("Cut {} to the beat", format::count(moved, "clip")),
            cx,
        );
    }

    fn speed_page(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let Some(speed) = item.speed().cloned() else {
            return div();
        };
        let id = item.id;
        let me = cx.entity();
        let set = move |editor: &mut Self, speed: Speed, done: bool, cx: &mut Context<Self>| {
            editor.adjust(done, cx, |project| project.set_speed(id, speed));
        };
        // Twice as fast is as far from normal as half as fast.
        let level = speed.factor.max(0.01).log2();
        let (curve, reset) = (speed.curve.clone(), speed.curve.clone());
        let slider = Slider::new("speed", level, -3.32..=3.32, move |level, done, _, cx| {
            let factor = level.exp2();
            let factor = SPEEDS
                .into_iter()
                .find(|s| (s / factor - 1.).abs() < 0.03)
                .unwrap_or((factor * 100.).round() / 100.);
            let speed = Speed {
                factor,
                curve: curve.clone(),
            };
            me.update(cx, |editor, cx| set(editor, speed, done, cx));
        })
        .rest(0.);
        let quick = SPEEDS.map(|factor| {
            let curve = reset.clone();
            chip(
                ("speed", (factor * 100.) as usize),
                Unit::Times.write(factor),
                (speed.factor - factor).abs() < 0.004,
            )
            .on_click(cx.listener(move |editor, _, _, cx| {
                set(
                    editor,
                    Speed {
                        factor,
                        curve: curve.clone(),
                    },
                    true,
                    cx,
                )
            }))
        });
        let factor = speed.factor;
        let curves = CURVES.iter().enumerate().map(|(index, (name, points))| {
            let on = speed.curve == *points;
            curve_card(index, name, points, on).on_click(cx.listener(move |editor, _, _, cx| {
                let curve = if on { Vec::new() } else { points.to_vec() };
                set(editor, Speed { factor, curve }, true, cx);
            }))
        });
        let curves: Vec<_> = curves.collect();
        let video = match &item.content {
            Content::Video(v) => Some((v.reverse, v.keep_pitch)),
            _ => None,
        };
        let pitch = match &item.content {
            Content::Video(v) => v.keep_pitch,
            Content::Sound(s) => s.keep_pitch,
            _ => true,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_color(theme::text_muted()).child("Speed"))
                    .child(readout(Unit::Times.write(speed.factor))),
            )
            .child(slider)
            .child(chips(quick.into_iter().collect()))
            .child(self.switch(
                "Keep voices natural",
                pitch,
                cx,
                |item, on| match &mut item.content {
                    Content::Video(v) => v.keep_pitch = on,
                    Content::Sound(s) => s.keep_pitch = on,
                    _ => {}
                },
            ))
            .when_some(video, |s, (reverse, _)| {
                s.child(self.switch("Play backwards", reverse, cx, |item, on| {
                    if let Content::Video(video) = &mut item.content {
                        video.reverse = on;
                    }
                }))
                .child(
                    Button::new("hold", "Hold the picture at the playhead")
                        .icon("snowflake")
                        .normal()
                        .wide()
                        .on_click(cx.listener(|editor, _, _, cx| editor.hold_picture(cx))),
                )
                .child(heading("Speed curve").text_size(px(13.)).mt(px(10.)))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_between()
                        .gap_y(px(8.))
                        .children(curves),
                )
                .when(!speed.curve.is_empty(), |s| {
                    s.child(self.curve_editor(id, &speed, cx))
                })
            })
    }

    /// The curve of a clip, large, with points to drag.
    fn curve_editor(&self, id: u64, speed: &Speed, cx: &mut Context<Self>) -> Div {
        const HEIGHT: f32 = 120.;
        let area = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let measure = area.clone();
        let points = speed.curve.clone();
        let factor = speed.factor;
        let drawn = points.clone();
        let dots = points.iter().enumerate().map(|(index, &(place, value))| {
            let (measured, all) = (area.clone(), points.clone());
            div()
                .id(("curve point", index))
                .absolute()
                .left(relative(place))
                .top(px(curve_height(value, HEIGHT)))
                .ml(px(-7.))
                .mt(px(-7.))
                .size(px(14.))
                .rounded_full()
                .bg(white())
                .border_2()
                .border_color(theme::accent())
                .cursor(CursorStyle::OpenHand)
                .on_drag(CurvePoint(index), |_, _, _, cx| cx.new(|_| Empty))
                .on_drag_move(cx.listener(
                    move |editor, event: &DragMoveEvent<CurvePoint>, _, cx| {
                        if event.drag(cx).0 != index {
                            return;
                        }
                        let area = measured.get();
                        let part = |v: Pixels, long: Pixels| f32::from(v) / f32::from(long).max(1.);
                        let mut curve = all.clone();
                        let (first, last) = (index == 0, index + 1 == curve.len());
                        let low = if first { 0. } else { curve[index - 1].0 + 0.02 };
                        let high = if last { 1. } else { curve[index + 1].0 - 0.02 };
                        let x = part(event.event.position.x - area.left(), area.size.width);
                        let x = if first {
                            0.
                        } else if last {
                            1.
                        } else {
                            x.clamp(low, high.max(low))
                        };
                        let y = part(event.event.position.y - area.top(), area.size.height)
                            .clamp(0., 1.);
                        curve[index] = (x, ((0.5 - y) * 6.4).exp2().clamp(0.12, 9.));
                        editor.adjust(false, cx, |project| {
                            project.set_speed(id, Speed { factor, curve })
                        });
                    },
                ))
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|editor, _, _, _| editor.keep()),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|editor, _, _, _| editor.keep()),
                )
        });
        let dots: Vec<_> = dots.collect();
        div()
            .child(
                div()
                    .relative()
                    .mt(px(4.))
                    .w_full()
                    .h(px(HEIGHT))
                    .rounded(px(8.))
                    .bg(theme::back())
                    .child(
                        canvas(
                            move |bounds, _, _| measure.set(bounds),
                            move |area, _, window, _| {
                                let middle = Bounds::new(
                                    area.origin + point(px(0.), px(HEIGHT / 2.)),
                                    size(area.size.width, px(1.)),
                                );
                                window.paint_quad(fill(middle, theme::line_strong()));
                                paint_curve(&drawn, area, 2.5, theme::accent(), window);
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(dots),
            )
            .child(
                div()
                    .mt(px(5.))
                    .flex()
                    .justify_between()
                    .text_size(px(11.))
                    .text_color(theme::text_faint())
                    .child("Start")
                    .child("The line in the middle is normal speed")
                    .child("End"),
            )
    }

    // ------------------------------------------------------------ colors and effects

    fn color_page(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let look = &item.look;
        let part =
            |label: &'static str, value: f32, set: fn(&mut Look, f32), cx: &mut Context<Self>| {
                self.plain(
                    label,
                    value,
                    (-1., 1.),
                    0.,
                    Unit::Percent,
                    cx,
                    move |item, value| set(&mut item.look, value),
                )
            };
        let filter = look.filter;
        let copied = look.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(line(
                "Filter",
                Button::new("filter", filter.map_or("None", Filter::name))
                    .icon("palette")
                    .small()
                    .normal()
                    .on_click(cx.listener(|editor, _, _, cx| {
                        editor.tool = Some(Tool::Filters);
                        cx.notify();
                    })),
            ))
            .when(filter.is_some(), |s| {
                s.child(self.plain(
                    "Strength of the filter",
                    look.filter_amount,
                    (0., 1.),
                    1.,
                    Unit::Percent,
                    cx,
                    |i, v| i.look.filter_amount = v,
                ))
            })
            .child(part("Brightness", look.exposure, |l, v| l.exposure = v, cx))
            .child(part("Contrast", look.contrast, |l, v| l.contrast = v, cx))
            .child(part(
                "Bright parts",
                look.highlights,
                |l, v| l.highlights = v,
                cx,
            ))
            .child(part("Dark parts", look.shadows, |l, v| l.shadows = v, cx))
            .child(part(
                "Saturation",
                look.saturation,
                |l, v| l.saturation = v,
                cx,
            ))
            .child(part("Vibrance", look.vibrance, |l, v| l.vibrance = v, cx))
            .child(part(
                "Warmth",
                look.temperature,
                |l, v| l.temperature = v,
                cx,
            ))
            .child(part("Tint", look.tint, |l, v| l.tint = v, cx))
            .child(self.plain(
                "Fade",
                look.fade,
                (0., 1.),
                0.,
                Unit::Percent,
                cx,
                |i, v| i.look.fade = v,
            ))
            .child(self.plain(
                "Sharpness",
                look.sharpness,
                (0., 1.),
                0.,
                Unit::Percent,
                cx,
                |i, v| i.look.sharpness = v,
            ))
            .child(
                div()
                    .mt(px(10.))
                    .flex()
                    .gap(px(8.))
                    .child(
                        Button::new("reset colors", "Reset")
                            .icon("arrow-counter-clockwise")
                            .small()
                            .normal()
                            .on_click(cx.listener(|editor, _, _, cx| {
                                editor.change_chosen(true, cx, |item| item.look = Look::default())
                            })),
                    )
                    .child(
                        Button::new("to all", "Use for all clips")
                            .icon("copy-simple")
                            .small()
                            .normal()
                            .on_click(cx.listener(move |editor, _, _, cx| {
                                let look = copied.clone();
                                editor.change(cx, |project| {
                                    for item in project.tracks.iter_mut().flat_map(|t| &mut t.items)
                                    {
                                        if matches!(
                                            item.content,
                                            Content::Video(_) | Content::Image(_)
                                        ) {
                                            item.look = look.clone();
                                        }
                                    }
                                });
                            })),
                    ),
            )
    }

    /// Settings that an effect has besides its strength.
    fn effect_settings(&self, effect: &Effect, own: Option<usize>, cx: &mut Context<Self>) -> Div {
        let settings = effect.kind.settings();
        let with = move |item: &mut Item, act: &dyn Fn(&mut Effect)| {
            let found = match (own, &mut item.content) {
                (Some(n), _) => item.effects.get_mut(n),
                (None, Content::Effect(effect)) => Some(effect),
                _ => None,
            };
            if let Some(effect) = found {
                act(effect);
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(self.animated(
                own.map_or(Prop::Amount, Prop::Effect),
                "Strength",
                (0., 1.),
                0.5,
                Unit::Percent,
                cx,
            ))
            .when(settings.rate, |s| {
                s.child(self.plain(
                    "Pace",
                    effect.rate,
                    (0.1, 4.),
                    1.,
                    Unit::Times,
                    cx,
                    move |item, value| with(item, &|e| e.rate = value),
                ))
            })
            .when(settings.color, |s| {
                s.child(
                    self.color("Color", effect.color, false, cx, move |item, color| {
                        with(item, &|e| e.color = color)
                    }),
                )
            })
            .when(settings.point, |s| {
                s.child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(theme::text_faint())
                        .child("Drag the cross in the picture to where it should happen."),
                )
            })
    }

    fn effect_page(&self, effect: &Effect, cx: &mut Context<Self>) -> Div {
        self.effect_settings(effect, None, cx)
    }

    fn own_effects_page(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let boxes = item.effects.iter().enumerate().map(|(index, effect)| {
            let me = cx.entity();
            div()
                .p(px(12.))
                .rounded(theme::PANEL_CORNER)
                .bg(theme::panel())
                .child(
                    div()
                        .h(px(28.))
                        .mb(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(effect.kind.name()),
                        )
                        .child(Switch::new(
                            ("effect on", index),
                            effect.on,
                            move |on, _, cx| {
                                me.update(cx, |editor, cx| {
                                    editor.change_chosen(true, cx, |item| {
                                        if let Some(effect) = item.effects.get_mut(index) {
                                            effect.on = on;
                                        }
                                    })
                                });
                            },
                        ))
                        .child(
                            Button::icon_only(("remove effect", index), "trash", "Remove")
                                .small()
                                .quiet()
                                .on_click(cx.listener(move |editor, _, _, cx| {
                                    editor.change_chosen(true, cx, |item| {
                                        if index < item.effects.len() {
                                            item.effects.remove(index);
                                        }
                                    });
                                })),
                        ),
                )
                .when(effect.on, |s| {
                    s.child(self.effect_settings(effect, Some(index), cx))
                })
        });
        let boxes: Vec<_> = boxes.collect();
        div().flex().flex_col().gap(px(10.)).children(boxes).child(
            Button::new("add effect", "Add an effect")
                .icon("plus")
                .normal()
                .wide()
                .on_click(cx.listener(|editor, _, _, cx| {
                    editor.tool = Some(Tool::Effects);
                    editor.shelf.on_clips();
                    cx.notify();
                })),
        )
    }

    fn motion_page(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let words = matches!(item.content, Content::Text(_));
        let part = |name: &'static str,
                    now: Option<Motion>,
                    kinds: &'static [MotionKind],
                    default: Time,
                    set: fn(&mut Item, Option<Motion>),
                    cx: &mut Context<Self>| {
            let length = now.map_or(default, |m| m.length);
            let all = std::iter::once(None)
                .chain(kinds.iter().copied().map(Some))
                .filter(|kind| words || !matches!(kind, Some(MotionKind::Type | MotionKind::Words)))
                .enumerate();
            let all = all.map(|(index, kind)| {
                chip(
                    (name, index),
                    kind.map_or("None", MotionKind::name),
                    now.map(|m| m.kind) == kind,
                )
                .on_click(cx.listener(move |editor, _, _, cx| {
                    editor.change_chosen(true, cx, |item| {
                        set(item, kind.map(|kind| Motion { kind, length }))
                    });
                    // Shows right away what it looks like.
                    if let Some(item) = editor.lead().filter(|_| kind.is_some()) {
                        let (start, end) = (item.start, item.end());
                        editor.seek(
                            if name == "Out" {
                                (end - length - SECOND / 3).max(start)
                            } else {
                                start
                            },
                            cx,
                        );
                        editor.set_playing(true, cx);
                    }
                }))
            });
            let all: Vec<_> = all.collect();
            let label = if name == "All the time" {
                "Duration of one round"
            } else {
                "Duration"
            };
            div()
                .child(heading(name).text_size(px(13.)).mt(px(6.)).mb(px(8.)))
                .child(chips(all))
                .when_some(now, |s, now| {
                    s.child(div().mt(px(6.)).child(self.number(
                        label,
                        length as f32 / 1e6,
                        (0.05, 3.),
                        default as f32 / 1e6,
                        Unit::Seconds,
                        cx,
                        move |editor, value, done, cx| {
                            editor.change_chosen(done, cx, |item| {
                                set(
                                    item,
                                    Some(Motion {
                                        length: (value * 1e6) as Time,
                                        ..now
                                    }),
                                )
                            });
                        },
                    )))
                })
                .pb(px(12.))
        };
        div()
            .child(part(
                "In",
                item.enter,
                &MotionKind::ENTER,
                SECOND * 2 / 5,
                |i, m| i.enter = m,
                cx,
            ))
            .child(part(
                "Out",
                item.leave,
                &MotionKind::ENTER,
                SECOND * 3 / 10,
                |i, m| i.leave = m,
                cx,
            ))
            .child(part(
                "All the time",
                item.always,
                &MotionKind::ALWAYS,
                SECOND,
                |i, m| i.always = m,
                cx,
            ))
    }

    // ------------------------------------------------------------ text, shapes, areas

    /// Changes the look of all chosen texts. Captions share one look, so all of them follow.
    fn style(&mut self, done: bool, cx: &mut Context<Self>, act: impl Fn(&mut TextStyle)) {
        let caption = self
            .lead()
            .is_some_and(|i| matches!(&i.content, Content::Text(t) if !t.words.is_empty()));
        let chosen = self.chosen.clone();
        self.adjust(done, cx, |project| {
            for item in project.tracks.iter_mut().flat_map(|t| &mut t.items) {
                let wanted = chosen.contains(&item.id);
                if let Content::Text(text) = &mut item.content
                    && (wanted || (caption && !text.words.is_empty()))
                {
                    act(&mut text.style);
                }
            }
        });
    }

    fn styled(
        &self,
        label: &'static str,
        value: f32,
        range: (f32, f32),
        rest: f32,
        unit: Unit,
        cx: &mut Context<Self>,
        set: impl Fn(&mut TextStyle, f32) + 'static,
    ) -> Div {
        self.number(
            label,
            value,
            range,
            rest,
            unit,
            cx,
            move |editor, value, done, cx| editor.style(done, cx, |style| set(style, value)),
        )
    }

    fn styled_color(
        &self,
        label: &'static str,
        color: Color,
        cx: &mut Context<Self>,
        set: impl Fn(&mut TextStyle, Color) + 'static,
    ) -> Div {
        let me = cx.entity();
        line(
            label,
            color_button(label, color, true, move |color, done, _, cx| {
                me.update(cx, |editor, cx| {
                    editor.style(done, cx, |style| set(style, color))
                });
            }),
        )
    }

    /// A part of a text style that can be off.
    fn styled_group(
        &self,
        name: &'static str,
        on: bool,
        content: Div,
        cx: &mut Context<Self>,
        set: impl Fn(&mut TextStyle, bool) + 'static,
    ) -> Div {
        let me = cx.entity();
        div()
            .border_t_1()
            .border_color(theme::line())
            .child(
                div()
                    .h(px(46.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name)
                    .child(Switch::new(
                        SharedString::from(format!("style {name}")),
                        on,
                        move |on, _, cx| {
                            me.update(cx, |editor, cx| {
                                editor.style(true, cx, |style| set(style, on))
                            });
                        },
                    )),
            )
            .when(on, |s| {
                s.child(content.pb(px(14.)).flex().flex_col().gap(px(6.)))
            })
    }

    fn text_page(&self, text: &Text, cx: &mut Context<Self>) -> Div {
        let style = &text.style;
        let me = cx.entity();
        let looks = titles::titles()
            .into_iter()
            .enumerate()
            .map(|(index, title)| {
                let image = self.samples.read(cx).get(Sample::Title(index));
                div()
                    .id(("look", index))
                    .w(px(88.))
                    .h(px(50.))
                    .flex_none()
                    .rounded(px(7.))
                    .bg(theme::control())
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.8))
                    .children(image.map(|image| pictures::paint(image, 0, px(7.))))
                    .tooltip(overlay::tip(title.name))
                    .on_click(cx.listener(move |editor, _, _, cx| {
                        // The size stays, so that a look never throws a layout over.
                        let style = titles::titles().swap_remove(index).style;
                        editor.style(true, cx, |now| {
                            *now = TextStyle {
                                size: now.size,
                                align: now.align,
                                width: now.width,
                                spoken: now.spoken,
                                ..style.clone()
                            }
                        });
                    }))
            });
        let looks: Vec<_> = looks.collect();
        let fonts = {
            let me = me.clone();
            font_button(
                style.font.clone(),
                self.fonts.clone(),
                move |font, _, cx| {
                    me.update(cx, |editor, cx| {
                        editor.style(true, cx, |style| font.clone_into(&mut style.font))
                    });
                },
            )
        };
        let weights = [300, 400, 600, 700, 900];
        let weight = {
            let me = me.clone();
            Select::new(
                "weight",
                ["Light", "Regular", "Semibold", "Bold", "Black"],
                weights.iter().position(|w| *w == style.weight),
                move |index, _, cx| {
                    me.update(cx, |editor, cx| {
                        editor.style(true, cx, |style| style.weight = weights[index])
                    });
                },
            )
            .width(118.)
        };
        let toggle = |name: &'static str,
                      picture: &'static str,
                      tip: &'static str,
                      on: bool,
                      act: fn(&mut TextStyle)| {
            Button::icon_only(name, picture, tip)
                .normal()
                .on(on)
                .on_click(cx.listener(move |editor, _, _, cx| editor.style(true, cx, act)))
        };
        let align = {
            let me = me.clone();
            let all = [Align::Left, Align::Center, Align::Right];
            Segments::new(
                "align",
                [
                    ("", Some("text-align-left")),
                    ("", Some("text-align-center")),
                    ("", Some("text-align-right")),
                ],
                all.iter().position(|a| *a == style.align).unwrap_or(1),
                move |index, _, cx| {
                    me.update(cx, |editor, cx| {
                        editor.style(true, cx, |style| style.align = all[index])
                    });
                },
            )
        };
        let letters = div()
            .child(fonts)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(weight)
                    .child(toggle(
                        "italic",
                        "text-italic",
                        "Italic",
                        style.italic,
                        |s| s.italic = !s.italic,
                    ))
                    .child(toggle(
                        "caps",
                        "text-aa",
                        "Capital letters",
                        style.caps,
                        |s| s.caps = !s.caps,
                    ))
                    .child(div().flex_1()),
            )
            .child(line("Alignment", align))
            .child(self.styled(
                "Size",
                style.size,
                (0.02, 0.4),
                0.09,
                Unit::Percent,
                cx,
                |s, v| s.size = v,
            ))
            .child(self.styled(
                "Space between letters",
                style.spacing,
                (-0.1, 1.),
                0.,
                Unit::Percent,
                cx,
                |s, v| s.spacing = v,
            ))
            .child(self.styled(
                "Space between lines",
                style.line,
                (0.7, 2.5),
                1.15,
                Unit::Percent,
                cx,
                |s, v| s.line = v,
            ))
            .child(self.styled(
                "Width before a line breaks",
                style.width,
                (0.1, 1.5),
                0.86,
                Unit::Percent,
                cx,
                |s, v| s.width = v,
            ));
        let (first, second) = match style.fill {
            Fill::Color(color) => (color, None),
            Fill::Gradient(a, b, angle) => (a, Some((b, angle))),
        };
        let fill = div()
            .child(self.styled_color(
                if second.is_some() {
                    "First color"
                } else {
                    "Color"
                },
                first,
                cx,
                |s, color| {
                    s.fill = match s.fill {
                        Fill::Color(_) => Fill::Color(color),
                        Fill::Gradient(_, b, angle) => Fill::Gradient(color, b, angle),
                    }
                },
            ))
            .child(line("Two colors", {
                let me = me.clone();
                Switch::new("gradient", second.is_some(), move |on, _, cx| {
                    me.update(cx, |editor, cx| {
                        editor.style(true, cx, |s| {
                            s.fill = match s.fill {
                                Fill::Color(a) if on => {
                                    Fill::Gradient(a, Color::hex(0xff5a1f), 90.)
                                }
                                Fill::Gradient(a, ..) if !on => Fill::Color(a),
                                same => same,
                            }
                        })
                    });
                })
            }))
            .when_some(second, |s, (color, angle)| {
                s.child(self.styled_color("Second color", color, cx, |s, color| {
                    if let Fill::Gradient(a, _, angle) = s.fill {
                        s.fill = Fill::Gradient(a, color, angle);
                    }
                }))
                .child(self.styled(
                    "Direction",
                    angle,
                    (0., 360.),
                    90.,
                    Unit::Degrees,
                    cx,
                    |s, v| {
                        if let Fill::Gradient(a, b, _) = s.fill {
                            s.fill = Fill::Gradient(a, b, v);
                        }
                    },
                ))
            });
        let outline = style.outline.unwrap_or(Outline {
            color: Color::BLACK,
            width: 0.07,
        });
        let shadow = style.shadow.unwrap_or_default();
        let glow = style.glow.unwrap_or(Glow {
            color: Color::hex(0xff2bd6),
            size: 0.4,
        });
        let plate = style.plate.unwrap_or(Plate {
            color: Color::rgba(0, 0, 0, 190),
            padding: 0.35,
            corner: 0.2,
        });
        let spoken = style.spoken.unwrap_or(Spoken {
            color: Color::hex(0xffd21f),
            plate: None,
            grow: 1.,
        });
        let caption = !text.words.is_empty();
        div()
            .child(boxed(self.text.clone()).min_h(px(64.)).items_start())
            .when(caption, |s| {
                s.child(
                    div()
                        .mt(px(8.))
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(theme::text_faint())
                        .child("All captions share the look below."),
                )
            })
            .child(
                div()
                    .id("looks")
                    .mt(px(12.))
                    .mb(px(14.))
                    .flex()
                    .gap(px(6.))
                    .overflow_x_scroll()
                    .children(looks),
            )
            .child(self.fold("Letters", letters, cx))
            .child(self.fold("Fill", fill, cx))
            .child(
                self.styled_group(
                    "Outline",
                    style.outline.is_some(),
                    div()
                        .child(self.styled_color(
                            "Color of the outline",
                            outline.color,
                            cx,
                            move |s, color| {
                                s.outline = Some(Outline {
                                    color,
                                    ..s.outline.unwrap_or(outline)
                                })
                            },
                        ))
                        .child(self.styled(
                            "Outline width",
                            outline.width,
                            (0.01, 0.3),
                            0.07,
                            Unit::Percent,
                            cx,
                            move |s, width| {
                                s.outline = Some(Outline {
                                    width,
                                    ..s.outline.unwrap_or(outline)
                                })
                            },
                        )),
                    cx,
                    move |s, on| s.outline = on.then_some(outline),
                ),
            )
            .child(
                self.styled_group(
                    "Shadow",
                    style.shadow.is_some(),
                    div()
                        .child(self.styled_color(
                            "Color of the shadow",
                            shadow.color,
                            cx,
                            move |s, color| {
                                s.shadow = Some(Shadow {
                                    color,
                                    ..s.shadow.unwrap_or(shadow)
                                })
                            },
                        ))
                        .child(self.styled(
                            "Softness",
                            shadow.blur,
                            (0., 0.8),
                            0.2,
                            Unit::Percent,
                            cx,
                            move |s, blur| {
                                s.shadow = Some(Shadow {
                                    blur,
                                    ..s.shadow.unwrap_or(shadow)
                                })
                            },
                        ))
                        .child(self.styled(
                            "Shadow to the side",
                            shadow.x,
                            (-0.3, 0.3),
                            0.,
                            Unit::Percent,
                            cx,
                            move |s, x| {
                                s.shadow = Some(Shadow {
                                    x,
                                    ..s.shadow.unwrap_or(shadow)
                                })
                            },
                        ))
                        .child(self.styled(
                            "Shadow below",
                            shadow.y,
                            (-0.3, 0.3),
                            0.05,
                            Unit::Percent,
                            cx,
                            move |s, y| {
                                s.shadow = Some(Shadow {
                                    y,
                                    ..s.shadow.unwrap_or(shadow)
                                })
                            },
                        )),
                    cx,
                    move |s, on| s.shadow = on.then_some(shadow),
                ),
            )
            .child(
                self.styled_group(
                    "Glow",
                    style.glow.is_some(),
                    div()
                        .child(self.styled_color(
                            "Color of the glow",
                            glow.color,
                            cx,
                            move |s, color| {
                                s.glow = Some(Glow {
                                    color,
                                    ..s.glow.unwrap_or(glow)
                                })
                            },
                        ))
                        .child(self.styled(
                            "Glow size",
                            glow.size,
                            (0.05, 1.2),
                            0.4,
                            Unit::Percent,
                            cx,
                            move |s, size| {
                                s.glow = Some(Glow {
                                    size,
                                    ..s.glow.unwrap_or(glow)
                                })
                            },
                        )),
                    cx,
                    move |s, on| s.glow = on.then_some(glow),
                ),
            )
            .child(
                self.styled_group(
                    "Box",
                    style.plate.is_some(),
                    div()
                        .child(self.styled_color(
                            "Color of the box",
                            plate.color,
                            cx,
                            move |s, color| {
                                s.plate = Some(Plate {
                                    color,
                                    ..s.plate.unwrap_or(plate)
                                })
                            },
                        ))
                        .child(self.styled(
                            "Space inside",
                            plate.padding,
                            (0., 1.2),
                            0.35,
                            Unit::Percent,
                            cx,
                            move |s, padding| {
                                s.plate = Some(Plate {
                                    padding,
                                    ..s.plate.unwrap_or(plate)
                                })
                            },
                        ))
                        .child(self.styled(
                            "Box corners",
                            plate.corner,
                            (0., 1.),
                            0.2,
                            Unit::Percent,
                            cx,
                            move |s, corner| {
                                s.plate = Some(Plate {
                                    corner,
                                    ..s.plate.unwrap_or(plate)
                                })
                            },
                        )),
                    cx,
                    move |s, on| s.plate = on.then_some(plate),
                ),
            )
            .when(caption, |s| {
                s.child(
                    self.styled_group(
                        "Spoken word",
                        style.spoken.is_some(),
                        div()
                            .child(self.styled_color(
                                "Color of the word",
                                spoken.color,
                                cx,
                                move |s, color| {
                                    s.spoken = Some(Spoken {
                                        color,
                                        ..s.spoken.unwrap_or(spoken)
                                    })
                                },
                            ))
                            .child(self.styled(
                                "Size of the word",
                                spoken.grow,
                                (0.8, 1.6),
                                1.,
                                Unit::Percent,
                                cx,
                                move |s, grow| {
                                    s.spoken = Some(Spoken {
                                        grow,
                                        ..s.spoken.unwrap_or(spoken)
                                    })
                                },
                            ))
                            .child(line("Box behind the word", {
                                let me = me.clone();
                                Switch::new("word box", spoken.plate.is_some(), move |on, _, cx| {
                                    me.update(cx, |editor, cx| {
                                        editor.style(true, cx, |s| {
                                            s.spoken = Some(Spoken {
                                                plate: on.then_some(Color::hex(0xffd21f)),
                                                ..s.spoken.unwrap_or(spoken)
                                            })
                                        })
                                    });
                                })
                            }))
                            .when_some(spoken.plate, |s, plate| {
                                s.child(self.styled_color(
                                    "Color behind the word",
                                    plate,
                                    cx,
                                    move |s, color| {
                                        s.spoken = Some(Spoken {
                                            plate: Some(color),
                                            ..s.spoken.unwrap_or(spoken)
                                        })
                                    },
                                ))
                            }),
                        cx,
                        move |s, on| s.spoken = on.then_some(spoken),
                    ),
                )
            })
    }

    fn shape_page(&self, shape: &Shape, cx: &mut Context<Self>) -> Div {
        fn with(item: &mut Item, act: impl FnOnce(&mut Shape)) {
            if let Content::Shape(shape) = &mut item.content {
                act(shape);
            }
        }
        let color = match shape.fill {
            Some(Fill::Color(color) | Fill::Gradient(color, ..)) => color,
            None => Color::WHITE,
        };
        let outline = shape.outline.unwrap_or(Outline {
            color: Color::BLACK,
            width: 0.05,
        });
        let shadow = shape.shadow.unwrap_or_default();
        let glow = shape.glow.unwrap_or(Glow {
            color: Color::hex(0xffd21f),
            size: 0.3,
        });
        div()
            .child(
                self.group(
                    "Fill",
                    Some(shape.fill.is_some()),
                    div().child(self.color("Color", color, true, cx, |item, color| {
                        with(item, |s| s.fill = Some(Fill::Color(color)))
                    })),
                    cx,
                    move |item, on| with(item, |s| s.fill = on.then_some(Fill::Color(color))),
                )
                .border_t_0(),
            )
            .child(
                self.group(
                    "Outline",
                    Some(shape.outline.is_some()),
                    div()
                        .child(self.color(
                            "Color of the outline",
                            outline.color,
                            true,
                            cx,
                            move |item, color| {
                                with(item, |s| {
                                    s.outline = Some(Outline {
                                        color,
                                        ..s.outline.unwrap_or(outline)
                                    })
                                })
                            },
                        ))
                        .child(self.plain(
                            "Outline width",
                            outline.width,
                            (0.01, 0.3),
                            0.05,
                            Unit::Percent,
                            cx,
                            move |item, width| {
                                with(item, |s| {
                                    s.outline = Some(Outline {
                                        width,
                                        ..s.outline.unwrap_or(outline)
                                    })
                                })
                            },
                        )),
                    cx,
                    move |item, on| with(item, |s| s.outline = on.then_some(outline)),
                ),
            )
            .child(
                self.group(
                    "Shadow",
                    Some(shape.shadow.is_some()),
                    div()
                        .child(self.color(
                            "Color of the shadow",
                            shadow.color,
                            true,
                            cx,
                            move |item, color| {
                                with(item, |s| {
                                    s.shadow = Some(Shadow {
                                        color,
                                        ..s.shadow.unwrap_or(shadow)
                                    })
                                })
                            },
                        ))
                        .child(self.plain(
                            "Softness",
                            shadow.blur,
                            (0., 0.8),
                            0.2,
                            Unit::Percent,
                            cx,
                            move |item, blur| {
                                with(item, |s| {
                                    s.shadow = Some(Shadow {
                                        blur,
                                        ..s.shadow.unwrap_or(shadow)
                                    })
                                })
                            },
                        )),
                    cx,
                    move |item, on| with(item, |s| s.shadow = on.then_some(shadow)),
                ),
            )
            .child(
                self.group(
                    "Glow",
                    Some(shape.glow.is_some()),
                    div()
                        .child(self.color(
                            "Color of the glow",
                            glow.color,
                            true,
                            cx,
                            move |item, color| {
                                with(item, |s| {
                                    s.glow = Some(Glow {
                                        color,
                                        ..s.glow.unwrap_or(glow)
                                    })
                                })
                            },
                        ))
                        .child(self.plain(
                            "Glow size",
                            glow.size,
                            (0.05, 1.),
                            0.3,
                            Unit::Percent,
                            cx,
                            move |item, size| {
                                with(item, |s| {
                                    s.glow = Some(Glow {
                                        size,
                                        ..s.glow.unwrap_or(glow)
                                    })
                                })
                            },
                        )),
                    cx,
                    move |item, on| with(item, |s| s.glow = on.then_some(glow)),
                ),
            )
    }

    fn area_page(&self, item: &Item, area: &Area, cx: &mut Context<Self>) -> Div {
        fn with(item: &mut Item, act: impl FnOnce(&mut Area)) {
            if let Content::Area(area) = &mut item.content {
                act(area);
            }
        }
        let kinds = [
            AreaKind::Blur,
            AreaKind::Pixelate,
            AreaKind::Spotlight,
            AreaKind::Magnify,
        ]
        .map(|kind| {
            let (picture, name) = tracks::area_look(kind);
            let _ = picture;
            chip(name, name, area.kind == kind).on_click(cx.listener(move |editor, _, _, cx| {
                editor.change_chosen(true, cx, |item| with(item, |a| a.kind = kind))
            }))
        });
        let _ = item;
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(chips(kinds.into_iter().collect()))
            .child(self.plain(
                "Strength",
                area.amount,
                (0., 1.),
                0.6,
                Unit::Percent,
                cx,
                |item, value| with(item, |a| a.amount = value),
            ))
            .child(self.switch("Round", area.round, cx, |item, on| {
                with(item, |a| a.round = on)
            }))
            .child(self.plain(
                "Width to height",
                area.aspect,
                (0.2, 6.),
                1.,
                Unit::Times,
                cx,
                |item, value| with(item, |a| a.aspect = value),
            ))
            .child(self.animated(Prop::Scale, "Size", (0.05, 4.), 1., Unit::Percent, cx))
            .child(self.animated(
                Prop::X,
                "Left and right",
                (-0.6, 0.6),
                0.,
                Unit::Percent,
                cx,
            ))
            .child(self.animated(Prop::Y, "Up and down", (-0.6, 0.6), 0., Unit::Percent, cx))
            .child(self.animated(
                Prop::Rotation,
                "Rotation",
                (-180., 180.),
                0.,
                Unit::Degrees,
                cx,
            ))
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(theme::text_faint())
                    .child("Set keys on the position to follow something that moves."),
            )
    }

    // ------------------------------------------------------------ transitions and the whole edit

    fn transition_page(&mut self, id: u64, cx: &mut Context<Self>) -> (Option<Div>, Div) {
        let Some(transition) = self.project.item(id).and_then(|i| i.transition) else {
            return (None, div());
        };
        let most = tracks::longest_transition(&self.project, id) as f32 / 1e6;
        let head = div()
            .h(px(50.))
            .px(px(18.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_b_1()
            .border_color(theme::line())
            .child(icon("arrows-left-right-bold", 16., theme::accent()))
            .child(heading("Transition"));
        let kinds = TransitionKind::ALL
            .iter()
            .enumerate()
            .map(|(index, &kind)| {
                chip(("kind", index), kind.name(), kind == transition.kind).on_click(
                    cx.listener(move |editor, _, _, cx| editor.add_transition(id, kind, cx)),
                )
            });
        let kinds: Vec<_> = kinds.collect();
        let page = div()
            .pt(px(14.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.number(
                "Duration",
                transition.length as f32 / 1e6,
                (0.1, most.max(0.2)),
                0.5,
                Unit::Seconds,
                cx,
                move |editor, value, done, cx| {
                    editor.adjust(done, cx, |project| {
                        if let Some(transition) =
                            project.item_mut(id).and_then(|i| i.transition.as_mut())
                        {
                            transition.length = (value * 1e6) as Time;
                        }
                    });
                },
            ))
            .child(chips(kinds))
            .child(
                Button::new("no transition", "Remove")
                    .icon("trash")
                    .danger()
                    .wide()
                    .on_click(cx.listener(|editor, _, _, cx| editor.remove_chosen(false, cx))),
            );
        (Some(head), page)
    }

    fn project_page(&mut self, cx: &mut Context<Self>) -> (Option<Div>, Div) {
        let project = self.project.clone();
        let head = div()
            .h(px(50.))
            .px(px(18.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_b_1()
            .border_color(theme::line())
            .child(icon("sliders-horizontal", 17., theme::text_muted()))
            .child(heading("Whole edit"));
        let me = cx.entity();
        let formats = bars::FORMATS
            .iter()
            .enumerate()
            .map(|(index, &(name, _, wanted))| {
                let on = (project.width, project.height) == wanted;
                let (w, h) = (wanted.0 as f32, wanted.1 as f32);
                let part = 26. / w.max(h);
                let color = if on {
                    theme::accent()
                } else {
                    theme::text_muted()
                };
                div()
                    .id(("format", index))
                    .w(px(88.))
                    .h(px(66.))
                    .rounded(px(8.))
                    .bg(theme::control())
                    .hover(|s| s.bg(theme::control_hover()))
                    .when(on, |s| s.border_1().border_color(theme::accent()))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(
                        div().h(px(26.)).flex().items_center().child(
                            div()
                                .w(px(w * part))
                                .h(px(h * part))
                                .rounded(px(3.))
                                .border_2()
                                .border_color(color),
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(color)
                            .child(name.split("  ").next().unwrap_or(name)),
                    )
                    .on_click(cx.listener(move |editor, _, _, cx| editor.set_format(wanted, cx)))
            });
        let formats: Vec<_> = formats.collect();
        let rates = [30, 60, 120];
        let rate = {
            let me = me.clone();
            Segments::new(
                "fps",
                rates.map(|r| (r.to_string(), None)),
                rates.iter().position(|r| *r == project.fps).unwrap_or(1),
                move |index, _, cx| {
                    me.update(cx, |editor, cx| {
                        editor.change(cx, |project| project.fps = rates[index])
                    });
                },
            )
        };
        let soft = matches!(project.background, Background::Blur(_));
        let kind = {
            let me = me.clone();
            Segments::new(
                "background",
                [("Color", None), ("Blurred clip", None)],
                usize::from(soft),
                move |index, _, cx| {
                    me.update(cx, |editor, cx| {
                        editor.change(cx, |project| {
                            project.background = if index == 1 {
                                Background::Blur(0.6)
                            } else {
                                Background::Color(Color::BLACK)
                            }
                        })
                    });
                },
            )
        };
        let background = match project.background {
            Background::Color(color) => line("Color behind everything", {
                let me = me.clone();
                color_button("behind", color, false, move |color, done, _, cx| {
                    me.update(cx, |editor, cx| {
                        editor.adjust(done, cx, |project| {
                            project.background = Background::Color(color)
                        })
                    });
                })
            }),
            Background::Blur(amount) => self.number(
                "How soft",
                amount,
                (0.1, 1.),
                0.6,
                Unit::Percent,
                cx,
                |editor, value, done, cx| {
                    editor.adjust(done, cx, |project| {
                        project.background = Background::Blur(value)
                    })
                },
            ),
        };
        let look = div()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_y(px(6.))
                    .children(formats),
            )
            .child(div().h(px(4.)))
            .child(line("Pictures a second", rate))
            .child(line("Background", kind))
            .child(background);
        let sound = div()
            .child(self.number(
                "Volume of everything",
                project.master.volume,
                (0., 2.),
                1.,
                Unit::Percent,
                cx,
                |editor, value, done, cx| {
                    editor.adjust(done, cx, |project| project.master.volume = value)
                },
            ))
            .child(self.duck(cx));
        let kills = self.kill_times().len();
        let quick = |name: &'static str,
                     label: &'static str,
                     picture: &'static str,
                     kinds: &'static [(EffectKind, Time, f32)]| {
            Button::new(name, label)
                .icon(picture)
                .normal()
                .wide()
                .off(kills == 0)
                .on_click(cx.listener(move |editor, _, _, cx| editor.stress_kills(kinds, cx)))
        };
        let actions = div()
            .child(quick(
                "zoom kills",
                "Zoom in on every kill",
                "magnifying-glass-plus",
                &[(EffectKind::Zoom, 500_000, 0.35)],
            ))
            .child(quick(
                "flash kills",
                "Flash on every kill",
                "lightning",
                &[(EffectKind::Flash, 180_000, 0.45)],
            ))
            .child(quick(
                "shake kills",
                "Shake on every kill",
                "pulse",
                &[(EffectKind::Shake, 320_000, 0.4)],
            ))
            .child(quick(
                "all kills",
                "All three",
                "fire",
                &[
                    (EffectKind::Zoom, 500_000, 0.35),
                    (EffectKind::Flash, 180_000, 0.4),
                    (EffectKind::Shake, 320_000, 0.35),
                ],
            ))
            .when(kills == 0, |s| {
                s.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::text_faint())
                        .child("None of the clips has marked kills."),
                )
            });
        let page = div()
            .pt(px(4.))
            .child(self.fold("Canvas", look, cx).border_t_0())
            .child(self.fold("Sound", sound, cx))
            .child(self.fold("Kills", actions, cx));
        (Some(head), page)
    }

    /// When kills happen on the timeline.
    fn kill_times(&self) -> Vec<Time> {
        let items = self
            .project
            .tracks
            .iter()
            .filter(|t| !t.hidden)
            .flat_map(|t| &t.items);
        let moments = items
            .filter(|i| matches!(i.content, Content::Video(_)))
            .flat_map(Item::moments);
        let mut times: Vec<Time> = moments
            .filter(|(_, label)| !label.is_empty() && !label.to_lowercase().contains("death"))
            .map(|m| m.0)
            .collect();
        times.sort_unstable();
        times.dedup();
        times
    }

    fn stress_kills(&mut self, kinds: &'static [(EffectKind, Time, f32)], cx: &mut Context<Self>) {
        let times = self.kill_times();
        let end = self.project.length();
        self.change(cx, |project| {
            for time in &times {
                for &(kind, length, amount) in kinds {
                    let mut effect = Effect::new(kind);
                    effect.amount = Value::fixed(amount);
                    let length = length.min(end - time);
                    if length > 0 {
                        project.add(
                            Item {
                                start: *time,
                                length,
                                content: Content::Effect(effect),
                                ..Default::default()
                            },
                            None,
                        );
                    }
                }
            }
        });
        overlay::note(
            "sparkle-fill",
            format!("Added effects at {}", format::count(times.len(), "kill")),
            cx,
        );
    }
}

/// A point of a speed curve that is being dragged.
struct CurvePoint(usize);

/// Normal speed lies in the middle, ten times slower and faster at the edges.
fn curve_height(speed: f32, height: f32) -> f32 {
    height * (0.5 - speed.max(0.05).log2() / 6.4).clamp(0.04, 0.96)
}

fn paint_curve(
    points: &[(f32, f32)],
    area: Bounds<Pixels>,
    width: f32,
    color: Hsla,
    window: &mut Window,
) {
    let (wide, tall) = (f32::from(area.size.width), f32::from(area.size.height));
    let mut path = PathBuilder::stroke(px(width));
    for (index, &(place, speed)) in points.iter().enumerate() {
        let at = area.origin + point(px(place * wide), px(curve_height(speed, tall)));
        if index == 0 {
            path.move_to(at)
        } else {
            path.line_to(at)
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn curve_card(
    index: usize,
    name: &'static str,
    points: &'static [(f32, f32)],
    on: bool,
) -> Stateful<Div> {
    let color = if on { theme::accent() } else { theme::text() };
    div()
        .id(("curve", index))
        .w(px(134.))
        .h(px(70.))
        .p(px(8.))
        .rounded(px(8.))
        .bg(theme::control())
        .hover(|s| s.bg(theme::control_hover()))
        .when(on, |s| s.border_1().border_color(theme::accent()))
        .cursor_pointer()
        .child(
            div().h(px(36.)).child(
                canvas(
                    |_, _, _| (),
                    move |area, _, window, _| paint_curve(points, area, 2., color, window),
                )
                .size_full(),
            ),
        )
        .child(
            div()
                .mt(px(2.))
                .text_size(px(11.))
                .text_color(theme::text_muted())
                .child(name),
        )
}
