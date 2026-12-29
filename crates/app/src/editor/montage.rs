//! The questions before a montage is made: how long, how lively, and to which song.

use super::start::{clip_item, save_new};
use crate::controls::{Button, Segments, Switch, icon};
use crate::pictures::{self, Kind as Loaded};
use crate::shell::{self, Place};
use crate::store::store;
use crate::text_field::{TextField, boxed};
use crate::{cards, format, overlay, theme};
use edit::model::*;
use edit::{MontageOptions, Pace};
use gpui::prelude::*;
use gpui::*;
use library::Clip;
use std::path::PathBuf;

const LENGTHS: [(&str, Time); 4] = [
    ("30 s", 30 * SECOND),
    ("1 min", 60 * SECOND),
    ("2 min", 120 * SECOND),
    ("Everything", 3600 * SECOND),
];
const SHAPES: [(&str, &str, (u32, u32)); 3] = [
    ("16:9", "monitor", (1920, 1080)),
    ("9:16", "device-mobile", (1080, 1920)),
    ("1:1", "square", (1080, 1080)),
];

enum Song {
    None,
    Listening,
    Ready(Box<SoundClip>, f32),
}

struct Dialog {
    clips: Vec<Clip>,
    /// Clips that were clicked away.
    without: Vec<i64>,
    name: Entity<TextField>,
    length: usize,
    shape: usize,
    pace: usize,
    voices: bool,
    song: Song,
}

pub fn ask(clips: Vec<i64>, window: &mut Window, cx: &mut App) {
    let all = store(cx).read(cx);
    let clips: Vec<Clip> = clips
        .iter()
        .filter_map(|&id| all.find(id).map(|(_, clip)| clip.clone()))
        .filter(|clip| clip.kind != library::Kind::Screenshot && clip.file.is_file())
        .collect();
    if clips.is_empty() {
        return overlay::note("film-strip-fill", "There are no clips to use", cx);
    }
    let view = cx.new(|cx| Dialog {
        clips,
        without: Vec::new(),
        name: cx.new(|cx| {
            let mut field = TextField::new("Name", cx);
            field.set_text("Montage", cx);
            field
        }),
        length: 1,
        shape: 0,
        pace: 1,
        voices: false,
        song: Song::None,
    });
    overlay::dialog(view.into(), window, cx);
}

