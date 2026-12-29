//! The panels on the left: footage, titles, stickers, sounds, captions, filters and effects.

use super::samples::Sample;
use super::start::file_item;
use super::*;
use crate::cards::{self, Dragged};
use crate::controls::{Button, Segments, badge, icon, progress_bar};
use crate::format;
use crate::motion::{self, LIVELY, scaled};
use crate::pictures::{self as shown, Kind as Loaded};
use crate::scroller::Scroller;
use crate::text_field::boxed;
use library::{Clip, Kind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_Music, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath};

const TOOLS: [(Tool, &str, &str); 8] = [
    (Tool::Media, "film-strip", "Media"),
    (Tool::Text, "text-t", "Text"),
    (Tool::Elements, "sticker", "Elements"),
    (Tool::Audio, "music-notes", "Audio"),
    (Tool::Captions, "closed-captioning", "Captions"),
    (Tool::Filters, "palette", "Filters"),
    (Tool::Effects, "sparkle", "Effects"),
    (Tool::Transitions, "arrows-left-right", "Transitions"),
];

const EMOJI: [&str; 42] = [
    "😂", "🤣", "💀", "😭", "😎", "🤯", "😱", "🥶", "🤡", "😈", "👀", "🔥", "💯", "🎯", "🏆", "👑",
    "💥", "⚡", "🎮", "🔫", "💣", "🧨", "🩸", "🚀", "🐐", "🗿", "👏", "🙏", "👍", "👎", "🤝", "💪",
    "🫡", "❤️", "💔", "⭐", "✨", "❌", "✅", "❓", "❗", "🎉",
];

/// How many clips are listed at first.
const FEW: usize = 40;

/// Something from a panel on its way to the timeline.
#[derive(Clone)]
pub struct Load {
    pub item: Item,
    /// Set when it can also be put onto a clip.
    pub effect: Option<Extra>,
    pub name: SharedString,
    image: Option<Arc<RenderImage>>,
}

#[derive(Clone, Copy)]
pub enum Extra {
    Effect(EffectKind),
    Filter(Option<Filter>),
}

impl Extra {
    pub fn put_on(self, item: &mut Item) {
        match self {
            Self::Effect(kind) => item.effects.push(Effect::new(kind)),
            Self::Filter(filter) => {
                item.look.filter = filter;
                if item.look.filter_amount == 0. {
                    item.look.filter_amount = 1.;
                }
            }
        }
    }
}

impl Render for Load {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let card = div()
            .relative()
            .rounded(px(8.))
            .shadow(theme::shadow())
            .opacity(0.94);
        match &self.image {
            Some(image) => {
                card.w(px(128.))
                    .h(px(72.))
                    .child(shown::paint(image.clone(), 0, px(8.)))
            }
            None => card
                .px(px(12.))
                .py(px(8.))
                .bg(theme::control_down())
                .text_color(theme::text())
                .text_size(px(12.))
                .child(self.name.clone()),
        }
    }
}

pub struct Shelf {
    /// How far each piece on the shelf has come in.
    arriving: Vec<f32>,
    search: Entity<TextField>,
    all_clips: bool,
    audio: usize,
    /// Songs from the user's music folder, once the list was opened.
    songs: Option<Vec<PathBuf>>,
    /// Effects go onto the chosen clip, or get a block of their own.
    own_block: bool,
    look: usize,
    listening: Option<Arc<Listening>>,
}

/// A transcript in the making.
#[derive(Default)]
struct Listening {
    stop: AtomicBool,
    /// Parts of a thousand.
    done: AtomicU32,
}

impl Shelf {
    pub fn new(cx: &mut Context<Editor>) -> Self {
        let search = cx.new(|cx| TextField::new("Search clips", cx));
        cx.subscribe(&search, |_, _, _: &Changed, cx| cx.notify())
            .detach();
        Self {
            arriving: Vec::new(),
            search,
            all_clips: false,
            audio: 0,
            songs: None,
            own_block: false,
            look: 0,
            listening: None,
        }
    }

    pub fn stop_listening(&mut self) {
        if let Some(listening) = self.listening.take() {
            listening.stop.store(true, Ordering::Relaxed);
        }
        ::sound::quiet();
    }

    /// Effects from the panel go onto the chosen clip from now on.
    pub fn on_clips(&mut self) {
        self.own_block = false;
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        ::sound::quiet();
    }
}

fn songs() -> Vec<PathBuf> {
    let folder = unsafe {
        let Ok(path) = SHGetKnownFolderPath(
            &FOLDERID_Music,
            KNOWN_FOLDER_FLAG(0),
            Some(HANDLE::default()),
        ) else {
            return Vec::new();
        };
        let text = path.to_string().unwrap_or_default();
        CoTaskMemFree(Some(path.0.cast()));
        PathBuf::from(text)
    };
    let known = ["mp3", "m4a", "aac", "wav", "flac", "wma", "ogg", "opus"];
    let mut found = Vec::new();
    let mut folders = vec![(folder, 0)];
    while let Some((folder, deep)) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                if deep < 2 {
                    folders.push((path, deep + 1));
                }
            } else if path
                .extension()
                .is_some_and(|e| known.iter().any(|k| e.eq_ignore_ascii_case(k)))
            {
                found.push(path);
            }
            if found.len() >= 300 {
                break;
            }
        }
    }
    found.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    found
}

fn visible(content: Content, length: Time) -> Item {
    Item {
        length,
        content,
        ..Default::default()
    }
}

fn section(name: impl Into<SharedString>) -> Div {
    div()
        .mt(px(18.))
        .mb(px(8.))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_muted())
        .child(name.into())
}

fn hint(text: &'static str) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(theme::text_faint())
        .child(text)
}

