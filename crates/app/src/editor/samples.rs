//! Shows what every filter, effect, transition and title looks like, on the user's own footage.

use super::files::drawable;
use super::titles;
use crate::{graphics, pictures};
use edit::model::*;
use edit::model::{Fill, Text, TextStyle};
use edit::{Canvas, Renderer};
use futures::StreamExt;
use futures::channel::mpsc::UnboundedSender;
use gpui::*;
use image::RgbaImage;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

const SIZE: (u32, u32) = (216, 122);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sample {
    /// `usize::MAX` is the footage without a filter.
    Filter(usize),
    Effect(usize),
    Transition(usize),
    Title(usize),
    Caption(usize),
}

/// What the samples are drawn on.
#[derive(Clone, Debug, PartialEq)]
pub struct Footage {
    pub file: PathBuf,
    pub size: (u32, u32),
    pub full: Time,
    pub at: Time,
}

#[derive(Default)]
pub struct Samples {
    images: HashMap<Sample, Arc<RenderImage>>,
    footage: Option<Footage>,
    task: Option<Task<()>>,
}

impl Samples {
    pub fn get(&self, sample: Sample) -> Option<Arc<RenderImage>> {
        self.images.get(&sample).cloned()
    }

    /// Draws all samples in the background, unless they already show this footage.
    pub fn make(&mut self, footage: Option<Footage>, cx: &mut Context<Self>) {
        let known = self.footage.as_ref().map(|f| &f.file) == footage.as_ref().map(|f| &f.file);
        if self.task.is_some() && known {
            return;
        }
        let Some(gpu) = graphics::gpu(cx) else {
            return;
        };
        self.footage = footage.clone();
        let (send, mut made) = futures::channel::mpsc::unbounded();
        let work = cx.background_executor().spawn(async move {
            let _ = draw_all(&gpu, footage.as_ref(), &send);
        });
        self.task = Some(cx.spawn(async move |samples, cx| {
            let _work = work;
            // Several at once, so the window is not drawn for every single one.
            while let Some(first) = made.next().await {
                let mut ready = vec![first];
                while let Ok(more) = made.try_recv() {
                    ready.push(more);
                }
                let told = samples.update(cx, |samples: &mut Self, cx| {
                    for (sample, picture) in ready {
                        let old = samples.images.insert(sample, drawable(vec![picture]));
                        if let Some(image) = old {
                            pictures::free(image, cx)
                        }
                    }
                    cx.notify();
                });
                if told.is_err() {
                    break;
                }
                let pause = cx
                    .background_executor()
                    .timer(std::time::Duration::from_millis(60));
                pause.await;
            }
        }));
    }

    pub fn free(&mut self, cx: &mut App) {
        self.task = None;
        self.images
            .drain()
            .for_each(|(_, image)| pictures::free(image, cx));
    }
}

fn draw_all(
    gpu: &gpu::Gpu,
    footage: Option<&Footage>,
    send: &UnboundedSender<(Sample, RgbaImage)>,
) -> gpu::Result<()> {
    let mut renderer = Renderer::new(gpu, SIZE)?;
    let canvas = Canvas::new(gpu, SIZE, false)?;
    let titles = 0..titles::titles().len();
    let captions = 0..titles::captions().len();
    let all = std::iter::once(Sample::Filter(usize::MAX))
        .chain(titles.map(Sample::Title))
        .chain((0..Filter::ALL.len()).map(Sample::Filter))
        .chain((0..EffectKind::ALL.len()).map(Sample::Effect))
        .chain(captions.map(Sample::Caption))
        .chain((0..TransitionKind::ALL.len()).map(Sample::Transition));
    for sample in all {
        let (project, time) = scene(sample, footage);
        renderer.draw(&project, time, &canvas.target, SIZE)?;
        if send.unbounded_send((sample, canvas.read(gpu)?)).is_err() {
            break;
        }
    }
    Ok(())
}

