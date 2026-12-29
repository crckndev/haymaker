//! Draws the player: one clip, large, with its sound tracks and trim handles below.

use crate::grid::Rect;
use crate::open_clip::heard;
use crate::root::{self, Root};
use crate::theme::{self, between, symbol};
use crate::{format, timeline};
use gpui::prelude::*;
use gpui::*;
use library::Clip;
use std::sync::Arc;
use std::time::Duration;

/// Heights below the video: title and buttons, kill numbers, each track, and the space left.
const TITLE: f32 = 66.;
const TICKS: f32 = 18.;
const TRACK: f32 = 26.;
const UNDER: f32 = 26.;
/// The column with the names of the tracks.
const NAMES: f32 = 64.;
/// Room beside the waveforms, so the outer halves of the handles react to the mouse too.
const GRIP: f32 = 12.;

pub struct Layout {
    pub video: Rect,
    /// Left side and width of everything below the video.
    pub column: (f32, f32),
}

pub fn layout(view: (f32, f32), clip: &Clip, fullscreen: bool) -> Layout {
    let aspect = clip.size.0.max(1) as f32 / clip.size.1.max(1) as f32;
    let fit = |area: Rect| {
        let w = area.w.min(area.h * aspect).max(1.);
        let h = w / aspect;
        Rect {
            x: area.x + ((area.w - w) / 2.).round(),
            y: area.y,
            w: w.round(),
            h: h.round(),
        }
    };
    if fullscreen {
        let mut video = fit(Rect {
            x: 0.,
            y: 0.,
            w: view.0,
            h: view.1,
        });
        video.y = ((view.1 - video.h) / 2.).round();
        return Layout {
            video,
            column: (0., view.0),
        };
    }
    let tracks = heard(clip).len().max(1) as f32;
    let area = Rect {
        x: theme::SIDEBAR,
        y: theme::TOP_BAR,
        w: view.0 - theme::SIDEBAR - theme::GUTTER,
        h: view.1 - theme::TOP_BAR - TITLE - TICKS - tracks * TRACK - UNDER,
    };
    let video = fit(area);
    // Tall videos would leave too little room for the buttons.
    let width = video.w.max(area.w.min(600.));
    let column = (area.x + ((area.w - width) / 2.).round(), width);
    Layout { video, column }
}

impl Root {
    pub fn player(
        &mut self,
        view: (f32, f32),
        growth: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let fullscreen = self.is_fullscreen(window);
        let open = self.open.as_ref()?;
        let place = layout(view, &open.clip, fullscreen);
        self.sharpen(in_pixels(place.video, window.scale_factor()), cx);
        let video = self.video(place.video, growth, fullscreen, cx)?;
        if fullscreen {
            return Some(div().absolute().size_full().bg(black()).child(video));
        }
        let top = place.video.y + place.video.h;
        let below = div()
            .absolute()
            .left(px(place.column.0))
            .top(px(top))
            .w(px(place.column.1))
            .opacity((growth * 2. - 1.).max(0.))
            .child(self.title(cx)?)
            .child(self.timeline(place.column.1, cx)?);
        Some(div().absolute().size_full().child(below).child(video))
    }

    /// Has the engine make pictures of exactly the size they are shown at, once that settles.
    fn sharpen(&mut self, wanted: (u32, u32), cx: &mut Context<Self>) {
        let Some(open) = self.open.as_mut().filter(|open| open.wanted != wanted) else {
            return;
        };
        open.wanted = wanted;
        let timer = cx.background_executor().timer(Duration::from_millis(150));
        cx.spawn(async move |root, cx| {
            timer.await;
            let _ = root.update(cx, |root, _| {
                if let Some(open) = root.open.as_mut()
                    && open.wanted == wanted
                    && open.size != wanted
                {
                    open.size = wanted;
                    open.engine.resize(wanted.0, wanted.1);
                }
            });
        })
        .detach();
    }

