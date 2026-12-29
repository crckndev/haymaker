//! The bar at the top, the tools above the timeline, and the list of shortcuts.

use super::*;
use crate::controls::{Button, Select, Slider, heading, icon, keycap};
use crate::exports;
use crate::overlay::{Entry, menu_below};
use crate::theme::steady_digits;

/// Canvas formats: name, icon, size.
pub const FORMATS: [(&str, &str, (u32, u32)); 6] = [
    ("16:9  Wide", "monitor", (1920, 1080)),
    ("9:16  Phone", "device-mobile", (1080, 1920)),
    ("1:1  Square", "square", (1080, 1080)),
    ("4:5  Feed", "image-square", (1080, 1350)),
    ("21:9  Cinema", "film-slate", (2520, 1080)),
    ("4:3  Classic", "desktop", (1440, 1080)),
];

impl Editor {
    pub(super) fn set_format(&mut self, (width, height): (u32, u32), cx: &mut Context<Self>) {
        self.change(cx, |project| {
            // On a canvas of another shape, a soft background looks better than black bars.
            let turned = (height > width) != (project.height > project.width);
            (project.width, project.height) = (width, height);
            if turned && height > width && project.background == Background::Color(Color::BLACK) {
                project.background = Background::Blur(0.6);
            }
        });
    }

    pub(super) fn top_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let size = (self.project.width, self.project.height);
        let format = FORMATS.iter().position(|f| f.2 == size);
        let me = cx.entity();
        let formats = Button::new(
            "format",
            format.map_or_else(
                || format!("{}×{}", size.0, size.1),
                |n| FORMATS[n].0.to_owned(),
            ),
        )
        .icon(format.map_or("frame-corners", |n| FORMATS[n].1))
        .after("caret-down-bold")
        .tip("Shape of the picture");
        let place = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let (measure, spot) = (place.clone(), place);
        let formats = formats.on_click(move |_, window, cx| {
            let entries = FORMATS.iter().map(|&(name, picture, wanted)| {
                let me = me.clone();
                Entry::new(name, move |_, cx| {
                    me.update(cx, |e, cx| e.set_format(wanted, cx))
                })
                .icon(picture)
                .checked(wanted == size)
            });
            menu_below(spot.get(), entries.collect(), window, cx);
        });
        let qualities = [1., 0.5, 0.25];
        let quality = qualities
            .iter()
            .position(|q| (q - prefs(cx).editor.preview_scale).abs() < 0.01);
        let steps = (self.past.len(), self.future.len());
        let state = if self.saved {
            ("check-circle", "Saved")
        } else {
            ("arrows-clockwise", "Saving…")
        };
        let line = || {
            div()
                .w(px(1.))
                .h(px(22.))
                .mx(px(6.))
                .bg(theme::line_strong())
        };
        // The empty parts of the bar move the window.
        let drag = || div().h_full().window_control_area(WindowControlArea::Drag);
        div()
            .size_full()
            .flex()
            .items_center()
            .child(drag().w(px(10.)))
            .gap(px(6.))
            .child(
                Button::icon_only("exit", "arrow-left", "Leave the editor")
                    .quiet()
                    .on_click(|_, window, cx| shell::go_back(window, cx)),
            )
            .child(
                div()
                    .id("name")
                    .w(px(230.))
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(theme::CONTROL_CORNER)
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(|s| s.bg(theme::panel()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.name.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(12.))
                    .text_color(theme::text_faint())
                    .child(icon(state.0, 14., theme::text_faint()))
                    .child(state.1),
            )
            .child(drag().flex_1())
            .child(
                Button::icon_only("undo", "arrow-u-up-left", "Undo (Ctrl Z)")
                    .quiet()
                    .off(steps.0 == 0)
                    .on_click(cx.listener(|e, _, _, cx| e.undo(cx))),
            )
            .child(
                Button::icon_only("redo", "arrow-u-up-right", "Redo (Ctrl Y)")
                    .quiet()
                    .off(steps.1 == 0)
                    .on_click(cx.listener(|e, _, _, cx| e.redo(cx))),
            )
            .child(line())
            .child(
                div()
                    .relative()
                    .child(
                        canvas(move |bounds, _, _| measure.set(bounds), |_, _, _, _| ())
                            .absolute()
                            .size_full(),
                    )
                    .child(formats),
            )
            .child(
                Select::new(
                    "quality",
                    ["Full preview", "Half preview", "Quarter preview"],
                    quality,
                    move |index, window, cx| {
                        crate::store::set_prefs(cx, |all| {
                            all.editor.preview_scale = qualities[index]
                        });
                        window.refresh();
                    },
                )
                .width(136.),
            )
            .child(
                Button::icon_only("shortcuts", "keyboard", "Shortcuts (?)")
                    .quiet()
                    .on_click(cx.listener(|e, _, window, cx| e.show_shortcuts(window, cx))),
            )
            .child(exports::button(cx).quiet())
            .child(line())
            .child(
                Button::new("export", "Export")
                    .icon("export-bold")
                    .main()
                    .off(self.project.length() == 0)
                    .on_click(cx.listener(|e, _, window, cx| e.export(window, cx))),
            )
            .child(div().w(px(6.)))
            .child(shell::window_buttons(self.symbols, window))
    }