impl Editor {
    pub(super) fn shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let view = window.current_view();
        // What is on the shelf comes in piece by piece.
        self.shelf.arriving = (0..15).map(|n| motion::arrived(n, window, cx)).collect();
        let slide = motion::slide("tools", window, cx);
        let chosen = TOOLS.iter().position(|tool| self.tool == Some(tool.0));
        let highlight = slide.highlight(chosen, |place, strength, window| {
            let back = theme::control().opacity(0.8 * strength);
            let body = Bounds::from_corners(
                place.origin + point(px(7.), px(1.)),
                place.bottom_right() - point(px(7.), px(1.)),
            );
            window.paint_quad(fill(body, back).corner_radii(px(10.)));
            let bar = Bounds::new(
                place.origin + point(px(0.), px(14.)),
                size(px(3.), place.size.height - px(28.)),
            );
            let bar = fill(bar, theme::accent().opacity(strength));
            window.paint_quad(bar.corner_radii(px(1.5)));
        });
        let mut nth = 0;
        let buttons = TOOLS.map(|(tool, picture, name)| {
            let on = self.tool == Some(tool);
            let touch = motion::touch(&name.into(), window, cx);
            let (hover, press) = (touch.hover, touch.press);
            let full = motion::follow((name, 1usize), f32::from(on), LIVELY, window, cx);
            let part = full.clamp(0., 1.).max(hover);
            let color = theme::mix(theme::text_muted(), theme::text(), part);
            let picture = if on {
                format!("{picture}-fill")
            } else {
                picture.to_owned()
            };
            let grown = 1. + 0.12 * hover + 0.05 * full - 0.2 * press;
            nth += 1;
            let button = div()
                .id(name)
                .relative()
                .w_full()
                .h(px(54.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .cursor_pointer()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(slide.mark(nth - 1))
                .child(scaled(icon(picture, 21., color), grown))
                .child(name)
                .on_click(cx.listener(move |editor, _, _, cx| {
                    editor.tool = (editor.tool != Some(tool)).then_some(tool);
                    motion::enter(view, (-24., 0.), cx);
                    if tool == Tool::Audio && editor.shelf.songs.is_none() {
                        editor.list_songs(cx);
                    }
                    cx.notify();
                }));
            touch.attach(button)
        });
        let panel = self.tool.map(|tool| {
            let content = match tool {
                Tool::Media => self.media_panel(window, cx),
                Tool::Text => self.text_panel(cx),
                Tool::Elements => self.elements_panel(cx),
                Tool::Audio => self.audio_panel(cx),
                Tool::Captions => self.captions_panel(cx),
                Tool::Filters => self.filters_panel(cx),
                Tool::Effects => self.effects_panel(cx),
                Tool::Transitions => self.transitions_panel(cx),
            };
            let part = self.shelf.arriving[0];
            let content = content
                .relative()
                .left(px(-18. * (1. - part)))
                .opacity(part);
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(theme::page())
                .rounded_tl(px(14.))
                .border_r_1()
                .border_color(theme::line())
                .child(
                    Scroller::new("shelf", content.px(px(16.)).pt(px(14.)).pb(px(24.)))
                        .key(tool as u64),
                )
        });
        div()
            .size_full()
            .flex()
            .bg(theme::back())
            .child(
                div()
                    .w(px(RAIL))
                    .flex_none()
                    .h_full()
                    .pt(px(4.))
                    .relative()
                    .overflow_hidden()
                    .child(highlight)
                    .children(buttons),
            )
            .children(panel)
    }

    fn list_songs(&mut self, cx: &mut Context<Self>) {
        let found = cx.background_executor().spawn(async { songs() });
        cx.spawn(async move |editor, cx| {
            let found = found.await;
            let _ = editor.update(cx, |editor: &mut Self, cx| {
                editor.shelf.songs = Some(found);
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add".into()),
        };
        let picked = cx.prompt_for_paths(options);
        cx.spawn(async move |editor, cx| {
            if let Ok(Ok(Some(files))) = picked.await {
                let _ = editor.update(cx, |editor: &mut Self, cx| {
                    editor.add_files(files, None, cx)
                });
            }
        })
        .detach();
    }

    // ------------------------------------------------------------ footage

    fn media_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let text = self.shelf.search.read(cx).text().to_lowercase();
        let words: Vec<&str> = text.split_whitespace().collect();
        let all = store(cx);
        let mut found: Vec<Clip> = Vec::new();
        let mut count = 0;
        for (of, clip) in all.read(cx).clips() {
            let known = format!(
                "{} {} {} {}",
                clip.title,
                of.map.as_deref().unwrap_or_default(),
                of.game.name(),
                clip.weapon.as_deref().unwrap_or_default()
            )
            .to_lowercase();
            if clip.kind == Kind::Whole || !words.iter().all(|word| known.contains(word)) {
                continue;
            }
            count += 1;
            if self.shelf.all_clips || found.len() < FEW {
                found.push(clip.clone());
            }
        }
        let used: Vec<PathBuf> = self
            .project
            .tracks
            .iter()
            .flat_map(|t| &t.items)
            .filter_map(item_file)
            .map(PathBuf::from)
            .collect();
        let cards: Vec<_> = found
            .iter()
            .map(|clip| self.clip_tile(clip, used.contains(&clip.file), window, cx))
            .collect();
        let nothing = cards.is_empty();
        div()
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(div().flex_1().child(boxed(self.shelf.search.clone())))
                    .child(
                        Button::icon_only(
                            "import",
                            "upload-simple",
                            "Add videos, pictures or music from this PC",
                        )
                        .normal()
                        .on_click(cx.listener(|editor, _, _, cx| editor.pick_files(cx))),
                    ),
            )
            .child(
                div()
                    .mt(px(12.))
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_y(px(12.))
                    .children(cards),
            )
            .when(nothing, |s| {
                s.child(
                    div()
                        .mt(px(40.))
                        .text_center()
                        .text_color(theme::text_muted())
                        .child(if words.is_empty() {
                            "Your clips will be listed here"
                        } else {
                            "No clip matches that"
                        }),
                )
            })
            .when(count > found.len(), |s| {
                s.child(
                    div().mt(px(14.)).flex().justify_center().child(
                        Button::new("more", format!("Show all {count} clips"))
                            .small()
                            .normal()
                            .on_click(cx.listener(|editor, _, _, cx| {
                                editor.shelf.all_clips = true;
                                cx.notify();
                            })),
                    ),
                )
            })
    }

    fn clip_tile(
        &self,
        clip: &Clip,
        used: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = clip.id;
        let kills = clip.kills().0;
        let place = (135., 76.);
        let poster = shown::cover(
            Loaded::Whole,
            &cards::poster(clip),
            px(8.),
            place,
            window,
            cx,
        );
        div()
            .id(("clip", id as u64))
            .group("clip")
            .w(px(place.0))
            .cursor_pointer()
            .child(
                poster
                    .child(
                        badge(None, format::length(clip.kept_ms()))
                            .absolute()
                            .right(px(5.))
                            .bottom(px(5.)),
                    )
                    .when(kills > 0, |s| {
                        s.child(
                            badge(Some("crosshair-bold"), kills.to_string())
                                .absolute()
                                .left(px(5.))
                                .bottom(px(5.)),
                        )
                    })
                    .when(used, |s| {
                        s.child(
                            div()
                                .absolute()
                                .right(px(5.))
                                .top(px(5.))
                                .size(px(18.))
                                .rounded_full()
                                .bg(theme::accent())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon("check-bold", 11., theme::on_accent())),
                        )
                    })
                    .child(plus()),
            )
            .child(
                div()
                    .mt(px(5.))
                    .truncate()
                    .text_size(px(12.))
                    .child(clip.title.clone()),
            )
            .on_click(cx.listener(move |editor, _, _, cx| {
                let clip = store(cx).read(cx).find(id).map(|(_, clip)| clip.clone());
                if let Some(clip) = clip {
                    editor.insert(clip_item(&clip), None, cx);
                }
            }))
            .on_drag(Dragged::new(clip), |dragged, _, _, cx| {
                cx.new(|_| dragged.clone())
            })
    }

    // ------------------------------------------------------------ cards with samples

    /// A picture of something with its name. A click uses it, and it can be dragged.
    fn sample_card(
        &self,
        id: impl Into<ElementId>,
        sample: Sample,
        name: impl Into<SharedString>,
        on: bool,
        load: Option<Load>,
        cx: &mut Context<Self>,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let name: SharedString = name.into();
        let image = self.samples.read(cx).get(sample);
        let load = load.map(|load| Load {
            image: image.clone(),
            ..load
        });
        div()
            .id(id)
            .group("clip")
            .w(px(135.))
            .cursor_pointer()
            .child(
                div()
                    .relative()
                    .w(px(135.))
                    .h(px(76.))
                    .rounded(px(8.))
                    .bg(theme::control())
                    .children(image.map(|image| shown::paint(image, 0, px(8.))))
                    .when(on, |s| {
                        s.child(
                            div()
                                .absolute()
                                .size_full()
                                .rounded(px(8.))
                                .border_2()
                                .border_color(theme::accent()),
                        )
                    })
                    .when(!on, |s| s.child(plus())),
            )
            .child(
                div()
                    .mt(px(5.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(if on {
                        theme::text()
                    } else {
                        theme::text_muted()
                    })
                    .child(name),
            )
            .on_click(cx.listener(move |editor, _, _, cx| act(editor, cx)))
            .when_some(load, |s, load| {
                s.on_drag(load, |load, _, _, cx| cx.new(|_| load.clone()))
            })
    }

    fn cards(&self, cards: Vec<Stateful<Div>>) -> Div {
        let cards = cards.into_iter().enumerate().map(|(index, card)| {
            let part = self.shelf.arriving.get(1 + index).copied().unwrap_or(1.);
            card.relative().top(px(18. * (1. - part))).opacity(part)
        });
        div()
            .flex()
            .flex_wrap()
            .justify_between()
            .gap_y(px(12.))
            .children(cards)
    }

    // ------------------------------------------------------------ titles

    fn text_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let cards = titles::titles()
            .into_iter()
            .enumerate()
            .map(|(index, title)| {
                let motion =
                    |kind: Option<MotionKind>, length| kind.map(|kind| Motion { kind, length });
                let item = Item {
                    length: 3 * SECOND,
                    content: Content::Text(Text {
                        text: title.text.into(),
                        words: Vec::new(),
                        style: title.style,
                    }),
                    enter: motion(title.enter, SECOND * 2 / 5),
                    leave: motion(title.leave, SECOND * 3 / 10),
                    always: motion(title.always, SECOND),
                    ..Default::default()
                };
                let load = Load {
                    item: item.clone(),
                    effect: None,
                    name: title.name.into(),
                    image: None,
                };
                self.sample_card(
                    ("title", index),
                    Sample::Title(index),
                    title.name,
                    false,
                    Some(load),
                    cx,
                    move |editor, cx| {
                        editor.insert(item.clone(), None, cx);
                    },
                )
            });
        let cards: Vec<_> = cards.collect();
        div()
            .child(hint(
                "Click a title to put it at the playhead. Double-click it in the picture to write.",
            ))
            .child(div().h(px(12.)))
            .child(self.cards(cards))
    }

    // ------------------------------------------------------------ stickers and shapes

    fn elements_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let tile =
            |id: ElementId, wide: f32, item: Item, name: SharedString, cx: &mut Context<Self>| {
                let load = Load {
                    item: item.clone(),
                    effect: None,
                    name: name.clone(),
                    image: None,
                };
                div()
                    .id(id)
                    .w(px(wide))
                    .h(px(if wide > 60. { 64. } else { wide }))
                    .rounded(px(8.))
                    .bg(theme::control())
                    .hover(|s| s.bg(theme::control_hover()))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .tooltip(overlay::tip(name))
                    .on_click(cx.listener(move |editor, _, _, cx| {
                        editor.insert(item.clone(), None, cx);
                    }))
                    .on_drag(load, |load, _, _, cx| cx.new(|_| load.clone()))
            };
        let small = |name: &'static str| {
            div()
                .text_size(px(11.))
                .text_color(theme::text_muted())
                .child(name)
        };
        let areas = [
            AreaKind::Blur,
            AreaKind::Pixelate,
            AreaKind::Spotlight,
            AreaKind::Magnify,
        ]
        .map(|kind| {
            let (picture, name) = tracks::area_look(kind);
            let round = matches!(kind, AreaKind::Spotlight | AreaKind::Magnify);
            let aspect = if round { 1. } else { 2.4 };
            let mut item = visible(
                Content::Area(Area {
                    kind,
                    round,
                    aspect,
                    ..Default::default()
                }),
                3 * SECOND,
            );
            item.place.scale = Value::fixed(if round { 1.1 } else { 0.4 });
            tile(name.into(), 135., item, name.into(), cx)
                .child(icon(picture, 22., theme::text()))
                .child(small(name))
        });
        let shapes = [
            (ShapeKind::Rectangle, "square-fill", "Rectangle"),
            (ShapeKind::Rounded, "app-window-fill", "Rounded"),
            (ShapeKind::Ellipse, "circle-fill", "Circle"),
            (ShapeKind::Ring, "circle-bold", "Ring"),
            (ShapeKind::Line, "minus-bold", "Line"),
            (ShapeKind::Arrow, "arrow-right-fill", "Arrow"),
        ]
        .map(|(kind, picture, name)| {
            let shape = Shape {
                kind,
                fill: Some(Fill::Color(Color::hex(0xff3b46))),
                ..Default::default()
            };
            let mut item = visible(Content::Shape(shape), 3 * SECOND);
            item.enter = Some(Motion {
                kind: MotionKind::Pop,
                length: SECOND / 3,
            });
            tile(name.into(), 88., item, name.into(), cx)
                .child(icon(picture, 22., theme::text()))
                .child(small(name))
        });
        let emoji = EMOJI.iter().map(|&text| {
            let style = TextStyle {
                font: "Segoe UI Emoji".into(),
                weight: 400,
                size: 0.2,
                shadow: None,
                ..Default::default()
            };
            let mut item = visible(
                Content::Text(Text {
                    text: text.into(),
                    words: Vec::new(),
                    style,
                }),
                2 * SECOND,
            );
            item.enter = Some(Motion {
                kind: MotionKind::Pop,
                length: SECOND / 3,
            });
            tile(text.into(), 42., item, text.into(), cx).child(
                div()
                    .font_family("Segoe UI Emoji")
                    .text_size(px(22.))
                    .line_height(px(28.))
                    .child(text),
            )
        });
        let emoji: Vec<_> = emoji.collect();
        let stickers = icons::stickers().iter().map(|&name| {
            let shape = Shape {
                kind: ShapeKind::Icon(name.into()),
                fill: Some(Fill::Color(Color::WHITE)),
                outline: Some(Outline {
                    color: Color::BLACK,
                    width: 0.05,
                }),
                ..Default::default()
            };
            let mut item = visible(Content::Shape(shape), 3 * SECOND);
            item.enter = Some(Motion {
                kind: MotionKind::Pop,
                length: SECOND / 3,
            });
            let label = name.trim_end_matches("-fill").replace('-', " ");
            tile(name.into(), 42., item, label.into(), cx).child(icon(name, 24., theme::text()))
        });
        let stickers: Vec<_> = stickers.collect();
        let grid = || div().flex().flex_wrap().gap(px(5.));
        div()
            .child(section("Hide and highlight").mt_0())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_y(px(8.))
                    .children(areas),
            )
            .child(section("Shapes"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_y(px(8.))
                    .children(shapes),
            )
            .child(section("Emoji"))
            .child(grid().children(emoji))
            .child(section("Stickers"))
            .child(grid().children(stickers))
    }