    fn video(
        &mut self,
        place: Rect,
        growth: f32,
        fullscreen: bool,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let open = self.open.as_ref()?;
        let from = open.from.unwrap_or(place);
        let area = Rect {
            x: between(from.x, place.x, growth),
            y: between(from.y, place.y, growth),
            w: between(from.w, place.w, growth),
            h: between(from.h, place.h, growth),
        };
        let corner = if fullscreen {
            px(0.)
        } else {
            theme::CLIP_CORNER
        };
        let appeared = open
            .arrived
            .map_or(0., |since| theme::progress(since, theme::FADE));
        let paused = !open.playing && open.arrived.is_some() && !open.closing;
        let sign = if paused && !open.resume && open.drag.is_none() {
            theme::progress(open.paused_since, theme::FADE)
        } else {
            0.
        };
        self.moving |= appeared > 0. && appeared < 1. || sign > 0. && sign < 1.;
        // On the way back, the video gives way to the library's picture.
        let opacity = if open.closing {
            (growth * 2.).min(1.)
        } else {
            appeared
        };
        let picture = |image: Arc<RenderImage>, frame: usize| {
            canvas(
                |_, _, _| (),
                move |area, _, window, _| {
                    let corners = Corners::all(corner);
                    let _ = window.paint_image(area, area, corners, image, frame, false);
                },
            )
            .absolute()
            .size_full()
        };
        let cover = open.cover.as_ref().filter(|_| opacity < 1.);
        let cover = cover.map(|(p, frame)| picture(p.image.clone(), *frame));
        let sign = (sign > 0.).then(|| {
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .opacity(sign)
                .child(
                    div()
                        .size(px(60.))
                        .rounded_full()
                        .bg(theme::shade())
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(self.symbols)
                        .text_size(px(22.))
                        .text_color(white())
                        .child(symbol::PLAY),
                )
        });
        Some(
            div()
                .id("video")
                .role(Role::Button)
                .aria_label(if open.playing { "Pause" } else { "Play" })
                .absolute()
                .left(px(area.x))
                .top(px(area.y))
                .w(px(area.w))
                .h(px(area.h))
                .rounded(corner)
                .when(open.from.is_none(), |s| s.opacity(growth))
                .when(!fullscreen && cover.is_none(), |s| s.bg(theme::empty()))
                .children(cover)
                .child(
                    div()
                        .absolute()
                        .size_full()
                        .opacity(opacity)
                        .child(picture(open.video.clone(), 0)),
                )
                .children(sign)
                .on_click(cx.listener(|root, event: &ClickEvent, window, cx| {
                    // The second click of a double-click in the library lands here.
                    let fresh = Duration::from_millis(500);
                    if root
                        .open
                        .as_ref()
                        .is_some_and(|open| open.since.elapsed() < fresh)
                    {
                        return;
                    }
                    window.focus(&root.focus, cx);
                    root.toggle_play(cx);
                    if event.click_count() == 2 {
                        root.toggle_fullscreen(window, cx);
                    }
                })),
        )
    }