/// A tiny project that shows one thing, and the moment at which it shows best.
fn scene(sample: Sample, footage: Option<&Footage>) -> (Project, Time) {
    let mut project = Project {
        width: 1920,
        height: 1080,
        ..Default::default()
    };
    let picture = |at: Time| Item {
        length: 2 * SECOND,
        content: match footage {
            Some(footage) => Content::Video(Video {
                file: footage.file.clone(),
                size: footage.size,
                full: footage.full,
                from: at,
                span: 2 * SECOND,
                freeze: true,
                ..Default::default()
            }),
            None => Content::Shape(Shape {
                fill: Some(Fill::Gradient(
                    Color::hex(0x31456b),
                    Color::hex(0xb8704a),
                    60.,
                )),
                ..Default::default()
            }),
        },
        place: Place {
            fit: Fit::Cover,
            scale: Value::fixed(if footage.is_some() { 1. } else { 4. }),
            stretch: if footage.is_some() { 1. } else { 1.8 },
            ..Default::default()
        },
        ..Default::default()
    };
    let at = footage.map_or(0, |f| f.at);
    let mut item = picture(at);
    let mut time = SECOND;
    match sample {
        Sample::Filter(index) => {
            item.look = Look {
                filter: Filter::ALL.get(index).copied(),
                filter_amount: 1.,
                ..Default::default()
            }
        }
        Sample::Effect(index) => {
            let kind = EffectKind::ALL[index];
            let mut effect = Effect::new(kind);
            effect.amount = Value::fixed(match kind {
                EffectKind::Pixelate | EffectKind::Posterize | EffectKind::Blur => 0.45,
                EffectKind::ChromaKey => 0.6,
                _ => 0.75,
            });
            if kind == EffectKind::ChromaKey {
                effect.color = Color::hex(0x5b8fd0);
            }
            item.effects.push(effect);
            // Moments in which the ones that come and go are there.
            time = match kind {
                EffectKind::Flash => 160_000,
                EffectKind::Strobe | EffectKind::Pulse => 60_000,
                EffectKind::Spin => 350_000,
                EffectKind::SlowZoom => 1_900_000,
                _ => SECOND,
            };
        }
        Sample::Transition(index) => {
            let mut second =
                picture(footage.map_or(0, |f| (f.at + f.full / 2) % (f.full - 2 * SECOND).max(1)));
            if footage.is_none() {
                second.look.temperature = -1.;
            }
            second.transition = Some(Transition {
                kind: TransitionKind::ALL[index],
                length: SECOND,
            });
            project.append(item, 0);
            project.append(second, 0);
            // A little before the middle, where most of them are easiest to recognize.
            // Those that go through one color show nothing else in their middle.
            let early = matches!(
                TransitionKind::ALL[index],
                TransitionKind::ToBlack | TransitionKind::ToWhite
            );
            return (project, 2 * SECOND - if early { 210_000 } else { 60_000 });
        }
        Sample::Title(_) | Sample::Caption(_) => {
            item.look.exposure = -0.55;
            item.look.saturation = -0.35;
            let mut text = Item {
                length: 2 * SECOND,
                ..Default::default()
            };
            let content = if let Sample::Title(index) = sample {
                let title = titles::titles().swap_remove(index);
                Text {
                    text: title.text.into(),
                    words: Vec::new(),
                    style: title.style,
                }
            } else {
                let Sample::Caption(index) = sample else {
                    unreachable!()
                };
                let style = titles::captions().swap_remove(index).1;
                let word = |from: Time, text: &str| Word {
                    from,
                    to: from + SECOND / 2,
                    text: text.into(),
                };
                Text {
                    text: "one more left".into(),
                    words: vec![
                        word(SECOND / 4, "one"),
                        word(SECOND * 3 / 4, "more"),
                        word(SECOND * 5 / 4, "left"),
                    ],
                    style,
                }
            };
            // Larger than on a real canvas, because the sample is so small.
            let widest = content
                .text
                .lines()
                .map(|l| l.chars().count())
                .max()
                .unwrap_or(1) as f32;
            let fits = 1.05 / (widest * content.style.size * (0.62 + content.style.spacing));
            text.place.scale = Value::fixed(fits.clamp(0.8, 2.2));
            text.content = Content::Text(Text {
                style: TextStyle {
                    width: 3.,
                    ..content.style
                },
                ..content
            });
            project.add(text, None);
        }
    }
    // The footage lies below everything else.
    item.id = project.new_id();
    let track = project.add_track(usize::MAX);
    project.tracks[track].items.push(item);
    (project, time)
}
