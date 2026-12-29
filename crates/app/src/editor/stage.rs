//! The picture in the middle, where things can be moved, sized and turned directly.

use super::*;
use crate::controls::{Button, Slider, icon};
use crate::format;
use crate::overlay::{Entry, menu};

/// What is held on the canvas.
#[derive(Clone, Debug)]
pub enum Grip {
    /// The whole item. `half` is half of its size and `from` its place, in canvas sizes.
    Shift {
        id: u64,
        at: Point<Pixels>,
        from: (f32, f32),
        half: (f32, f32),
        moved: bool,
    },
    /// A corner. `reach` is how far the mouse was from the middle.
    Size {
        id: u64,
        middle: Point<Pixels>,
        reach: f32,
        from: f32,
    },
    /// A side, with the direction in which it points.
    Stretch {
        id: u64,
        middle: Point<Pixels>,
        way: (f32, f32),
        reach: f32,
        from: f32,
    },
    Turn {
        id: u64,
        middle: Point<Pixels>,
        angle: f32,
        from: f32,
    },
    /// The point that an effect is about.
    Point { id: u64, effect: Option<usize> },
}

type Corners4 = [[f32; 2]; 4];

fn inside(corners: &Corners4, x: f32, y: f32) -> bool {
    // On the same side of all four edges.
    let side = |n: usize| {
        let (a, b) = (corners[n], corners[(n + 1) % 4]);
        (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
    };
    let sides = [side(0), side(1), side(2), side(3)];
    sides.iter().all(|s| *s >= 0.) || sides.iter().all(|s| *s <= 0.)
}

fn distance(a: Point<Pixels>, b: Point<Pixels>) -> f32 {
    let (x, y) = (f32::from(a.x - b.x), f32::from(a.y - b.y));
    x.hypot(y)
}

fn angle(from: Point<Pixels>, to: Point<Pixels>) -> f32 {
    f32::from(to.y - from.y)
        .atan2(f32::from(to.x - from.x))
        .to_degrees()
}

impl Editor {
    /// Where an item was drawn last, if it is visible.
    fn corners(&self, id: u64) -> Option<Corners4> {
        let placed = self.engine.as_ref()?.placed();
        placed.into_iter().find(|p| p.0 == id).map(|p| p.1)
    }

    fn on_screen(&self, spot: [f32; 2]) -> Point<Pixels> {
        let canvas = self.canvas.get();
        canvas.origin + point(canvas.size.width * spot[0], canvas.size.height * spot[1])
    }

    /// Asks for pictures as large as the canvas, once it has stopped changing.
    fn sharpen(&mut self, wanted: (u32, u32), cx: &mut Context<Self>) {
        if self.wanted == wanted {
            return;
        }
        self.wanted = wanted;
        let timer = cx
            .background_executor()
            .timer(Duration::from_millis(if self.arrived { 160 } else { 0 }));
        cx.spawn(async move |editor, cx| {
            timer.await;
            let _ = editor.update(cx, |editor: &mut Self, _| {
                if editor.wanted == wanted && editor.size != wanted {
                    editor.size = wanted;
                    if let Some(engine) = &editor.engine {
                        engine.resize(wanted.0, wanted.1);
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn pull_stage(
        &mut self,
        grip: Grip,
        mouse: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let canvas = self.canvas.get();
        let (wide, tall) = (
            f32::from(canvas.size.width).max(1.),
            f32::from(canvas.size.height).max(1.),
        );
        let now = self.now();
        let free = window.modifiers().alt;
        self.guides = (None, None);
        // Changes start over from how things were, so nothing adds up along the way.
        let mut set = |editor: &mut Self, id: u64, act: &dyn Fn(&mut Item, Time)| {
            editor.retry(cx, |project| {
                if let Some(item) = project.item_mut(id) {
                    let time = (now - item.start).clamp(0, item.length);
                    act(item, time);
                }
            });
        };
        match grip {
            Grip::Shift {
                id,
                at,
                from,
                half,
                moved,
            } => {
                if !moved && distance(mouse, at) < 4. {
                    return;
                }
                self.drag = Some(Drag::Stage(Grip::Shift {
                    id,
                    at,
                    from,
                    half,
                    moved: true,
                }));
                let mut x = from.0 + f32::from(mouse.x - at.x) / wide;
                let mut y = from.1 + f32::from(mouse.y - at.y) / tall;
                // Holding shift keeps to one direction.
                if window.modifiers().shift {
                    if (x - from.0).abs() * wide > (y - from.1).abs() * tall {
                        y = from.1
                    } else {
                        x = from.0
                    }
                }
                let stick = |value: f32, half: f32, reach: f32| {
                    let spots = [(0., 0.5), (half - 0.5, 0.), (0.5 - half, 1.)];
                    let near = spots
                        .into_iter()
                        .min_by(|a, b| (a.0 - value).abs().total_cmp(&(b.0 - value).abs()));
                    near.filter(|spot| (spot.0 - value).abs() < reach && !free)
                };
                if let Some((to, line)) = stick(x, half.0, 7. / wide) {
                    (x, self.guides.0) = (to, Some(line));
                }
                if let Some((to, line)) = stick(y, half.1, 7. / tall) {
                    (y, self.guides.1) = (to, Some(line));
                }
                set(self, id, &|item, time| {
                    item.place.x.set(time, x);
                    item.place.y.set(time, y);
                });
            }
            Grip::Size {
                id,
                middle,
                reach,
                from,
            } => {
                let mut scale = from * distance(mouse, middle) / reach.max(1.);
                if (scale - 1.).abs() < 0.025 && !free {
                    scale = 1.;
                }
                set(self, id, &|item, time| {
                    item.place.scale.set(time, scale.clamp(0.02, 20.))
                });
            }
            Grip::Stretch {
                id,
                middle,
                way,
                reach,
                from,
            } => {
                let along =
                    f32::from(mouse.x - middle.x) * way.0 + f32::from(mouse.y - middle.y) * way.1;
                let stretch = (from * along / reach.max(1.)).clamp(0.05, 20.);
                set(self, id, &|item, _| item.place.stretch = stretch);
            }
            Grip::Turn {
                id,
                middle,
                angle: grabbed,
                from,
            } => {
                let mut to = from + angle(middle, mouse) - grabbed;
                to = (to + 180.).rem_euclid(360.) - 180.;
                let near = (to / 45.).round() * 45.;
                if (to - near).abs() < 3. && !free {
                    to = near;
                }
                set(self, id, &|item, time| item.place.rotation.set(time, to));
            }
            Grip::Point { id, effect } => {
                let x = (f32::from(mouse.x - canvas.left()) / wide - 0.5).clamp(-0.5, 0.5);
                let y = (f32::from(mouse.y - canvas.top()) / tall - 0.5).clamp(-0.5, 0.5);
                set(self, id, &|item, _| {
                    let found = match (effect, &mut item.content) {
                        (Some(n), _) => item.effects.get_mut(n),
                        (None, Content::Effect(effect)) => Some(effect),
                        _ => None,
                    };
                    if let Some(effect) = found {
                        (effect.x, effect.y) = (x, y);
                    }
                });
            }
        }
    }

    pub(super) fn stage_let_go(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    fn press_stage(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let canvas = self.canvas.get();
        let x = f32::from(event.position.x - canvas.left()) / f32::from(canvas.size.width).max(1.);
        let y = f32::from(event.position.y - canvas.top()) / f32::from(canvas.size.height).max(1.);
        let placed = self
            .engine
            .as_ref()
            .map(Preview::placed)
            .unwrap_or_default();
        let open = |id: u64| {
            self.project
                .track_of(id)
                .is_some_and(|n| !self.project.tracks[n].locked)
        };
        let found = placed
            .iter()
            .find(|(id, corners)| open(*id) && inside(corners, x, y));
        let Some((id, corners)) = found.cloned() else {
            return self.choose(Vec::new(), cx);
        };
        if self.lead().is_none_or(|item| item.id != id) || self.chosen.len() > 1 {
            let mut group = self.project.with_group(&[id]);
            if let Some(place) = group.iter().position(|&g| g == id) {
                group.swap(0, place);
            }
            self.choose(group, cx);
        }
        let Some(item) = self.project.item(id) else {
            return;
        };
        if event.click_count == 2 && matches!(item.content, Content::Text(_)) {
            self.tab = Tab::Main;
            let field = self.text.focus_handle(cx);
            window.focus(&field, cx);
            return self
                .text
                .update(cx, |field, cx| field.select_everything(cx));
        }
        if self.playing {
            self.set_playing(false, cx);
        }
        let time = self.now() - self.project.item(id).map_or(0, |i| i.start);
        let Some(item) = self.project.item(id) else {
            return;
        };
        let spread = |n: usize| {
            let values = corners.map(|c| c[n]);
            let (low, high) = values
                .iter()
                .fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
            (high - low) / 2.
        };
        let grip = Grip::Shift {
            id,
            at: event.position,
            from: (item.place.x.at(time), item.place.y.at(time)),
            half: (spread(0), spread(1)),
            moved: false,
        };
        self.drag = Some(Drag::Stage(grip));
        cx.notify();
    }

    fn stage_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.lead() else {
            return;
        };
        let film = matches!(item.content, Content::Video(_) | Content::Image(_));
        let me = cx.entity();
        let change = |label: &'static str, picture: &'static str, act: fn(&mut Item)| {
            let me = me.clone();
            Entry::new(label, move |_, cx| {
                me.update(cx, |e, cx| e.change_chosen(true, cx, act))
            })
            .icon(picture)
        };
        let mut entries = Vec::new();
        if film {
            entries.push(change("Show all of it", "arrows-in", |i| {
                (i.place.fit, i.place.scale) = (Fit::Inside, Value::fixed(1.))
            }));
            entries.push(change("Fill the canvas", "arrows-out", |i| {
                (i.place.fit, i.place.scale) = (Fit::Cover, Value::fixed(1.))
            }));
        }
        entries.push(change("Center", "align-center-horizontal", |i| {
            (i.place.x, i.place.y) = (Value::fixed(0.), Value::fixed(0.))
        }));
        entries.push(change("Straighten", "arrow-counter-clockwise", |i| {
            i.place.rotation = Value::fixed(0.)
        }));
        entries.push(change("Flip left and right", "flip-horizontal", |i| {
            i.place.flip_x = !i.place.flip_x
        }));
        entries.push(change("Flip up and down", "flip-vertical", |i| {
            i.place.flip_y = !i.place.flip_y
        }));
        entries.push(Entry::heading(""));
        let act =
            |label: &'static str, picture: &'static str, act: fn(&mut Self, &mut Context<Self>)| {
                let me = me.clone();
                Entry::new(label, move |_, cx| me.update(cx, |e, cx| act(e, cx))).icon(picture)
            };
        entries.push(act("Move to front", "stack-plus", |e, cx| {
            e.move_to_front(cx)
        }));
        entries
            .push(act("Duplicate", "copy-simple", |e, cx| e.duplicate_chosen(cx)).keys("Ctrl D"));
        entries.push(
            act("Delete", "trash", |e, cx| e.remove_chosen(false, cx))
                .keys("Del")
                .danger(),
        );
        menu(at, entries, window, cx);
    }

    /// The frame around the chosen item, with everything that can be held.
    fn handles(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut parts: Vec<AnyElement> = Vec::new();
        let canvas = self.canvas.get();
        let shown =
            |spot: [f32; 2]| point(canvas.size.width * spot[0], canvas.size.height * spot[1]);
        let now = self.now();
        let Some(item) = self.lead().filter(|i| i.contains(now)).cloned() else {
            return parts;
        };
        let id = item.id;
        let time = now - item.start;
        // Points of effects can be moved wherever the effect sits.
        let mut points: Vec<(Option<usize>, f32, f32)> = Vec::new();
        if let Content::Effect(effect) = &item.content
            && effect.kind.settings().point
        {
            points.push((None, effect.x, effect.y));
        }
        if self.tab == Tab::Effects {
            let own = item
                .effects
                .iter()
                .enumerate()
                .filter(|(_, e)| e.on && e.kind.settings().point);
            points.extend(own.map(|(n, e)| (Some(n), e.x, e.y)));
        }
        // While it appears, an item can be too small to hold.
        let large = |c: &Corners4| distance(shown(c[0]), shown(c[2])) > 14.;
        if let Some(corners) = self.corners(id).filter(|c| item.is_visual() && large(c)) {
            let spots = corners.map(shown);
            let locked = self
                .project
                .track_of(id)
                .is_none_or(|n| self.project.tracks[n].locked);
            let frame = canvas_lines(spots, theme::accent());
            parts.push(frame.into_any_element());
            let middle = [
                (corners[0][0] + corners[2][0]) / 2.,
                (corners[0][1] + corners[2][1]) / 2.,
            ];
            let center = self.on_screen(middle);
            if !locked {
                let handle = |name: &'static str, n: usize, at: Point<Pixels>, flat: bool| {
                    let (w, h) = if flat { (8., 8.) } else { (12., 12.) };
                    div()
                        .id((name, n))
                        .absolute()
                        .left(at.x - px(w / 2. + 3.))
                        .top(at.y - px(h / 2. + 3.))
                        .p(px(3.))
                        .child(
                            div()
                                .w(px(w))
                                .h(px(h))
                                .rounded_full()
                                .bg(white())
                                .border_2()
                                .border_color(theme::accent()),
                        )
                };
                // Which way a corner points on screen decides its cursor.
                for (n, spot) in spots.iter().enumerate() {
                    let from = item.place.scale.at(time);
                    let way = (f32::from(spot.x) - f32::from(shown(middle).x))
                        * (f32::from(spot.y) - f32::from(shown(middle).y));
                    let cursor = if way > 0. {
                        CursorStyle::ResizeUpLeftDownRight
                    } else {
                        CursorStyle::ResizeUpRightDownLeft
                    };
                    parts.push(
                        handle("corner", n, *spot, false)
                            .cursor(cursor)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |editor, event: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let reach = distance(event.position, center);
                                    editor.drag = Some(Drag::Stage(Grip::Size {
                                        id,
                                        middle: center,
                                        reach,
                                        from,
                                    }));
                                    cx.notify();
                                }),
                            )
                            .into_any_element(),
                    );
                }
                let halfway = |a: usize, b: usize| {
                    [
                        (corners[a][0] + corners[b][0]) / 2.,
                        (corners[a][1] + corners[b][1]) / 2.,
                    ]
                };
                if !matches!(item.content, Content::Text(_)) {
                    for (n, side) in [halfway(1, 2), halfway(3, 0)].into_iter().enumerate() {
                        let spot = self.on_screen(side);
                        let long = distance(spot, center).max(1.);
                        let way = (
                            f32::from(spot.x - center.x) / long,
                            f32::from(spot.y - center.y) / long,
                        );
                        let from = item.place.stretch;
                        parts.push(
                            handle("side", n, shown(side), true)
                                .cursor(CursorStyle::ResizeLeftRight)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |editor, _, _, cx| {
                                        cx.stop_propagation();
                                        editor.drag = Some(Drag::Stage(Grip::Stretch {
                                            id,
                                            middle: center,
                                            way,
                                            reach: long,
                                            from,
                                        }));
                                        cx.notify();
                                    }),
                                )
                                .into_any_element(),
                        );
                    }
                }
                // The knob for turning floats above the upper side, or below it at the edge.
                let above = shown(halfway(0, 1));
                let away = f32::from(above.y - shown(middle).y)
                    .atan2(f32::from(above.x - shown(middle).x));
                let mut spot = above + point(px(away.cos() * 26.), px(away.sin() * 26.));
                spot.x = spot
                    .x
                    .clamp(px(12.), (canvas.size.width - px(12.)).max(px(12.)));
                spot.y = spot
                    .y
                    .clamp(px(12.), (canvas.size.height - px(12.)).max(px(12.)));
                let from = item.place.rotation.at(time);
                parts.push(
                    div()
                        .id("turn")
                        .absolute()
                        .left(spot.x - px(11.))
                        .top(spot.y - px(11.))
                        .size(px(22.))
                        .rounded_full()
                        .bg(white())
                        .shadow(theme::shadow())
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor(CursorStyle::OpenHand)
                        .child(icon("arrow-clockwise-bold", 13., black()))
                        .tooltip(overlay::tip("Turn"))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |editor, event: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let grabbed = angle(center, event.position);
                                editor.drag = Some(Drag::Stage(Grip::Turn {
                                    id,
                                    middle: center,
                                    angle: grabbed,
                                    from,
                                }));
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                );
            }
        }
        for (effect, x, y) in points {
            let spot = shown([x + 0.5, y + 0.5]);
            parts.push(
                div()
                    .id(("point", effect.unwrap_or(usize::MAX)))
                    .absolute()
                    .left(spot.x - px(15.))
                    .top(spot.y - px(15.))
                    .size(px(30.))
                    .cursor(CursorStyle::OpenHand)
                    .child(icon("crosshair-bold", 30., theme::accent()))
                    .tooltip(overlay::tip("The effect is centered here"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |editor, _, _, cx| {
                            cx.stop_propagation();
                            editor.drag = Some(Drag::Stage(Grip::Point { id, effect }));
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            );
        }
        parts
    }

    pub(super) fn stage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (width, height) = self.stage_room(window);
        let around = if self.whole { 0. } else { 22. };
        let aspect = self.project.width.max(1) as f32 / self.project.height.max(1) as f32;
        let (room_w, room_h) = (
            (width - around * 2.).max(40.),
            (height - around * 2.).max(40.),
        );
        let wide = room_w.min(room_h * aspect).round();
        let tall = (wide / aspect).round();
        let (x, y) = (
            ((width - wide) / 2.).round(),
            ((height - tall) / 2.).round(),
        );
        let sharp = window.scale_factor() * prefs(cx).editor.preview_scale;
        // Never more than the canvas itself has.
        let most = (self.project.width as f32 / wide).max(1.);
        let pixels = |length: f32| ((length * sharp.min(most)).round() as u32).max(2);
        self.sharpen((pixels(wide), pixels(tall)), cx);
        let measure = self.canvas.clone();
        let empty = self.project.length() == 0;
        let handles = if self.playing || self.whole {
            Vec::new()
        } else {
            self.handles(cx)
        };
        let guide = |line: Option<f32>, upright: bool| {
            line.map(|at| {
                div().absolute().bg(theme::accent()).map(|s| {
                    if upright {
                        s.top_0()
                            .bottom_0()
                            .w(px(1.))
                            .left(px((at * wide - 0.5).clamp(0., wide - 1.)))
                    } else {
                        s.left_0()
                            .right_0()
                            .h(px(1.))
                            .top(px((at * tall - 0.5).clamp(0., tall - 1.)))
                    }
                })
            })
        };
        let film = self
            .screen
            .as_ref()
            .filter(|_| self.arrived)
            .map(|screen| crate::pictures::paint(screen.image.clone(), 0, px(0.)));
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(if self.whole { black() } else { theme::page() })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|editor, _, window, cx| {
                    window.focus(&editor.focus, cx);
                    editor.choose(Vec::new(), cx);
                }),
            )
            .child(
                div()
                    .id("canvas")
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(wide))
                    .h(px(tall))
                    .bg(black())
                    .when(!self.whole, |s| s.shadow(theme::shadow()))
                    .child(
                        canvas(move |bounds, _, _| measure.set(bounds), |_, _, _, _| ())
                            .absolute()
                            .size_full(),
                    )
                    .children(film)
                    .when(empty, |s| {
                        s.child(
                            crate::controls::nothing(
                                "film-strip-fill",
                                "Nothing here yet",
                                "Click a clip on the left, or drag files onto the timeline.",
                            )
                            .absolute(),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|editor, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            if editor.whole {
                                window.focus(&editor.focus, cx);
                                return editor.set_playing(!editor.playing, cx);
                            }
                            editor.press_stage(event, window, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|editor, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            editor.press_stage(event, window, cx);
                            editor.drag = None;
                            editor.stage_menu(event.position, window, cx);
                        }),
                    )
                    .children(guide(self.guides.0, true))
                    .children(guide(self.guides.1, false))
                    .children(handles),
            )
            .when(self.whole, |s| s.child(self.whole_controls(width, cx)))
    }

    /// Playback controls while the preview fills the window.
    fn whole_controls(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let (now, end) = (self.now(), self.project.length().max(1));
        let me = cx.entity();
        div()
            .absolute()
            .left(px((width - width.min(860.)) / 2.))
            .w(px(width.min(860.)))
            .bottom(px(24.))
            .px(px(16.))
            .h(px(52.))
            .flex()
            .items_center()
            .gap(px(14.))
            .rounded(px(14.))
            .bg(theme::glass())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::icon_only(
                    "play",
                    if self.playing {
                        "pause-fill"
                    } else {
                        "play-fill"
                    },
                    "Play or pause",
                )
                .quiet()
                .on_click(cx.listener(|editor, _, _, cx| editor.set_playing(!editor.playing, cx))),
            )
            .child(div().w(px(46.)).child(format::length((now / 1000) as u32)))
            .child(
                div().flex_1().child(
                    Slider::new(
                        "position",
                        now as f32 / end as f32,
                        0. ..=1.,
                        move |part, _, _, cx| {
                            me.update(cx, |editor, cx| {
                                editor.seek((f64::from(part) * end as f64) as Time, cx)
                            });
                        },
                    )
                    .accent(),
                ),
            )
            .child(
                div()
                    .w(px(46.))
                    .text_color(theme::text_muted())
                    .child(format::length((end / 1000) as u32)),
            )
            .child(
                Button::icon_only("leave", "corners-in", "Leave the large preview")
                    .quiet()
                    .on_click(cx.listener(|editor, _, _, cx| editor.toggle_whole(cx))),
            )
    }
}

fn canvas_lines(spots: [Point<Pixels>; 4], color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            let mut path = PathBuilder::stroke(px(1.6));
            path.move_to(area.origin + spots[0]);
            for spot in &spots[1..] {
                path.line_to(area.origin + *spot);
            }
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .size_full()
}