impl Dialog {
    fn pick_song(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use this song".into()),
        };
        let picked = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |dialog, cx| {
            if let Ok(Ok(Some(files))) = picked.await
                && let Some(file) = files.into_iter().next()
            {
                let _ = dialog.update(cx, |dialog, cx| dialog.listen(file, cx));
            }
        })
        .detach();
    }

    fn listen(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        self.song = Song::Listening;
        cx.notify();
        let heard = cx.background_executor().spawn(async move {
            let item = super::start::file_item(&file)?;
            let Content::Sound(mut song) = item.content else {
                return None;
            };
            let found = edit::find_beats(&file, 0).ok()?;
            song.beats = found.beats;
            Some((song, found.per_minute))
        });
        cx.spawn(async move |dialog, cx| {
            let heard = heard.await;
            let _ = dialog.update(cx, |dialog, cx| {
                dialog.song = match heard {
                    Some((song, tempo)) => Song::Ready(Box::new(song), tempo),
                    None => {
                        overlay::note(
                            "warning-circle-fill",
                            "This file has no sound that can be read",
                            cx,
                        );
                        Song::None
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn make(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let clips = self.clips.iter().filter(|c| !self.without.contains(&c.id));
        let items: Vec<Item> = clips.map(clip_item).collect();
        let name = self.name.read(cx).text().trim().to_owned();
        let options = MontageOptions {
            name: if name.is_empty() {
                "Montage".into()
            } else {
                name
            },
            size: SHAPES[self.shape].2,
            pace: Pace::ALL[self.pace],
            longest: LENGTHS[self.length].1,
            song: match &self.song {
                Song::Ready(song, _) => Some((**song).clone()),
                _ => None,
            },
            voices: self.voices || !matches!(self.song, Song::Ready(..)),
        };
        let project = edit::montage(&items, &options);
        overlay::close(window, cx);
        match save_new(&project, cx) {
            Some(id) => shell::go(Place::Editor(id), window, cx),
            None => overlay::note("warning-circle-fill", "The montage could not be saved", cx),
        }
    }

    fn choices(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let clips = self.clips.clone();
        let pictures: Vec<_> = clips
            .iter()
            .map(|clip| {
                let id = clip.id;
                let used = !self.without.contains(&id);
                let kills = clip.kills().0;
                pictures::cover(
                    Loaded::Whole,
                    &cards::poster(clip),
                    px(8.),
                    (112., 63.),
                    window,
                    cx,
                )
                .id(("montage clip", id as u64))
                .flex_none()
                .cursor_pointer()
                .when(!used, |s| s.opacity(0.32))
                .child(
                    div()
                        .absolute()
                        .right(px(5.))
                        .top(px(5.))
                        .size(px(18.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if used {
                            theme::accent()
                        } else {
                            theme::shade()
                        })
                        .when(used, |s| {
                            s.child(icon("check-bold", 11., theme::on_accent()))
                        }),
                )
                .when(kills > 0, |s| {
                    s.child(
                        crate::controls::badge(Some("crosshair-bold"), kills.to_string())
                            .absolute()
                            .left(px(5.))
                            .bottom(px(5.)),
                    )
                })
                .on_click(cx.listener(move |dialog, _, _, cx| {
                    match dialog.without.iter().position(|&c| c == id) {
                        Some(index) => drop(dialog.without.remove(index)),
                        None => dialog.without.push(id),
                    }
                    cx.notify();
                }))
            })
            .collect();
        div().flex().flex_wrap().gap(px(8.)).children(pictures)
    }
}

fn line(name: &'static str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(16.))
        .child(
            div()
                .w(px(84.))
                .flex_none()
                .text_color(theme::text_muted())
                .child(name),
        )
        .child(div().flex_1().min_w_0().flex().child(control))
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let used = self.clips.len() - self.without.len();
        let kills: usize = self
            .clips
            .iter()
            .filter(|c| !self.without.contains(&c.id))
            .map(|c| c.kills().0)
            .sum();
        let me = cx.entity();
        let pick = |set: fn(&mut Self, usize)| {
            let me = me.clone();
            move |index: usize, _: &mut Window, cx: &mut App| {
                me.update(cx, |dialog, cx| {
                    set(dialog, index);
                    cx.notify();
                })
            }
        };
        let song = match &self.song {
            Song::None => div().child(
                Button::new("song", "Choose a song…")
                    .icon("music-notes")
                    .on_click(cx.listener(|dialog, _, window, cx| dialog.pick_song(window, cx))),
            ),
            Song::Listening => div()
                .h(px(36.))
                .flex()
                .items_center()
                .text_color(theme::text_muted())
                .child("Finding the beat…"),
            Song::Ready(song, tempo) => div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(icon("vinyl-record-fill", 20., theme::accent()))
                .child(
                    div()
                        .max_w(px(250.))
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(song.name.clone()),
                )
                .child(
                    div()
                        .text_color(theme::text_muted())
                        .child(format!("{tempo:.0} beats a minute")),
                )
                .child(
                    Button::icon_only("no song", "x", "Without a song")
                        .small()
                        .on_click(cx.listener(|dialog, _, _, cx| {
                            dialog.song = Song::None;
                            cx.notify();
                        })),
                ),
        };
        let choices = self.choices(window, cx);
        let voices = me.clone();
        overlay::dialog_box(640., "New montage")
            .child(
                div()
                    .mt(px(4.))
                    .mb(px(14.))
                    .text_color(theme::text_muted())
                    .child(format!(
                        "{} with {}. Only the seconds around each kill are used.",
                        format::count(used, "clip"),
                        format::count(kills, "kill")
                    )),
            )
            .child(
                div()
                    .id("montage clips")
                    .max_h(px(214.))
                    .overflow_y_scroll()
                    .child(choices),
            )
            .child(
                div()
                    .mt(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(line("Name", boxed(self.name.clone())))
                    .child(line("Song", song))
                    .child(line(
                        "Style",
                        Segments::new(
                            "pace",
                            Pace::ALL.map(|pace| (pace.name(), None)),
                            self.pace,
                            pick(|dialog, n| dialog.pace = n),
                        ),
                    ))
                    .child(line(
                        "Length",
                        Segments::new(
                            "length",
                            LENGTHS.map(|(name, _)| (name, None)),
                            self.length,
                            pick(|dialog, n| dialog.length = n),
                        ),
                    ))
                    .child(line(
                        "Format",
                        Segments::new(
                            "shape",
                            SHAPES.map(|(name, picture, _)| (name, Some(picture))),
                            self.shape,
                            pick(|dialog, n| dialog.shape = n),
                        ),
                    ))
                    .when(matches!(self.song, Song::Ready(..)), |s| {
                        s.child(line(
                            "Voice chat",
                            Switch::new("voices", self.voices, move |on, _, cx| {
                                voices.update(cx, |dialog, cx| {
                                    dialog.voices = on;
                                    cx.notify();
                                })
                            }),
                        ))
                    }),
            )
            .child(
                div()
                    .mt(px(22.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(Button::new("cancel", "Cancel").on_click(|_, window, cx| {
                        overlay::close(window, cx);
                    }))
                    .child(
                        Button::new("make", "Make montage")
                            .icon("magic-wand-fill")
                            .main()
                            .off(used == 0 || matches!(self.song, Song::Listening))
                            .on_click(cx.listener(|dialog, _, window, cx| dialog.make(window, cx))),
                    ),
            )
    }
}
