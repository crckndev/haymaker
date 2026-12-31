//! Loads pictures in the background and forgets the ones used longest ago.

use crate::theme;
use gpui::prelude::*;
use gpui::*;
use image::imageops::{FilterType, blur, crop_imm, resize};
use image::{Frame, RgbaImage};
use media::{STRIP_FRAMES, STRIP_SIZE};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// One picture, cut and shrunk to the size it is shown at.
    Whole,
    /// Many small pictures of one clip, for scrubbing.
    Strip,
    /// Tiny and blurred, to fill a background.
    Soft,
}

/// Enough for the largest screens, and a few clips to scrub through.
const LIMITS: [(Kind, usize); 3] = [(Kind::Whole, 140), (Kind::Strip, 4), (Kind::Soft, 6)];

/// One size of a picture. The same clip can be on a page several times.
struct Slot {
    /// In screen pixels, or nothing for kinds with a size of their own.
    size: (u32, u32),
    /// `None` until loaded, and for good when the file cannot be read.
    image: Option<Arc<RenderImage>>,
    loading: bool,
    since: Instant,
    used: u64,
}

/// How many sizes of one picture are kept.
const SIZES: usize = 3;

#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    /// Rises to 1 right after loading.
    pub opacity: f32,
}

#[derive(Default)]
struct Pictures {
    slots: HashMap<(Kind, PathBuf), Vec<Slot>>,
    replaced: Vec<Arc<RenderImage>>,
    /// Something was added or loaded since the last look at the limits.
    changed: bool,
    clock: u64,
}

impl Global for Pictures {}

/// Returns a picture if it is there, and loads it otherwise. `size` is in screen pixels, because
/// shrinking pictures while drawing makes them grainy. `view` is drawn again once it is loaded.
pub fn get(
    kind: Kind,
    file: &Path,
    size: (u32, u32),
    view: EntityId,
    cx: &mut App,
) -> Option<Picture> {
    let size = if kind == Kind::Whole { size } else { (0, 0) };
    let pictures = cx.default_global::<Pictures>();
    pictures.clock += 1;
    let clock = pictures.clock;
    let key = (kind, file.to_owned());
    let slots = pictures.slots.entry(key.clone()).or_default();
    // Until this size is there, another one has to do.
    let other = slots.iter().filter(|slot| slot.size != size);
    let other = other.max_by_key(|slot| (slot.image.is_some(), slot.size));
    let other = other.and_then(|slot| slot.image.clone());
    let instead = other.map(|image| Picture { image, opacity: 1. });
    if let Some(slot) = slots.iter_mut().find(|slot| slot.size == size) {
        slot.used = clock;
        let opacity = match kind {
            // Takes the place of a picture that is already there.
            Kind::Strip => 1.,
            _ => theme::progress(slot.since, theme::FADE),
        };
        let image = slot.image.clone();
        return image.map(|image| Picture { image, opacity }).or(instead);
    }
    // While a window is resized, there is a new size with every frame.
    if instead.is_some() && slots.iter().any(|slot| slot.loading) {
        return instead;
    }
    pictures.changed = true;
    slots.push(Slot {
        size,
        image: None,
        loading: true,
        since: Instant::now(),
        used: clock,
    });
    load(key, size, view, cx);
    instead
}

/// Loads a file again after it changed.
pub fn forget(file: &Path, cx: &mut App) {
    let pictures = cx.default_global::<Pictures>();
    for kind in [Kind::Whole, Kind::Strip, Kind::Soft] {
        let slots = pictures.slots.remove(&(kind, file.to_owned()));
        let images = slots.into_iter().flatten().filter_map(|slot| slot.image);
        pictures.replaced.extend(images);
    }
}

/// Frees a picture at the start of the next frame.
pub fn free(image: Arc<RenderImage>, cx: &mut App) {
    cx.default_global::<Pictures>().replaced.push(image);
}

/// Frees replaced pictures and those beyond the limits. Called once per frame.
pub fn trim(window: &mut Window, cx: &mut App) {
    let pictures = cx.default_global::<Pictures>();
    let mut gone = std::mem::take(&mut pictures.replaced);
    if !std::mem::take(&mut pictures.changed) && gone.is_empty() {
        return;
    }
    for slots in pictures.slots.values_mut() {
        while slots.len() > SIZES {
            let old = slots.iter().enumerate().filter(|(_, slot)| !slot.loading);
            let Some((index, _)) = old.min_by_key(|(_, slot)| slot.used) else {
                break;
            };
            gone.extend(slots.remove(index).image);
        }
    }
    for (kind, limit) in LIMITS {
        let of_kind = pictures.slots.iter().filter(|(key, _)| key.0 == kind);
        let count: usize = of_kind.clone().map(|(_, slots)| slots.len()).sum();
        if count <= limit {
            continue;
        }
        let held = of_kind.flat_map(|(key, slots)| slots.iter().map(move |slot| (key, slot)));
        let held = held.filter(|(_, slot)| !slot.loading);
        let mut held: Vec<_> = held
            .map(|(key, slot)| (slot.used, key.clone(), slot.size))
            .collect();
        held.sort_unstable_by_key(|entry| entry.0);
        for (_, key, size) in held.into_iter().take(count - limit) {
            let Some(slots) = pictures.slots.get_mut(&key) else {
                continue;
            };
            if let Some(index) = slots.iter().position(|slot| slot.size == size) {
                gone.extend(slots.remove(index).image);
            }
        }
    }
    pictures.slots.retain(|_, slots| !slots.is_empty());
    for image in gone {
        let _ = window.drop_image(image);
    }
}

