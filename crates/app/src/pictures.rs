//! Loads posters and scrub strips in the background and forgets the ones used longest ago.

use crate::root::Root;
use crate::theme;
use gpui::{Context, RenderImage, Window};
use image::imageops::{FilterType, crop_imm, resize};
use image::{Frame, RgbaImage};
use library::Clip;
use media::{Preview, STRIP_FRAMES, STRIP_SIZE};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Poster,
    /// Many small pictures of one clip, for scrubbing.
    Strip,
}

/// Enough posters for the largest screens, and a few clips to scrub through.
const LIMITS: [(Kind, usize); 2] = [(Kind::Poster, 80), (Kind::Strip, 3)];

struct Slot {
    /// `None` until loaded, and for good when the file cannot be read.
    image: Option<Arc<RenderImage>>,
    /// The size it was last asked for, in screen pixels.
    size: (u32, u32),
    loading: bool,
    since: Instant,
    used: u64,
}

#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    /// Rises to 1 right after loading.
    pub opacity: f32,
}

#[derive(Default)]
pub struct Pictures {
    slots: HashMap<(Kind, i64), Slot>,
    replaced: Vec<Arc<RenderImage>>,
    clock: u64,
}

impl Pictures {
    /// Returns the picture if it is there, and loads it otherwise. `size` is in screen pixels,
    /// because shrinking pictures while drawing makes them grainy.
    pub fn get(
        &mut self,
        kind: Kind,
        clip: &Clip,
        size: (u32, u32),
        cx: &mut Context<Root>,
    ) -> Option<Picture> {
        self.clock += 1;
        let clock = self.clock;
        let slot = self.slots.entry((kind, clip.id)).or_insert_with(|| Slot {
            image: None,
            size: (0, 0),
            loading: false,
            since: Instant::now(),
            used: clock,
        });
        slot.used = clock;
        let fits = slot.size == size || (kind == Kind::Strip && slot.size != (0, 0));
        if !fits && !slot.loading {
            slot.size = size;
            slot.loading = true;
            load(kind, clip, size, cx);
        }
        let opacity = match kind {
            Kind::Poster => theme::progress(slot.since, theme::FADE),
            // Takes the place of a poster that is already there.
            Kind::Strip => 1.,
        };
        let image = slot.image.clone()?;
        Some(Picture { image, opacity })
    }

    /// Frees a picture at the start of the next frame.
    pub fn free(&mut self, image: Arc<RenderImage>) {
        self.replaced.push(image);
    }

    /// Frees replaced pictures and those beyond the limits.
    pub fn trim(&mut self, window: &mut Window) {
        for image in self.replaced.drain(..) {
            let _ = window.drop_image(image);
        }
        for (kind, limit) in LIMITS {
            let held = self
                .slots
                .iter()
                .filter(|(key, slot)| key.0 == kind && !slot.loading);
            let mut held: Vec<_> = held.map(|(key, slot)| (slot.used, *key)).collect();
            if held.len() <= limit {
                continue;
            }
            held.sort_unstable_by_key(|entry| entry.0);
            for (_, key) in &held[..held.len() - limit] {
                if let Some(image) = self.slots.remove(key).and_then(|slot| slot.image) {
                    let _ = window.drop_image(image);
                }
            }
        }
    }
}

fn load(kind: Kind, clip: &Clip, size: (u32, u32), cx: &mut Context<Root>) {
    let id = clip.id;
    let files = Preview::for_clip(&clip.file);
    let work = cx.background_executor().spawn(async move {
        match kind {
            Kind::Poster => load_poster(files.poster, size),
            Kind::Strip => load_strip(files.strip),
        }
    });
    cx.spawn(async move |root, cx| {
        let image = work.await;
        let _ = root.update(cx, |root, cx| {
            let pictures = &mut root.pictures;
            let Some(slot) = pictures.slots.get_mut(&(kind, id)) else {
                return;
            };
            slot.loading = false;
            match slot.image.take() {
                Some(old) => pictures.replaced.push(old),
                None => slot.since = Instant::now(),
            }
            slot.image = image.map(Arc::new);
            cx.notify();
        });
    })
    .detach();
}

fn read(path: PathBuf) -> Option<RgbaImage> {
    let bytes = std::fs::read(path).ok()?;
    let mut picture = image::load_from_memory(&bytes).ok()?.into_rgba8();
    // The renderer wants blue first.
    picture.pixels_mut().for_each(|p| p.0.swap(0, 2));
    Some(picture)
}

fn load_poster(path: PathBuf, size: (u32, u32)) -> Option<RenderImage> {
    let picture = resize(&read(path)?, size.0, size.1, FilterType::CatmullRom);
    Some(RenderImage::new(vec![Frame::new(picture)]))
}

fn load_strip(path: PathBuf) -> Option<RenderImage> {
    let sheet = read(path)?;
    let (width, height) = STRIP_SIZE;
    let columns = (sheet.width() / width).max(1);
    let frames = (0..STRIP_FRAMES).map(|index| {
        let (x, y) = (index % columns * width, index / columns * height);
        Frame::new(crop_imm(&sheet, x, y, width, height).to_image())
    });
    Some(RenderImage::new(frames.collect::<Vec<_>>()))
}
