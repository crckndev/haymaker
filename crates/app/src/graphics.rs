//! The graphics device that decodes video, and the small player behind a hovered clip.

use crate::store::prefs;
use gpu::Gpu;
use gpui::*;
use gpui_renderer_d3d11::{adapter_luid, clear_external_image, set_external_image};
use library::Clip;
use media::{Event, MS, Player, PlayerOptions, VideoReader};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Graphics {
    gpu: Option<Gpu>,
    hover: Option<Hover>,
}

impl Global for Graphics {}

/// The device to decode with. It has to be on the GPU that draws the window.
pub fn gpu(cx: &mut App) -> Option<Gpu> {
    let graphics = cx.default_global::<Graphics>();
    if graphics.gpu.is_none() {
        graphics.gpu = adapter_luid().and_then(|id| Gpu::for_luid(id).ok());
    }
    graphics.gpu.clone()
}

/// Sets the device up and has Windows load its video decoder in the background, so that the
/// first clip opens as fast as the ones after it.
pub fn prepare(newest: Option<PathBuf>, cx: &mut App) {
    let ready = cx.background_executor().spawn(async move {
        let gpu = adapter_luid().and_then(|id| Gpu::for_luid(id).ok())?;
        if let Some(file) = newest {
            let _ = VideoReader::open(&gpu, &file).and_then(|mut reader| reader.read());
        }
        Some(gpu)
    });
    cx.spawn(async move |cx| {
        let gpu = ready.await;
        cx.update(|cx| {
            let graphics = cx.default_global::<Graphics>();
            graphics.gpu = graphics.gpu.take().or(gpu);
        });
    })
    .detach();
}

/// An image whose pixels a player supplies.
pub struct Screen {
    pub image: Arc<RenderImage>,
}

impl Screen {
    pub fn new() -> Self {
        let dark = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]));
        Self {
            image: Arc::new(RenderImage::new(vec![image::Frame::new(dark)])),
        }
    }

    /// Shows a shared texture from now on. Works from any thread.
    pub fn show(image: ImageId, texture: isize) -> Option<String> {
        set_external_image(image, texture)
            .err()
            .map(|e| e.to_string())
    }

    /// Lets go of the textures, after `player` has been stopped in the background: stopping
    /// waits for its threads, which the window should not.
    pub fn close<T: Send + 'static>(self, player: T, cx: &mut App) {
        let id = self.image.id;
        crate::pictures::free(self.image, cx);
        cx.background_executor()
            .spawn(async move {
                drop(player);
                clear_external_image(id);
            })
            .detach();
    }
}

/// The clip under the mouse.
struct Hover {
    clip: i64,
    view: EntityId,
    since: Instant,
    playing: Option<(Player, Screen)>,
    arrived: bool,
    /// How far across the picture the mouse is, while it scrubs.
    scrub: Option<f32>,
    range: (i64, i64),
}

/// What a hovered card shows instead of its poster.
pub struct Hovered {
    pub video: Option<Arc<RenderImage>>,
    pub scrub: Option<f32>,
    /// How much of the clip has played.
    pub part: f32,
}

pub fn hovered(clip: i64, cx: &App) -> Option<Hovered> {
    let hover = cx.try_global::<Graphics>()?.hover.as_ref()?;
    if hover.clip != clip {
        return None;
    }
    let playing = hover.playing.as_ref().filter(|_| hover.arrived);
    let length = (hover.range.1 - hover.range.0).max(1) as f32;
    let part = playing.map_or(0., |(player, _)| {
        (player.position() - hover.range.0) as f32 / length
    });
    Some(Hovered {
        video: playing.map(|(_, screen)| screen.image.clone()),
        scrub: hover.scrub,
        part,
    })
}

/// The mouse came onto a clip. After a moment it starts to play, without sound.
pub fn enter(clip: &Clip, size: (u32, u32), view: EntityId, cx: &mut App) {
    if hovered(clip.id, cx).is_some() {
        return;
    }
    leave(None, cx);
    let (from, to) = clip.kept();
    let range = (i64::from(from) * MS, i64::from(to) * MS);
    let id = clip.id;
    let since = Instant::now();
    cx.default_global::<Graphics>().hover = Some(Hover {
        clip: id,
        view,
        since,
        playing: None,
        arrived: false,
        scrub: None,
        range,
    });
    cx.notify(view);
    if !prefs(cx).window.hover_play || clip.kind == library::Kind::Screenshot {
        return;
    }
    let file = clip.file.clone();
    let timer = cx.background_executor().timer(Duration::from_millis(260));
    cx.spawn(async move |cx| {
        timer.await;
        cx.update(|cx| {
            let current = cx.default_global::<Graphics>().hover.as_ref();
            if current.is_none_or(|hover| hover.since != since) || !file.is_file() {
                return;
            }
            let Some(gpu) = gpu(cx) else {
                return;
            };
            let screen = Screen::new();
            let image = screen.image.id;
            let (send, mut events) = futures::channel::mpsc::unbounded();
            let options = PlayerOptions {
                file,
                tracks: Vec::new(),
                range,
                size,
                silent: true,
            };
            let player = Player::open(&gpu, options, move |event| {
                if let Event::Picture(texture) = event {
                    let _ = Screen::show(image, texture);
                    let _ = send.unbounded_send(());
                }
            });
            player.play();
            if let Some(hover) = &mut cx.default_global::<Graphics>().hover {
                hover.playing = Some((player, screen));
            }
            cx.spawn(async move |cx| {
                use futures::StreamExt;
                while events.next().await.is_some() {
                    cx.update(|cx| {
                        let hover = cx.default_global::<Graphics>().hover.as_mut();
                        let Some(hover) = hover.filter(|hover| hover.since == since) else {
                            return;
                        };
                        hover.arrived = true;
                        if let Some((player, _)) = &hover.playing
                            && !player.is_playing()
                        {
                            // Again from the start.
                            player.play();
                        }
                        let view = hover.view;
                        cx.notify(view);
                    });
                }
            })
            .detach();
        });
    })
    .detach();
}

/// The mouse left a clip, or every clip when `clip` is `None`.
pub fn leave(clip: Option<i64>, cx: &mut App) {
    let graphics = cx.default_global::<Graphics>();
    if clip.is_some_and(|clip| graphics.hover.as_ref().is_none_or(|h| h.clip != clip)) {
        return;
    }
    if let Some(hover) = graphics.hover.take() {
        if let Some((player, screen)) = hover.playing {
            screen.close(player, cx);
        }
        cx.notify(hover.view);
    }
}

/// Scrubs through the hovered clip, or lets it play again.
pub fn scrub(clip: i64, at: Option<f32>, cx: &mut App) {
    let Some(hover) = &mut cx.default_global::<Graphics>().hover else {
        return;
    };
    if hover.clip == clip && hover.scrub != at {
        hover.scrub = at;
        let view = hover.view;
        cx.notify(view);
    }
}