    fn title(&self, cx: &mut Context<Self>) -> Option<Div> {
        let open = self.open.as_ref()?;
        let id = open.clip.id;
        let button = |label: &'static str, strong: bool| {
            let (back, over, text) = if strong {
                (theme::text(), white(), theme::window())
            } else {
                (theme::control(), theme::control_hover(), theme::text())
            };
            div()
                .id(label)
                .role(Role::Button)
                .aria_label(label)
                .tab_index(4)
                .flex_none()
                .px(px(12.))
                .py(px(7.))
                .rounded(theme::BUTTON_CORNER)
                .bg(back)
                .text_color(text)
                .when(strong, |s| s.font_weight(FontWeight::MEDIUM))
                .hover(move |s| s.bg(over))
                .focus_visible(|s| s.shadow(ring()))
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(|root, _, _, cx| root.show_note("Not built yet", None, cx)))
        };
        let sign = |name: &'static str, glyph: &'static str, bright: bool| {
            div()
                .id(name)
                .role(Role::Button)
                .aria_label(name)
                .tooltip(self.tip(name))
                .tab_index(4)
                .flex_none()
                .size(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme::BUTTON_CORNER)
                .font_family(self.symbols)
                .text_size(px(15.))
                .text_color(if bright {
                    theme::text()
                } else {
                    theme::text_muted()
                })
                .hover(|s| s.bg(theme::control()).text_color(theme::text()))
                .focus_visible(|s| s.shadow(ring()))
                .cursor_pointer()
                .child(glyph)
        };
        let star = if open.clip.favorite {
            sign("Remove from favorites", symbol::STAR_FILLED, true)
        } else {
            sign("Add to favorites", symbol::STAR, false)
        };
        Some(
            div()
                .h(px(TITLE))
                .pt(px(2.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_none()
                        .mr(px(2.))
                        .text_size(px(17.))
                        .line_height(px(24.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(open.clip.title.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_color(theme::text_muted())
                        .child(open.about.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .font_features(theme::steady_digits())
                        .text_color(theme::text_muted())
                        .child(format::length(open.clip.kept_ms())),
                )
                .child(div().flex_1())
                .child(
                    star.on_click(cx.listener(move |root, _, _, cx| root.toggle_favorite(id, cx))),
                )
                .child(sign("More", symbol::MORE, false).on_click(cx.listener(
                    move |root, event: &ClickEvent, _, cx| root.show_menu(id, event.position(), cx),
                )))
                .child(button("Vertical", false))
                .child(button("Export", false))
                .child(button("Copy for Discord", true)),
        )
    }

    fn timeline(&self, width: f32, cx: &mut Context<Self>) -> Option<Div> {
        let open = self.open.as_ref()?;
        let clip = &open.clip;
        let length = clip.length_ms.max(1) as f32;
        let wide = width - NAMES;
        let x = move |ms: u32| ms as f32 / length * wide;
        let tracks = heard(clip);
        let height = tracks.len().max(1) as f32 * TRACK;
        let (from, to) = clip.kept();
        let position = open.position();

        let passed = div()
            .h(px(TICKS))
            .text_size(px(12.))
            .line_height(px(14.))
            .font_features(theme::steady_digits())
            .text_color(theme::text_muted())
            .child(format::position(position.saturating_sub(from)));
        let names = tracks.iter().enumerate().map(|(index, track)| {
            div()
                .id(("track", index))
                .role(Role::Button)
                .aria_label(track.name.clone())
                .aria_toggled(if track.muted {
                    Toggled::False
                } else {
                    Toggled::True
                })
                .tab_index(3)
                .h(px(TRACK))
                .flex()
                .items_center()
                .text_color(theme::text())
                .when(track.muted, |s| {
                    s.text_color(theme::text_faint()).line_through()
                })
                .focus_visible(|s| s.underline())
                .cursor_pointer()
                .child(div().truncate().child(track.name.clone()))
                .on_click(cx.listener(move |root, _, _, cx| root.toggle_track(index, cx)))
        });
        let names = div()
            .flex_none()
            .w(px(NAMES))
            .pr(px(8.))
            .child(passed)
            .children(names);

        let ticks = clip.markers.iter().enumerate().map(|(index, marker)| {
            let at = marker.at_ms;
            let inside = (from..=to).contains(&at);
            let name = format!("{}, {}", marker.label, format::length(at));
            div()
                .id(("tick", index))
                .role(Role::Button)
                .aria_label(name.clone())
                .tooltip(self.tip(name))
                .absolute()
                .left(px(x(at) - 10.))
                .w(px(20.))
                .h(px(TICKS))
                .flex()
                .justify_center()
                .text_size(px(11.))
                .line_height(px(14.))
                .text_color(if inside {
                    theme::text_muted()
                } else {
                    theme::wave_cut()
                })
                .hover(|s| s.text_color(theme::text()))
                .cursor_pointer()
                .child((index + 1).to_string())
                .on_click(cx.listener(move |root, _, _, cx| {
                    if let Some(open) = &mut root.open {
                        // A moment before it happens.
                        open.go(at.saturating_sub(1200));
                        cx.notify();
                    }
                }))
        });

        let rows = tracks
            .iter()
            .map(|t| (t.stream as usize, t.muted))
            .collect();
        let waves = open.waves.clone();
        let look = timeline::Look {
            rows,
            kept: (x(from), x(to)),
            position: x(position.clamp(from, to)),
        };
        let bars = canvas(
            |_, _, _| (),
            move |area, _, window, _| timeline::paint(area, &waves, &look, window),
        )
        .absolute()
        .left(px(GRIP))
        .w(px(wide))
        .h_full();
        let handle = |index: usize, at: u32, name: &'static str| {
            let by = move |root: &mut Root, ms: i64, cx: &mut Context<Root>| {
                root.nudge(index == 0, ms, cx);
            };
            div()
                .id(name)
                .role(Role::Slider)
                .aria_label(name)
                .aria_numeric_value(f64::from(at) / 1000.)
                .aria_min_numeric_value(0.)
                .aria_max_numeric_value(f64::from(clip.length_ms) / 1000.)
                .track_focus(&open.handles[index])
                .absolute()
                .left(px(GRIP + x(at) - 5.))
                .top_0()
                .w(px(10.))
                .h_full()
                .rounded(px(5.))
                .bg(theme::text())
                .focus_visible(|s| s.shadow(ring()))
                .cursor(CursorStyle::ResizeLeftRight)
                .on_action(cx.listener(move |root, _: &root::Left, _, cx| by(root, -1000, cx)))
                .on_action(cx.listener(move |root, _: &root::Right, _, cx| by(root, 1000, cx)))
        };
        let area = div()
            .id("waves")
            .relative()
            .mx(px(-GRIP))
            .h(px(height))
            .child(bars)
            .child(handle(0, from, "Trim start"))
            .child(handle(1, to, "Trim end"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.start_drag(event.position, window, cx);
                }),
            )
            // A tap can be over before the next frame starts to follow the mouse.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|root, _, _, cx| root.end_drag(cx)),
            );
        Some(
            div()
                .flex()
                .child(names)
                .child(
                    div()
                        .flex_1()
                        .child(div().relative().h(px(TICKS)).children(ticks))
                        .child(area),
                )
                .children(open.drag.map(|_| follow_mouse(cx.entity()))),
        )
    }

    /// The time under a point of the window.
    pub fn time_at(&self, at: Point<Pixels>, window: &Window) -> Option<u32> {
        let size = window.viewport_size();
        let view = (f32::from(size.width), f32::from(size.height));
        let clip = &self.open.as_ref()?.clip;
        let (left, width) = layout(view, clip, false).column;
        let across = (f32::from(at.x) - left - NAMES) / (width - NAMES);
        Some((across.clamp(0., 1.) * clip.length_ms as f32).round() as u32)
    }
}

/// Follows the mouse during a drag, also outside of the timeline.
fn follow_mouse(root: Entity<Root>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let moved = root.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    moved.update(cx, |root, cx| root.drag_to(event.position, window, cx));
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    root.update(cx, |root, cx| root.end_drag(cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// Drawn around whatever the keyboard is on.
fn ring() -> Vec<BoxShadow> {
    let part = |color, spread| BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(spread),
        inset: false,
    };
    vec![part(theme::text(), 4.), part(theme::window(), 2.)]
}

pub fn in_pixels(place: Rect, scale: f32) -> (u32, u32) {
    let pixels = |length: f32| (length * scale).round().max(1.) as u32;
    (pixels(place.w), pixels(place.h))
}