    pub(super) fn toggle_loop(&mut self, cx: &mut Context<Self>) {
        self.repeat = !self.repeat;
        self.set_loop();
        cx.notify();
    }

    pub(super) fn clock(&mut self, _: &mut Window, _: &mut Context<Self>) -> Div {
        let fps = self.project.fps;
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .font_features(steady_digits())
            .text_size(px(13.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tracks::clock_text(self.now(), fps)),
            )
            .child(div().text_color(theme::text_faint()).child(format!(
                "/ {}",
                tracks::clock_text(self.project.length(), fps)
            )))
    }

    pub(super) fn toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let chosen = !self.chosen.is_empty() || self.cut.is_some();
        let snapping = prefs(cx).editor.snapping;
        let tool = |name: &'static str,
                    picture: &'static str,
                    tip: &'static str,
                    act: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            Button::icon_only(name, picture, tip)
                .quiet()
                .on_click(cx.listener(move |e, _, window, cx| act(e, window, cx)))
        };
        let line = || {
            div()
                .w(px(1.))
                .h(px(20.))
                .mx(px(5.))
                .bg(theme::line_strong())
        };
        let left = div()
            .absolute()
            .left(px(10.))
            .h_full()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(tool(
                "split",
                "scissors",
                "Split at the playhead (S)",
                |e, _, cx| e.split(false, cx),
            ))
            .child(tool(
                "before",
                "align-left",
                "Cut off everything before the playhead (Q)",
                |e, _, cx| e.trim_to_playhead(true, cx),
            ))
            .child(tool(
                "after",
                "align-right",
                "Cut off everything after the playhead (W)",
                |e, _, cx| e.trim_to_playhead(false, cx),
            ))
            .child(line())
            .child(
                tool("copy", "copy-simple", "Duplicate (Ctrl D)", |e, _, cx| {
                    e.duplicate_chosen(cx)
                })
                .off(self.chosen.is_empty()),
            )
            .child(
                tool("delete", "trash", "Delete (Del)", |e, _, cx| {
                    e.remove_chosen(false, cx)
                })
                .off(!chosen),
            )
            .child(
                tool(
                    "close gap",
                    "arrows-in",
                    "Delete and close the gap (Shift Del)",
                    |e, _, cx| e.remove_chosen(true, cx),
                )
                .off(!chosen),
            )
            .child(line())
            .child(tool(
                "mark",
                "bookmark-simple",
                "Mark this moment (M)",
                |e, _, cx| e.add_marker(cx),
            ))
            .child(
                tool("hold", "snowflake", "Hold this picture", |e, _, cx| {
                    e.hold_picture(cx)
                })
                .off(self.chosen.is_empty()),
            );
        let width = f32::from(window.viewport_size().width);
        let play = if self.playing {
            "pause-fill"
        } else {
            "play-fill"
        };
        let rate = (self.playing && self.rate != 1.)
            .then(|| format!("{}×", tracks::trim_zeros(self.rate)));
        let middle = div()
            .absolute()
            .left(px(width / 2. - 118.))
            .h_full()
            .flex()
            .items_center()
            .gap(px(3.))
            .child(tool("start", "skip-back", "Start (Home)", |e, _, cx| {
                e.jump(Time::MIN / 4, cx)
            }))
            .child(tool(
                "back",
                "caret-left-bold",
                "One picture back (←)",
                |e, _, cx| e.step(-1, cx),
            ))
            .child(
                div()
                    .id("play")
                    .size(px(38.))
                    .rounded_full()
                    .bg(theme::text())
                    .hover(|s| s.bg(white()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon(play, 17., black()))
                    .tooltip(overlay::tip("Play or pause (Space)"))
                    .on_click(cx.listener(|e, _, _, cx| e.set_playing(!e.playing, cx))),
            )
            .child(tool(
                "on",
                "caret-right-bold",
                "One picture on (→)",
                |e, _, cx| e.step(1, cx),
            ))
            .child(tool("end", "skip-forward", "End (End)", |e, _, cx| {
                e.jump(Time::MAX / 4, cx)
            }))
            .child(
                tool("repeat", "repeat", "Repeat (R)", |e, _, cx| {
                    e.toggle_loop(cx)
                })
                .on(self.repeat),
            )
            .children(rate.map(|rate| {
                div()
                    .ml(px(4.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::accent())
                    .child(rate)
            }));
        let (sound, zoomed) = (cx.entity(), cx.entity());
        let speaker = if self.muted || self.volume == 0. {
            "speaker-slash"
        } else {
            "speaker-high"
        };
        // Zooming feels even when each step multiplies.
        let level = (self.zoom / 2.).ln() / 900f32.ln();
        let right = div()
            .absolute()
            .right(px(12.))
            .h_full()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(tool(
                "speaker",
                speaker,
                "Sound of the preview",
                |e, _, cx| e.toggle_sound(cx),
            ))
            .child(div().w(px(76.)).mr(px(4.)).child(Slider::new(
                "volume",
                if self.muted { 0. } else { self.volume },
                0. ..=1.,
                move |value, _, _, cx| {
                    sound.update(cx, |e, cx| e.set_volume(value, cx));
                },
            )))
            .child(tool(
                "whole",
                "corners-out",
                "Large preview (F)",
                |e, _, cx| e.toggle_whole(cx),
            ))
            .child(line())
            .child(
                tool(
                    "snap",
                    "magnet",
                    "Snapping (N), Alt turns it off for a moment",
                    |_, _, cx| {
                        crate::store::set_prefs(cx, |all| {
                            all.editor.snapping = !all.editor.snapping
                        });
                        cx.notify();
                    },
                )
                .on(snapping),
            )
            .child(tool(
                "out",
                "magnifying-glass-minus",
                "Zoom out (−)",
                |e, _, cx| e.zoom_by(1. / 1.35, None, cx),
            ))
            .child(div().w(px(110.)).child(Slider::new(
                "zoom",
                level.clamp(0., 1.),
                0. ..=1.,
                move |value, _, _, cx| {
                    zoomed.update(cx, |e, cx| {
                        let zoom = 2. * 900f32.powf(value);
                        e.zoom_by(zoom / e.zoom, None, cx);
                    });
                },
            )))
            .child(tool(
                "in",
                "magnifying-glass-plus",
                "Zoom in (+)",
                |e, _, cx| e.zoom_by(1.35, None, cx),
            ))
            .child(tool(
                "all",
                "arrows-out",
                "Show everything (Shift Z)",
                |e, _, cx| e.show_all(cx),
            ));
        div()
            .size_full()
            .relative()
            .bg(theme::back())
            .border_t_1()
            .border_color(theme::line())
            .child(left)
            .child(middle)
            .child(right)
    }

    pub(super) fn show_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|_| ShortcutList);
        overlay::dialog(view.into(), window, cx);
    }
}

struct ShortcutList;

impl Render for ShortcutList {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let groups = SHORTCUTS.iter().map(|(name, keys)| {
            let lines = keys.iter().map(|(what, keys)| {
                let caps = keys.split(' ').filter(|k| !k.is_empty()).map(|key| {
                    if key == "wheel" {
                        div().text_color(theme::text_muted()).child("wheel")
                    } else {
                        keycap(key.to_owned())
                    }
                });
                div()
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_color(theme::text_muted()).child(*what))
                    .child(div().flex().gap(px(4.)).children(caps.collect::<Vec<_>>()))
            });
            div()
                .w(px(338.))
                .mb(px(14.))
                .child(heading(*name).mb(px(6.)))
                .children(lines.collect::<Vec<_>>())
        });
        overlay::dialog_box(760., "Shortcuts")
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .children(groups.collect::<Vec<_>>()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .child(Button::new("done", "Close").on_click(|_, window, cx| {
                        overlay::close(window, cx);
                    })),
            )
    }
}
