//! Starting an edit: from clips, empty, as a montage, or as a copy.

use crate::shell::{self, Place};
use crate::store::{store, unix_time};
use crate::viewer::heard;
use crate::{overlay, pictures};
use edit::model::*;
use edit::model::{Background, Role, Text, TextStyle};
use gpui::*;
use library::{Clip, Edit, Kind, TrackKind};
use std::path::Path;
use std::rc::Rc;

const MS: Time = 1000;

/// A clip from the library as a block for the timeline, with its trimming and its sound.
pub fn clip_item(clip: &Clip) -> Item {
    if clip.kind == Kind::Screenshot {
        return Item {
            length: 4 * SECOND,
            content: Content::Image(Picture {
                name: clip.title.clone(),
                file: clip.file.clone(),
                size: clip.size,
            }),
            ..Default::default()
        };
    }
    let (from, to) = clip.kept();
    let (from, to) = (Time::from(from) * MS, Time::from(to) * MS);
    let streams = heard(clip).into_iter().map(|track| Stream {
        index: track.stream,
        name: track.name.clone(),
        role: match track.kind {
            TrackKind::Mix | TrackKind::Game => Role::Game,
            TrackKind::Voice => Role::Voice,
            TrackKind::Mic => Role::Mic,
        },
        volume: track.volume,
        muted: track.muted,
    });
    let marks = clip.markers.iter().map(|m| Mark {
        at: Time::from(m.at_ms) * MS,
        label: m.label.clone(),
    });
    let video = Video {
        name: clip.title.clone(),
        file: clip.file.clone(),
        size: clip.size,
        full: Time::from(clip.length_ms) * MS,
        from,
        span: to - from,
        keep_pitch: true,
        streams: streams.collect(),
        marks: marks.collect(),
        ..Default::default()
    };
    Item {
        length: to - from,
        content: Content::Video(video),
        ..Default::default()
    }
}

