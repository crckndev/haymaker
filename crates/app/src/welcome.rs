//! What is asked once, before the first clip.

use crate::controls::{Button, Switch, icon, keycap};
use crate::folder::{self, Drive};
use crate::store::{prefs, set_prefs, store};
use crate::{format, games, overlay, recorder, theme};
use gpui::prelude::*;
use gpui::*;
use std::path::{Path, PathBuf};

struct Welcome {
    /// Where clips can go, and how much space there is.
    places: Vec<(PathBuf, u64)>,
    chosen: usize,
    connect: bool,
}

pub fn open(window: &mut Window, cx: &mut App) {
    // Whoever closes this without an answer is not asked again.
    set_prefs(cx, |s| s.window.updates = Some(false));
    let now = store(cx).read(cx).folder().map(Path::to_owned);
    let view = cx.new(|cx| {
        games::observe(cx);
        let now = now.unwrap_or_default();
        let mut places = vec![(now.clone(), folder::free_space(&now))];
        let on_drive = |drive: &Drive| (drive.root.join("Clips"), drive.free);
        let more = folder::drives()
            .iter()
            .filter(|drive| !now.starts_with(&drive.root))
            .map(on_drive)
            .take(2)
            .collect::<Vec<_>>();
        places.extend(more);
        Welcome {
            places,
            chosen: 0,
            connect: true,
        }
    });
    overlay::dialog(view.into(), window, cx);
}

impl Welcome {
    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.places[self.chosen].0.clone();
        let connect = self.connect && games::can_connect(cx);
        window.defer(cx, move |window, cx| {
            overlay::close(window, cx);
            if store(cx).read(cx).folder() != Some(place.as_path()) {
                folder::switch(place, cx);
            }
            if connect {
                games::set_connected(true, cx);
            }
        });
    }

    fn place(&self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let (path, free) = &self.places[index];
        let on = index == self.chosen;
        div()
            .id(("place", index))
            .role(Role::Button)
            .aria_selected(on)
            .h(px(48.))
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(if on { theme::accent() } else { theme::line() })
            .bg(theme::page())
            .cursor_pointer()
            .hover(|s| s.bg(theme::control()))
            .child(icon(
                if on { "check-circle-fill" } else { "circle" },
                19.,
                if on {
                    theme::accent()
                } else {
                    theme::text_faint()
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format::short_path(path)),
            )
            .child(
                div()
                    .text_color(theme::text_muted())
                    .child(format!("{} free", format::bytes(*free))),
            )
            .on_click(cx.listener(move |welcome, _, _, cx| {
                welcome.chosen = index;
                cx.notify();
            }))
    }
}

fn line(title: &'static str, about: String, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(20.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::text_muted())
                        .child(about),
                ),
        )
        .child(div().flex_none().child(control))
}

impl Render for Welcome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (recording, keys) = (prefs(cx).recording.clone(), prefs(cx).keys.clone());
        let voice = prefs(cx).voice.clone();
        let updates = prefs(cx).window.updates == Some(true);
        let (mic, start) = (prefs(cx).sound.mic, prefs(cx).window.start_with_windows);
        let places: Vec<_> = (0..self.places.len())
            .map(|index| self.place(index, cx))
            .collect();
        let connect = games::can_connect(cx).then(|| {
            let own = cx.weak_entity();
            line(
                "Clip kills in Counter-Strike 2",
                "Adds one small file to the game's folder. The game then reports your kills".into(),
                Switch::new("connect", self.connect, move |on, _, cx| {
                    let _ = own.update(cx, |welcome, cx| {
                        welcome.connect = on;
                        cx.notify();
                    });
                }),
            )
        });
        overlay::dialog_box(520., "Before the first clip")
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Where clips go"),
                    )
                    .children(places)
                    .child(
                        div().flex().child(
                            Button::new("other", "Another folder…")
                                .icon("folder-open-bold")
                                .small()
                                .quiet()
                                .on_click(cx.listener(|_, _, _, cx| {
                                    let own = cx.weak_entity();
                                    folder::pick(cx, move |new, cx| {
                                        let _ = own.update(cx, |welcome, cx| {
                                            let free = folder::free_space(&new);
                                            welcome.places.push((new, free));
                                            welcome.chosen = welcome.places.len() - 1;
                                            cx.notify();
                                        });
                                    });
                                })),
                        ),
                    ),
            )
            .child(line(
                "Save a clip",
                format!(
                    "A tap saves the last {}, holding the key down {}",
                    format::seconds(recording.clip),
                    format::seconds(recording.long_clip)
                ),
                keycap(keys.clip.map_or("None".into(), |key| key.to_string())),
            ))
            .child(line(
                "Clip by voice",
                format!(
                    "Say “{}, clip that”. Nothing you say leaves this PC",
                    voice.called()
                ),
                Switch::new("voice", voice.on, |on, _, cx| {
                    set_prefs(cx, |s| s.voice.on = on)
                }),
            ))
            .child(line(
                "Record your microphone",
                "On a track of its own, so it can be muted in a clip later".into(),
                Switch::new("mic", mic, |on, _, cx| set_prefs(cx, |s| s.sound.mic = on)),
            ))
            .child(line(
                "Tell me about new versions",
                "Asks GitHub for the latest one, and says nothing about this PC".into(),
                Switch::new("updates", updates, |on, _, cx| {
                    set_prefs(cx, |s| s.window.updates = Some(on))
                }),
            ))
            .child(line(
                "Start with Windows",
                "Only the small recorder, not this window".into(),
                Switch::new("start", start, |on, _, cx| {
                    set_prefs(cx, |s| s.window.start_with_windows = on);
                    recorder::start_with_windows(on);
                }),
            ))
            .children(connect)
            .child(
                div().flex().justify_end().child(
                    Button::new("done", "Done")
                        .main()
                        .on_click(cx.listener(|welcome, _, window, cx| welcome.finish(window, cx))),
                ),
            )
    }
}
