//! Small pictures and waveforms for the blocks on the timeline, made in the background.

use crate::graphics;
use edit::model::*;
use gpui::*;
use image::imageops::{FilterType, crop_imm, resize};
use image::{Frame, RgbaImage};
use media::{Preview, STRIP_FRAMES, STRIP_SIZE};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Height of the pictures in a strip.
const HEIGHT: u32 = 58;
const KEPT: usize = 40;

#[derive(Clone)]
pub struct Strip {
    pub frames: Arc<RenderImage>,
    pub count: usize,
    /// Width divided by height.
    pub aspect: f32,
}

struct Slot<T> {
    value: Option<T>,
    used: u64,
}

#[derive(Default)]
struct Files {
    strips: HashMap<PathBuf, Slot<Strip>>,
    waves: HashMap<(PathBuf, u32), Option<Arc<Vec<u8>>>>,
    clock: u64,
}

impl Global for Files {}

/// Turns a picture into what the window draws.
pub fn drawable(pictures: Vec<RgbaImage>) -> Arc<RenderImage> {
    let frames = pictures.into_iter().map(|mut picture| {
        picture.pixels_mut().for_each(|p| p.0.swap(0, 2));
        Frame::new(picture)
    });
    Arc::new(RenderImage::new(frames.collect::<Vec<_>>()))
}

/// Pictures of a video from its start to its end, or a single one of an image. `view` is drawn
/// again when they are ready.
pub fn strip(file: &Path, length: Time, view: EntityId, cx: &mut App) -> Option<Strip> {
    let files = cx.default_global::<Files>();
    files.clock += 1;
    let clock = files.clock;
    if let Some(slot) = files.strips.get_mut(file) {
        slot.used = clock;
        return slot.value.clone();
    }
    if files.strips.len() >= KEPT {
        let oldest = files.strips.iter().min_by_key(|slot| slot.1.used);
        let oldest = oldest.map(|slot| slot.0.clone());
        if let Some(old) = oldest.and_then(|file| files.strips.remove(&file))
            && let Some(strip) = old.value
        {
            crate::pictures::free(strip.frames, cx);
        }
    }
    let slot = Slot {
        value: None,
        used: clock,
    };
    cx.default_global::<Files>()
        .strips
        .insert(file.to_owned(), slot);
    let (gpu, path) = (graphics::gpu(cx), file.to_owned());
    let made = cx.background_executor().spawn(async move {
        let pictures = pictures(gpu, &path, length)?;
        let (width, height) = pictures.first()?.dimensions();
        let (count, aspect) = (pictures.len(), width as f32 / height.max(1) as f32);
        Some(Strip {
            frames: drawable(pictures),
            count,
            aspect,
        })
    });
    let path = file.to_owned();
    cx.spawn(async move |cx| {
        let strip = made.await;
        cx.update(|cx| {
            if let Some(slot) = cx.default_global::<Files>().strips.get_mut(&path) {
                slot.value = strip;
                cx.notify(view);
            }
        });
    })
    .detach();
    None
}

fn pictures(gpu: Option<gpu::Gpu>, file: &Path, length: Time) -> Option<Vec<RgbaImage>> {
    let shrink =
        |picture: &RgbaImage, width: u32| resize(picture, width, HEIGHT, FilterType::Triangle);
    if length == 0 {
        let picture = image::open(file).ok()?.to_rgba8();
        let width = (HEIGHT * picture.width() / picture.height().max(1)).clamp(8, 400);
        return Some(vec![shrink(&picture, width)]);
    }
    // Clips from the library already have such a strip.
    if let Ok(sheet) = image::open(Preview::for_clip(file).strip) {
        let sheet = sheet.to_rgba8();
        let (width, height) = STRIP_SIZE;
        let columns = (sheet.width() / width).max(1);
        let small = HEIGHT * width / height;
        let frame = |n: u32| {
            let (x, y) = (n % columns * width, n / columns * height);
            shrink(&crop_imm(&sheet, x, y, width, height).to_image(), small)
        };
        return Some((0..STRIP_FRAMES).map(frame).collect());
    }
    let count = (length / SECOND).clamp(4, 60);
    let times: Vec<Time> = (0..count).map(|n| length * n / count).collect();
    let pictures = edit::filmstrip(&gpu?, file, &times, HEIGHT).ok()?;
    (!pictures.is_empty()).then_some(pictures)
}

/// Loudness of one sound track of a file, `media::WAVE_RATE` values a second.
pub fn wave(file: &Path, stream: u32, view: EntityId, cx: &mut App) -> Option<Arc<Vec<u8>>> {
    let key = (file.to_owned(), stream);
    if let Some(known) = cx.default_global::<Files>().waves.get(&key) {
        return known.clone();
    }
    cx.default_global::<Files>().waves.insert(key.clone(), None);
    let made = cx.background_executor().spawn({
        let (file, stream) = key.clone();
        async move {
            let known = media::read_waves(&Preview::for_clip(&file).waves);
            let wave = known.into_iter().nth(stream as usize);
            wave.filter(|w| !w.is_empty())
                .or_else(|| edit::waveform(&file, stream).ok())
                .unwrap_or_default()
        }
    });
    cx.spawn(async move |cx| {
        let wave = Arc::new(made.await);
        cx.update(|cx| {
            cx.default_global::<Files>().waves.insert(key, Some(wave));
            cx.notify(view);
        });
    })
    .detach();
    None
}

/// Loudness of a built-in sound.
pub fn effect_wave(name: &str, cx: &mut App) -> Option<Arc<Vec<u8>>> {
    let key = (PathBuf::from(name), u32::MAX);
    let files = cx.default_global::<Files>();
    let made = || {
        let samples = edit::effect_samples(name)?;
        let part = media::RATE as usize * 2 / media::WAVE_RATE as usize;
        let loudest = |part: &[f32]| part.iter().fold(0f32, |m, s| m.max(s.abs()));
        let wave = samples
            .chunks(part)
            .map(|p| (loudest(p).min(1.).powf(0.6) * 255.) as u8);
        Some(Arc::new(wave.collect()))
    };
    files.waves.entry(key).or_insert_with(made).clone()
}