/// Any video, picture or sound file as a block.
pub fn file_item(file: &Path) -> Option<Item> {
    let info = edit::probe(file).ok()?;
    let name = file
        .file_stem()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    if let Some(size) = info.picture {
        let content = Content::Image(Picture {
            name,
            file: file.to_owned(),
            size,
        });
        return Some(Item {
            length: 4 * SECOND,
            content,
            ..Default::default()
        });
    }
    let content = match info.video {
        Some((size, _)) => Content::Video(Video {
            name,
            file: file.to_owned(),
            size,
            full: info.length,
            span: info.length,
            keep_pitch: true,
            streams: (0..info.sounds.min(1))
                .map(|index| Stream {
                    index,
                    name: "Sound".into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }),
        None => Content::Sound(SoundClip {
            source: SoundSource::File(file.to_owned(), 0),
            name,
            full: info.length,
            span: info.length,
            ..Default::default()
        }),
    };
    Some(Item {
        length: info.length,
        content,
        ..Default::default()
    })
}

/// Saves a new edit and returns its id.
pub fn save_new(project: &Project, cx: &mut App) -> Option<i64> {
    let now = unix_time();
    let edit = Edit {
        id: 0,
        name: project.name.clone(),
        created: now,
        changed: now,
        length_ms: (project.length() / MS) as u32,
        size: (project.width, project.height),
    };
    let body = serde_json::to_string(project).ok()?;
    let id = store(cx).update(cx, |s, cx| s.save_edit(&edit, &body, cx))?;
    make_poster(id, project, cx);
    Some(id)
}

/// Draws the picture that stands for an edit on the start page.
pub fn make_poster(id: i64, project: &Project, cx: &mut App) {
    let Some(gpu) = crate::graphics::gpu(cx) else {
        return;
    };
    let file = store(cx).read(cx).edit_poster(id);
    let project = project.clone();
    let long = 640. / project.width.max(project.height).max(1) as f32;
    let side = |length: u32| ((length as f32 * long) as u32).max(2);
    let size = (side(project.width), side(project.height));
    let drawn = cx.background_executor().spawn({
        let file = file.clone();
        async move {
            let picture = edit::still(&gpu, &project, project.length() * 2 / 5, size).ok()?;
            std::fs::create_dir_all(file.parent()?).ok()?;
            image::DynamicImage::from(picture)
                .to_rgb8()
                .save(&file)
                .ok()
        }
    });
    cx.spawn(async move |cx| {
        if drawn.await.is_some() {
            cx.update(|cx| {
                pictures::forget(&file, cx);
                store(cx).update(cx, |_, cx| cx.notify());
            });
        }
    })
    .detach();
}

pub fn new_edit(clips: &[i64], cx: &mut App) -> Option<i64> {
    let clips: Vec<Clip> = clips
        .iter()
        .filter_map(|&id| store(cx).read(cx).find(id).map(|(_, c)| c.clone()))
        .collect();
    let first = clips.first()?;
    let mut project = Project {
        name: if clips.len() == 1 {
            first.title.clone()
        } else {
            format!("{} and more", first.title)
        },
        fps: if first.fps > 60 { 120 } else { 60 },
        ..Default::default()
    };
    if first.size.1 > first.size.0 {
        (project.width, project.height) = (1080, 1920);
    }
    clips.iter().for_each(|clip| {
        project.append(clip_item(clip), 0);
    });
    save_new(&project, cx)
}

fn open(project: &Project, window: &mut Window, cx: &mut App) {
    match save_new(project, cx) {
        Some(id) => shell::go(Place::Editor(id), window, cx),
        None => overlay::note("warning-circle-fill", "The edit could not be saved", cx),
    }
}

/// An empty edit with a canvas of this size.
pub fn start((width, height): (u32, u32), window: &mut Window, cx: &mut App) {
    let background = if height > width {
        Background::Blur(0.6)
    } else {
        Background::Color(Color::BLACK)
    };
    open(
        &Project {
            width,
            height,
            background,
            ..Default::default()
        },
        window,
        cx,
    );
}

pub fn duplicate(id: i64, cx: &mut App) {
    let body = store(cx).read(cx).edit_body(id);
    if let Some(mut project) = body.and_then(|body| serde_json::from_str::<Project>(&body).ok()) {
        project.name = format!("{} copy", project.name);
        save_new(&project, cx);
    }
}

/// A clip for phones: the action fills the height, on top of a soft version of itself.
pub fn vertical(id: i64, window: &mut Window, cx: &mut App) {
    let Some(clip) = store(cx).read(cx).find(id).map(|(_, clip)| clip.clone()) else {
        return;
    };
    let mut project = Project {
        name: format!("{}, vertical", clip.title),
        width: 1080,
        height: 1920,
        background: Background::Blur(0.6),
        ..Default::default()
    };
    let mut item = clip_item(&clip);
    // Three fifths of the height: most of the picture stays, with room for a title above.
    let ratio = clip.size.0 as f32 / clip.size.1.max(1) as f32;
    item.place.scale = Value::fixed((0.6 * 16. / 9. * ratio).max(1.));
    project.append(item, 0);
    let title = super::titles::titles().swap_remove(2);
    let style = TextStyle {
        size: 0.055,
        ..title.style
    };
    let mut text = Item {
        length: project.length().min(3 * SECOND),
        content: Content::Text(Text {
            text: clip.title.clone(),
            style,
            ..Default::default()
        }),
        enter: title.enter.map(|kind| Motion {
            kind,
            length: SECOND / 2,
        }),
        leave: title.leave.map(|kind| Motion {
            kind,
            length: SECOND / 3,
        }),
        ..Default::default()
    };
    text.place.y = Value::fixed(-0.38);
    project.add(text, None);
    open(&project, window, cx);
}

pub fn montage(clips: &Rc<Vec<i64>>, window: &mut Window, cx: &mut App) {
    super::montage::ask(clips.to_vec(), window, cx);
}

/// A montage from the clips with the most kills.
pub fn montage_of_best(window: &mut Window, cx: &mut App) {
    let mut clips: Vec<(u32, i64, i64)> = store(cx)
        .read(cx)
        .clips()
        .filter(|(_, clip)| !matches!(clip.kind, Kind::Screenshot | Kind::Edited | Kind::Whole))
        .map(|(_, clip)| (clip.score(), clip.created, clip.id))
        .collect();
    clips.sort_unstable_by(|a, b| b.cmp(a));
    clips.truncate(12);
    if clips.is_empty() {
        return overlay::note("film-strip-fill", "Save a few clips first", cx);
    }
    super::montage::ask(clips.into_iter().map(|c| c.2).collect(), window, cx);
}