    // ------------------------------------------------------------ sound

    fn audio_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let me = cx.entity();
        let choice = Segments::new(
            "audio",
            [
                ("Music", Some("music-notes")),
                ("Sound effects", Some("speaker-high")),
            ],
            self.shelf.audio,
            move |index, _, cx| {
                me.update(cx, |editor, cx| {
                    editor.shelf.audio = index;
                    cx.notify();
                })
            },
        )
        .wide();
        let list = if self.shelf.audio == 0 {
            self.music_list(cx)
        } else {
            self.effect_list(cx)
        };
        div().child(choice).child(list)
    }

    fn music_list(&mut self, cx: &mut Context<Self>) -> Div {
        let songs = self.shelf.songs.clone();
        let rows = songs.iter().flatten().enumerate().map(|(index, file)| {
            let name = file
                .file_stem()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let file = file.clone();
            sound_row(("song", index), "vinyl-record", name, None).on_click(cx.listener(
                move |editor, _, _, cx| {
                    let file = file.clone();
                    let read = cx
                        .background_executor()
                        .spawn(async move { file_item(&file) });
                    cx.spawn(async move |editor, cx| {
                        let item = read.await;
                        let _ = editor.update(cx, |editor: &mut Self, cx| match item {
                            Some(mut item) => {
                                // A song starts with the edit and does not make it longer.
                                let end = editor.project.length();
                                if end > 0 && item.length > end {
                                    item.length = end;
                                    if let Content::Sound(song) = &mut item.content {
                                        song.span = end;
                                    }
                                    item.sound.fade_out = SECOND.min(end / 4);
                                }
                                let track = editor.project.tracks.len();
                                editor.change(cx, |project| {
                                    project.add_track(track);
                                });
                                let id = editor.insert(item, Some((Some(track), 0)), cx);
                                editor.join_last_steps();
                                editor.find_beats(id, cx);
                            }
                            None => {
                                overlay::note("warning-circle-fill", "This song cannot be read", cx)
                            }
                        });
                    })
                    .detach();
                    let _ = editor;
                },
            ))
        });
        let rows: Vec<_> = rows.collect();
        let none = songs.as_ref().is_some_and(Vec::is_empty);
        div()
            .child(
                div().mt(px(12.)).child(
                    Button::new("choose", "Choose music…")
                        .icon("folder-open")
                        .normal()
                        .wide()
                        .on_click(cx.listener(|editor, _, _, cx| editor.pick_files(cx))),
                ),
            )
            .child(section("Your music folder"))
            .when(none, |s| {
                s.child(hint(
                    "There is no music in it yet. Songs that you put there are listed here.",
                ))
            })
            .child(div().flex().flex_col().gap(px(2.)).children(rows))
    }

    fn effect_list(&mut self, cx: &mut Context<Self>) -> Div {
        let mut list = div();
        let mut group = "";
        for effect in edit::sound_effects() {
            if effect.group != group {
                group = effect.group;
                list = list.child(section(group));
            }
            let length = (effect.length * SECOND as f32) as Time;
            let clip = SoundClip {
                source: SoundSource::Effect(effect.id.into()),
                name: effect.name.into(),
                full: length,
                span: length,
                role: Role::Effect,
                ..Default::default()
            };
            let item = visible(Content::Sound(clip), length);
            let load = Load {
                item: item.clone(),
                effect: None,
                name: effect.name.into(),
                image: None,
            };
            let id = effect.id;
            let listen = Button::icon_only(("listen", length as usize), "play-fill", "Listen")
                .small()
                .quiet()
                .on_click(cx.listener(move |_editor, _, _, cx| {
                    cx.stop_propagation();
                    if !cx.global::<Silent>().0 {
                        ::sound::play(id, 0.7);
                    }
                }));
            list = list.child(
                sound_row(
                    id,
                    "waveform",
                    effect.name,
                    Some(format!("{:.1} s", effect.length)),
                )
                .child(listen)
                .on_click(cx.listener(move |editor, _, _, cx| {
                    editor.insert(item.clone(), None, cx);
                }))
                .on_drag(load, |load, _, _, cx| cx.new(|_| load.clone())),
            );
        }
        list
    }

    // ------------------------------------------------------------ captions

    fn captions_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let styles = titles::captions()
            .into_iter()
            .enumerate()
            .map(|(index, (name, style))| {
                self.sample_card(
                    ("captions", index),
                    Sample::Caption(index),
                    name,
                    self.shelf.look == index,
                    None,
                    cx,
                    move |editor, cx| {
                        editor.shelf.look = index;
                        let style = style.clone();
                        let has = editor.captions().next().is_some();
                        if has {
                            // All captions of an edit look the same.
                            editor.change(cx, |project| {
                                for item in project.tracks.iter_mut().flat_map(|t| &mut t.items) {
                                    if let Content::Text(text) = &mut item.content
                                        && !text.words.is_empty()
                                    {
                                        text.style = style.clone();
                                    }
                                }
                            });
                        }
                        cx.notify();
                    },
                )
            });
        let styles: Vec<_> = styles.collect();
        let listening = self.shelf.listening.clone();
        let write = match &listening {
            Some(listening) => {
                let done = listening.done.load(Ordering::Relaxed) as f32 / 1000.;
                div()
                    .child(div().flex().items_center().justify_between().child("Writing down what is said…").child(
                        Button::new("stop", "Stop").small().normal().on_click(cx.listener(|editor, _, _, cx| {
                            editor.shelf.stop_listening();
                            cx.notify();
                        })),
                    ))
                    .child(progress_bar(done).mt(px(10.)))
            }
            None => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    Button::new("write", "Write captions")
                        .icon("magic-wand-fill")
                        .main()
                        .wide()
                        .off(self.project.length() == 0)
                        .on_click(cx.listener(|editor, _, _, cx| editor.write_captions(cx))),
                )
                .child(hint("Uses the speech recognition of Windows. Nothing leaves this PC. Mistakes are easy to fix below.")),
        };
        let now = self.now();
        let lines: Vec<(u64, Time, Time, String)> = self
            .captions()
            .map(|(item, text)| {
                (
                    item.id,
                    item.start,
                    item.end(),
                    text.text.replace('\n', " "),
                )
            })
            .collect();
        let rows = lines.iter().map(|(id, from, to, text)| {
            let (id, from) = (*id, *from);
            let here = (from..*to).contains(&now);
            let chosen = self.chosen.contains(&id);
            div()
                .id(("caption", id))
                .px(px(9.))
                .py(px(7.))
                .rounded(px(8.))
                .flex()
                .gap(px(10.))
                .cursor_pointer()
                .when(chosen, |s| s.bg(theme::control_hover()))
                .when(here && !chosen, |s| s.bg(theme::panel()))
                .hover(|s| s.bg(theme::control()))
                .child(
                    div()
                        .w(px(38.))
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(theme::text_faint())
                        .child(format::length((from / 1000) as u32)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.5))
                        .child(text.clone()),
                )
                .on_click(cx.listener(move |editor, event: &ClickEvent, window, cx| {
                    editor.seek(from, cx);
                    editor.choose(vec![id], cx);
                    editor.reveal_playhead(cx);
                    if event.click_count() == 2 {
                        let field = editor.text.focus_handle(cx);
                        window.focus(&field, cx);
                    }
                }))
        });
        let rows: Vec<_> = rows.collect();
        let some = !rows.is_empty();
        let button = |name: &'static str, label: &'static str, picture: &'static str| {
            Button::new(name, label).icon(picture).small().normal()
        };
        div()
            .child(write)
            .child(section("Look"))
            .child(self.cards(styles))
            .child(section(if some {
                format!("{} captions", rows.len())
            } else {
                "Captions".to_owned()
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .mb(px(8.))
                    .child(
                        button("one", "Add one here", "plus")
                            .on_click(cx.listener(|editor, _, _, cx| editor.add_caption(cx))),
                    )
                    .child(
                        button("open", "Open .srt", "folder-open")
                            .on_click(cx.listener(|editor, _, _, cx| editor.open_subtitles(cx))),
                    )
                    .when(some, |s| {
                        s.child(
                            button("save", "Save .srt", "floppy-disk").on_click(
                                cx.listener(|editor, _, _, cx| editor.save_subtitles(cx)),
                            ),
                        )
                        .child(
                            button("clear", "Remove all", "trash").on_click(cx.listener(
                                |editor, _, _, cx| {
                                    let ids: Vec<u64> =
                                        editor.captions().map(|(item, _)| item.id).collect();
                                    editor.change(cx, |project| project.remove(&ids, false));
                                },
                            )),
                        )
                    }),
            )
            .child(div().flex().flex_col().gap(px(1.)).children(rows))
    }

    fn captions(&self) -> impl Iterator<Item = (&Item, &Text)> {
        let items = self.project.tracks.iter().flat_map(|t| &t.items);
        items.filter_map(|item| match &item.content {
            Content::Text(text) if !text.words.is_empty() => Some((item, text)),
            _ => None,
        })
    }

    /// Puts lines on one caption track, at their times on the timeline.
    fn add_lines(&mut self, lines: Vec<Vec<Word>>, cx: &mut Context<Self>) {
        let style = titles::captions().swap_remove(self.shelf.look).1;
        let end = self.project.length();
        self.change(cx, |project| {
            let place = |t: &Track| {
                t.items
                    .iter()
                    .any(|i| matches!(&i.content, Content::Text(t) if !t.words.is_empty()))
            };
            let track = project
                .tracks
                .iter()
                .position(place)
                .unwrap_or_else(|| project.add_track(0));
            for line in lines {
                let (Some(first), Some(last)) = (line.first(), line.last()) else {
                    continue;
                };
                let (start, stop) = (first.from.max(0), (last.to + 150_000).min(end.max(last.to)));
                let words: Vec<Word> = line
                    .iter()
                    .map(|w| Word {
                        from: w.from - start,
                        to: w.to - start,
                        text: w.text.clone(),
                    })
                    .collect();
                let text = words
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut item = visible(
                    Content::Text(Text {
                        text,
                        words,
                        style: style.clone(),
                    }),
                    (stop - start).max(SECOND / 5),
                );
                item.start = start;
                item.place.y = Value::fixed(0.32);
                // Lines never cover each other.
                let track = &mut project.tracks[track];
                if let Some(before) = track
                    .items
                    .iter_mut()
                    .rfind(|i| i.start < start && i.end() > start)
                {
                    before.length = start - before.start;
                }
                let next = track
                    .items
                    .iter()
                    .map(|i| i.start)
                    .filter(|&s| s >= start)
                    .min();
                item.length = next.map_or(item.length, |next| item.length.min(next - start));
                if item.length > SECOND / 20 {
                    item.id = project.next;
                    project.next += 1;
                    track.items.push(item);
                    track.items.sort_by_key(|i| i.start);
                }
            }
            project.tidy();
        });
    }

    fn write_captions(&mut self, cx: &mut Context<Self>) {
        // What is said in the chosen clips, or in all of them.
        let items = self
            .project
            .tracks
            .iter()
            .filter(|t| !t.hidden)
            .flat_map(|t| &t.items);
        let films: Vec<(Time, Video)> = items
            .filter(|i| self.chosen.is_empty() || self.chosen.contains(&i.id))
            .filter_map(|i| match &i.content {
                Content::Video(v) if !v.freeze && !v.reverse && !v.streams.is_empty() => {
                    Some((i.start, v.clone()))
                }
                _ => None,
            })
            .collect();
        if films.is_empty() {
            return overlay::note(
                "closed-captioning",
                "There is no clip with sound to listen to",
                cx,
            );
        }
        let listening = Arc::new(Listening::default());
        self.shelf.listening = Some(listening.clone());
        let total: Time = films.iter().map(|(_, v)| v.span).sum();
        let work = cx.background_executor().spawn({
            let listening = listening.clone();
            async move {
                let mut words: Vec<Word> = Vec::new();
                let mut before = 0;
                for (start, video) in films {
                    // Voices have tracks of their own in most clips.
                    let voices: Vec<u32> = video
                        .streams
                        .iter()
                        .filter(|s| matches!(s.role, Role::Voice | Role::Mic))
                        .map(|s| s.index)
                        .collect();
                    let sounds = if voices.is_empty() {
                        video.streams.iter().map(|s| s.index).collect()
                    } else {
                        voices
                    };
                    let heard =
                        edit::transcribe(&video.file, &sounds, video.from, video.span, |part| {
                            let done =
                                (before as f32 + part * video.span as f32) / total.max(1) as f32;
                            listening
                                .done
                                .store((done * 1000.) as u32, Ordering::Relaxed);
                            !listening.stop.load(Ordering::Relaxed)
                        });
                    before += video.span;
                    let factor = f64::from(video.speed.factor.max(0.01));
                    let on_timeline = |time: Time| start + (time as f64 / factor) as Time;
                    match heard {
                        Ok(heard) => words.extend(heard.into_iter().map(|w| Word {
                            from: on_timeline(w.from),
                            to: on_timeline(w.to),
                            text: w.text,
                        })),
                        Err(error) if words.is_empty() => return Err(error.to_string()),
                        Err(_) => break,
                    }
                }
                words.sort_by_key(|w| w.from);
                Ok(words)
            }
        });
        cx.spawn(async move |editor, cx| {
            let work = work;
            let mut work = std::pin::pin!(work);
            // Shows how far it is while it works.
            let found = loop {
                let tick = cx.background_executor().timer(Duration::from_millis(200));
                match futures::future::select(work.as_mut(), std::pin::pin!(tick)).await {
                    futures::future::Either::Left((found, _)) => break found,
                    futures::future::Either::Right(_) => {
                        if editor.update(cx, |_, cx| cx.notify()).is_err() {
                            return;
                        }
                    }
                }
            };
            let _ = editor.update(cx, |editor: &mut Self, cx| {
                let wanted = editor.shelf.listening.take().is_some();
                match found {
                    Ok(words) if words.is_empty() && wanted => overlay::note(
                        "closed-captioning",
                        "Nobody says anything that could be understood",
                        cx,
                    ),
                    Ok(words) if wanted => {
                        let count = words.len();
                        editor.add_lines(edit::lines(&words, 4), cx);
                        overlay::note(
                            "closed-captioning-fill",
                            format!("Wrote down {}", format::count(count, "word")),
                            cx,
                        );
                    }
                    Err(problem) if wanted => overlay::note(
                        "warning-circle-fill",
                        format!("Captions did not work: {problem}"),
                        cx,
                    ),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn add_caption(&mut self, cx: &mut Context<Self>) {
        let now = self.now();
        self.add_lines(
            vec![vec![Word {
                from: now,
                to: now + 3 * SECOND / 2,
                text: "Caption".into(),
            }]],
            cx,
        );
        let made = self
            .captions()
            .find(|(item, _)| item.contains(now))
            .map(|(item, _)| item.id);
        self.choose(made.into_iter().collect(), cx);
    }

    fn open_subtitles(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        };
        let picked = cx.prompt_for_paths(options);
        cx.spawn(async move |editor, cx| {
            let Ok(Ok(Some(files))) = picked.await else {
                return;
            };
            let bytes = files
                .first()
                .and_then(|file| std::fs::read(file).ok())
                .unwrap_or_default();
            let found = edit::read_subtitles(&String::from_utf8_lossy(&bytes));
            let _ = editor.update(cx, |editor: &mut Self, cx| {
                if found.is_empty() {
                    return overlay::note(
                        "warning-circle-fill",
                        "There are no captions in this file",
                        cx,
                    );
                }
                let lines = found.into_iter().map(|(from, to, text)| {
                    let words: Vec<&str> = text.split_whitespace().collect();
                    let each = (to - from) / words.len().max(1) as Time;
                    let word = |(n, text): (usize, &&str)| Word {
                        from: from + each * n as Time,
                        to: from + each * (n as Time + 1),
                        text: (*text).to_owned(),
                    };
                    words.iter().enumerate().map(word).collect()
                });
                editor.add_lines(lines.collect(), cx);
            });
        })
        .detach();
    }

    fn save_subtitles(&mut self, cx: &mut Context<Self>) {
        let lines: Vec<(Time, Time, String)> = self
            .captions()
            .map(|(item, text)| (item.start, item.end(), text.text.clone()))
            .collect();
        let text = edit::write_subtitles(&lines);
        let folder = store(cx)
            .read(cx)
            .folder()
            .map(PathBuf::from)
            .unwrap_or_default();
        let name = format!("{}.srt", crate::exports::file_name(&self.project.name));
        let picked = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |editor, cx| {
            if let Ok(Ok(Some(file))) = picked.await {
                let saved = std::fs::write(&file, text).is_ok();
                let _ = editor.update(cx, |_: &mut Self, cx| {
                    let (picture, text) = if saved {
                        ("check-circle-fill", "Captions saved")
                    } else {
                        ("warning-circle-fill", "The file could not be written")
                    };
                    overlay::note(picture, text, cx);
                });
            }
        })
        .detach();
    }

    // ------------------------------------------------------------ filters, effects, transitions

    /// The chosen items that can be seen, or the clip under the playhead.
    fn aim(&mut self, cx: &mut Context<Self>) -> bool {
        if self
            .chosen
            .iter()
            .any(|&id| self.project.item(id).is_some_and(Item::is_visual))
        {
            return true;
        }
        let now = self.now();
        let Some(track) = self.main_track() else {
            overlay::note("film-strip", "Add a clip first", cx);
            return false;
        };
        let items = &self.project.tracks[track].items;
        let here = items
            .iter()
            .find(|i| i.contains(now))
            .or(items.last())
            .map(|i| i.id);
        self.choose(here.into_iter().collect(), cx);
        true
    }

    fn filters_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let current = self.lead().filter(|i| i.is_visual()).map(|i| i.look.filter);
        let all = std::iter::once(None)
            .chain(Filter::ALL.map(Some))
            .enumerate();
        let cards = all.map(|(index, filter)| {
            let sample = Sample::Filter(index.wrapping_sub(1));
            let name = filter.map_or("None", Filter::name);
            let on = current == Some(filter);
            let load = Load {
                item: visible(Content::Text(Text::default()), 3 * SECOND),
                effect: Some(Extra::Filter(filter)),
                name: name.into(),
                image: None,
            };
            self.sample_card(
                ("filter", index),
                sample,
                name,
                on,
                Some(load),
                cx,
                move |editor, cx| {
                    if editor.aim(cx) {
                        editor.change_chosen(true, cx, |item| Extra::Filter(filter).put_on(item));
                    }
                },
            )
        });
        let cards: Vec<_> = cards.collect();
        div()
            .child(hint("Click to use a filter on the chosen clip. Its strength and all colors are on the right."))
            .child(div().h(px(12.)))
            .child(self.cards(cards))
    }

    fn effects_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let me = cx.entity();
        let own_block = self.shelf.own_block;
        let choice = Segments::new(
            "where",
            [
                ("On the clip", Some("film-strip")),
                ("Own block", Some("stack")),
            ],
            usize::from(own_block),
            move |index, _, cx| {
                me.update(cx, |editor, cx| {
                    editor.shelf.own_block = index == 1;
                    cx.notify();
                })
            },
        )
        .wide();
        let mut list = div()
            .child(choice)
            .child(div().mt(px(10.)).child(hint(if own_block {
                "The effect covers everything below it, for as long as its block lasts."
            } else {
                "The effect belongs to the chosen clip and moves with it."
            })));
        for group in ["Movement", "Light", "Retro", "Focus", "Shape", "Color"] {
            let kinds = EffectKind::ALL
                .iter()
                .enumerate()
                .filter(|(_, kind)| kind.group() == group);
            let cards = kinds.map(|(index, &kind)| {
                let item = visible(
                    Content::Effect(Effect::new(kind)),
                    if group == "Movement" {
                        SECOND
                    } else {
                        2 * SECOND
                    },
                );
                let on = self
                    .lead()
                    .is_some_and(|i| i.effects.iter().any(|e| e.kind == kind));
                let extra = (!own_block).then_some(Extra::Effect(kind));
                let load = Load {
                    item: item.clone(),
                    effect: extra,
                    name: kind.name().into(),
                    image: None,
                };
                self.sample_card(
                    ("effect", index),
                    Sample::Effect(index),
                    kind.name(),
                    on,
                    Some(load),
                    cx,
                    move |editor, cx| {
                        // A color that is cut out only makes sense for a clip.
                        if editor.shelf.own_block && kind != EffectKind::ChromaKey {
                            editor.insert(item.clone(), None, cx);
                        } else if editor.aim(cx) {
                            let there = editor
                                .lead()
                                .is_some_and(|i| i.effects.iter().any(|e| e.kind == kind));
                            editor.change_chosen(true, cx, |item| {
                                if there {
                                    item.effects.retain(|e| e.kind != kind);
                                } else {
                                    item.effects.push(Effect::new(kind));
                                }
                            });
                            editor.tab = Tab::Effects;
                        }
                    },
                )
            });
            let cards: Vec<_> = cards.collect();
            list = list.child(section(group)).child(self.cards(cards));
        }
        list
    }

    /// Items that follow directly on another one, and can have a transition.
    fn joints(&self) -> Vec<(u64, Time)> {
        let tracks = self.project.tracks.iter().filter(|t| !t.locked);
        let pairs = tracks.flat_map(|t| t.items.windows(2));
        let met =
            pairs.filter(|w| w[0].end() == w[1].start && w[0].is_visual() && w[1].is_visual());
        met.map(|w| (w[1].id, w[1].start)).collect()
    }

    fn transitions_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let current = self
            .cut
            .and_then(|id| self.project.item(id)?.transition)
            .map(|t| t.kind);
        let cards = TransitionKind::ALL
            .iter()
            .enumerate()
            .map(|(index, &kind)| {
                self.sample_card(
                    ("transition", index),
                    Sample::Transition(index),
                    kind.name(),
                    current == Some(kind),
                    None,
                    cx,
                    move |editor, cx| {
                        let now = editor.now();
                        let near = editor
                            .joints()
                            .into_iter()
                            .min_by_key(|(_, at)| (at - now).abs())
                            .map(|j| j.0);
                        match editor.cut.or(near) {
                            Some(id) => editor.add_transition(id, kind, cx),
                            None => overlay::note(
                                "arrows-left-right",
                                "Put two clips next to each other first",
                                cx,
                            ),
                        }
                    },
                )
            });
        let cards: Vec<_> = cards.collect();
        let joints = self.joints();
        div()
            .child(hint(
                "Click to use a transition at the cut closest to the playhead.",
            ))
            .when_some(current.filter(|_| joints.len() > 1), |s, kind| {
                let ids: Vec<u64> = joints.iter().map(|j| j.0).collect();
                s.child(
                    div().mt(px(10.)).child(
                        Button::new(
                            "everywhere",
                            format!("Use {} at all {} cuts", kind.name(), ids.len()),
                        )
                        .small()
                        .normal()
                        .wide()
                        .on_click(cx.listener(move |editor, _, _, cx| {
                            let (ids, cut) = (ids.clone(), editor.cut);
                            let length = cut
                                .and_then(|id| editor.project.item(id)?.transition)
                                .map_or(SECOND / 2, |t| t.length);
                            editor.change(cx, |project| {
                                for id in ids {
                                    let most = tracks::longest_transition(project, id);
                                    if let Some(item) = project.item_mut(id) {
                                        item.transition = Some(Transition {
                                            kind,
                                            length: length.min(most),
                                        });
                                    }
                                }
                            });
                        })),
                    ),
                )
            })
            .child(div().h(px(12.)))
            .child(self.cards(cards))
    }
}

/// A small plus that appears when the mouse is over a card.
fn plus() -> Div {
    div()
        .absolute()
        .left(px(5.))
        .top(px(5.))
        .size(px(22.))
        .rounded(px(6.))
        .bg(theme::shade())
        .flex()
        .items_center()
        .justify_center()
        .opacity(0.)
        .group_hover("clip", |s| s.opacity(1.))
        .child(icon("plus-bold", 13., white()))
}

fn sound_row(
    id: impl Into<ElementId>,
    picture: &'static str,
    name: impl Into<SharedString>,
    length: Option<String>,
) -> Stateful<Div> {
    div()
        .id(id)
        .group("clip")
        .h(px(38.))
        .px(px(6.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::control()))
        .child(
            div()
                .size(px(26.))
                .flex_none()
                .rounded(px(7.))
                .bg(theme::control())
                .flex()
                .items_center()
                .justify_center()
                .child(icon(picture, 15., theme::text_muted())),
        )
        .child(div().flex_1().min_w_0().truncate().child(name.into()))
        .children(length.map(|text| {
            div()
                .text_size(px(11.))
                .text_color(theme::text_faint())
                .child(text)
        }))
}