fn load(key: (Kind, PathBuf), size: (u32, u32), view: EntityId, cx: &mut App) {
    let (kind, file) = key.clone();
    let work = cx.background_executor().spawn(async move {
        match kind {
            Kind::Whole => load_whole(&file, size),
            Kind::Strip => load_strip(&file),
            Kind::Soft => load_soft(&file),
        }
    });
    cx.spawn(async move |cx| {
        let image = work.await;
        cx.update(|cx| {
            let pictures = cx.default_global::<Pictures>();
            pictures.changed = true;
            let Some(slots) = pictures.slots.get_mut(&key) else {
                return;
            };
            let other = slots.iter().any(|slot| slot.image.is_some());
            let Some(slot) = slots.iter_mut().find(|slot| slot.size == size) else {
                return;
            };
            slot.loading = false;
            slot.image = image.map(Arc::new);
            slot.since = Instant::now();
            // It takes the place of another size, and must not fade in once more.
            if other && let Some(before) = slot.since.checked_sub(theme::FADE) {
                slot.since = before;
            }
            cx.notify(view);
        });
    })
    .detach();
}

fn read(path: &Path) -> Option<RgbaImage> {
    let bytes = std::fs::read(path).ok()?;
    let mut picture = image::load_from_memory(&bytes).ok()?.into_rgba8();
    // The renderer wants blue first.
    picture.pixels_mut().for_each(|p| p.0.swap(0, 2));
    Some(picture)
}

fn load_whole(path: &Path, size: (u32, u32)) -> Option<RenderImage> {
    let picture = read(path)?;
    // Cut the longer side, so the picture fills its place without being stretched.
    let (w, h) = (f64::from(picture.width()), f64::from(picture.height()));
    let (sw, sh) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
    let scale = (w / sw).min(h / sh);
    let (cw, ch) = ((sw * scale).round() as u32, (sh * scale).round() as u32);
    let (x, y) = ((picture.width() - cw) / 2, (picture.height() - ch) / 2);
    // Read straight from the whole picture, without a copy of the part.
    let cut = crop_imm(&picture, x, y, cw, ch);
    let picture = resize(&*cut, size.0.max(1), size.1.max(1), FilterType::CatmullRom);
    Some(RenderImage::new(vec![Frame::new(picture)]))
}

fn load_soft(path: &Path) -> Option<RenderImage> {
    let small = resize(&read(path)?, 96, 54, FilterType::Triangle);
    Some(RenderImage::new(vec![Frame::new(blur(&small, 5.))]))
}

fn load_strip(path: &Path) -> Option<RenderImage> {
    let sheet = read(path)?;
    let (width, height) = STRIP_SIZE;
    let columns = (sheet.width() / width).max(1);
    let frames = (0..STRIP_FRAMES).map(|index| {
        let (x, y) = (index % columns * width, index / columns * height);
        Frame::new(crop_imm(&sheet, x, y, width, height).to_image())
    });
    Some(RenderImage::new(frames.collect::<Vec<_>>()))
}

/// The picture of a scrub strip for a place between 0 and 1.
pub fn strip_frame(at: f32) -> usize {
    let last = STRIP_FRAMES as usize - 1;
    ((at.max(0.) * STRIP_FRAMES as f32) as usize).min(last)
}

/// Draws a file's picture over the whole element, with a dark place until it is loaded.
pub fn cover(
    kind: Kind,
    file: &Path,
    corner: Pixels,
    place: (f32, f32),
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let scale = window.scale_factor();
    let pixels = |length: f32| (length * scale).round().max(1.) as u32;
    let view = window.current_view();
    let picture = get(kind, file, (pixels(place.0), pixels(place.1)), view, cx);
    let opacity = picture.as_ref().map_or(0., |p| p.opacity);
    if opacity > 0. && opacity < 1. {
        window.request_animation_frame();
    }
    div()
        .relative()
        .w(px(place.0))
        .h(px(place.1))
        .rounded(corner)
        .when(opacity < 1., |s| s.bg(theme::control()))
        .children(picture.map(|picture| {
            div()
                .absolute()
                .size_full()
                .opacity(opacity)
                .child(paint(picture.image, 0, corner))
        }))
}

/// Fills the element with an image.
pub fn paint(image: Arc<RenderImage>, frame: usize, corner: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            let _ = window.paint_image(area, area, Corners::all(corner), image, frame, false);
        },
    )
    .absolute()
    .size_full()
}
