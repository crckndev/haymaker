//! Draws every filter, effect, transition and title style over a real clip, to look at them.
//! `CLIP=clip.mp4 OUT=folder cargo test -p edit --test looks -- --ignored`

use edit::model::*;
use edit::{Canvas, Renderer};
use gpu::Gpu;
use image::RgbaImage;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};

const SIZE: (u32, u32) = (480, 270);

fn gpu() -> Gpu {
    let main = unsafe { MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY) };
    Gpu::for_monitor(main).unwrap()
}

fn clip(id: u64, from: Time) -> Item {
    let file = std::env::var_os("CLIP")
        .expect("set CLIP to a video")
        .into();
    let video = Video {
        file,
        size: (1920, 1080),
        full: 16 * SECOND,
        from,
        span: 2 * SECOND,
        ..Default::default()
    };
    Item {
        id,
        length: 2 * SECOND,
        content: Content::Video(video),
        ..Default::default()
    }
}

fn project(items: Vec<Item>) -> Project {
    let track = |item| Track {
        items: vec![item],
        ..Default::default()
    };
    Project {
        tracks: items.into_iter().map(track).collect(),
        ..Default::default()
    }
}

/// Puts pictures in rows of `columns` and saves them.
fn sheet(name: &str, columns: u32, pictures: Vec<RgbaImage>) {
    let rows = (pictures.len() as u32).div_ceil(columns);
    let mut sheet = RgbaImage::new(columns * (SIZE.0 + 6), rows * (SIZE.1 + 6));
    for (n, picture) in pictures.iter().enumerate() {
        let n = n as u32;
        let (x, y) = (n % columns * (SIZE.0 + 6), n / columns * (SIZE.1 + 6));
        image::imageops::replace(&mut sheet, picture, x.into(), y.into());
    }
    let folder = std::path::PathBuf::from(std::env::var_os("OUT").expect("set OUT to a folder"));
    let sheet = image::DynamicImage::ImageRgba8(sheet).to_rgb8();
    sheet.save(folder.join(format!("{name}.jpg"))).unwrap();
}

struct Stage {
    gpu: Gpu,
    renderer: Renderer,
    canvas: Canvas,
}

impl Stage {
    fn new() -> Self {
        let gpu = gpu();
        Self {
            renderer: Renderer::new(&gpu, SIZE).unwrap(),
            canvas: Canvas::new(&gpu, SIZE, false).unwrap(),
            gpu,
        }
    }

    fn take(&mut self, project: &Project, time: Time) -> RgbaImage {
        self.renderer
            .draw(project, time, &self.canvas.target, SIZE)
            .unwrap();
        self.canvas.read(&self.gpu).unwrap()
    }
}

#[test]
#[ignore = "makes pictures to look at"]
fn filters_and_effects() {
    let mut stage = Stage::new();
    let mut plain = vec![stage.take(&project(vec![clip(1, 3 * SECOND)]), SECOND / 5)];
    for filter in Filter::ALL {
        let mut item = clip(1, 3 * SECOND);
        item.look = Look {
            filter: Some(filter),
            filter_amount: 1.,
            ..Default::default()
        };
        plain.push(stage.take(&project(vec![item]), SECOND / 5));
    }
    sheet("filters", 5, plain);
    let mut pictures = Vec::new();
    for kind in EffectKind::ALL {
        let mut effect = Effect::new(kind);
        effect.amount = Value::fixed(0.7);
        if kind == EffectKind::ChromaKey || kind == EffectKind::OneColor {
            effect.color = Color::hex(0xc0502a);
        }
        let over = Item {
            id: 2,
            length: 2 * SECOND,
            content: Content::Effect(effect.clone()),
            ..Default::default()
        };
        let mut below = clip(1, 3 * SECOND);
        let items = if kind == EffectKind::ChromaKey {
            below.effects = vec![effect];
            vec![below]
        } else {
            vec![over, below]
        };
        pictures.push(stage.take(&project(items), SECOND / 5));
    }
    sheet("effects", 6, pictures);
}

#[test]
#[ignore = "makes pictures to look at"]
fn transitions() {
    let mut stage = Stage::new();
    let mut pictures = Vec::new();
    for kind in TransitionKind::ALL {
        let mut second = clip(2, 9 * SECOND);
        second.start = 2 * SECOND;
        second.transition = Some(Transition {
            kind,
            length: SECOND,
        });
        let items = vec![clip(1, 3 * SECOND), second];
        let project = Project {
            tracks: vec![Track {
                items,
                ..Default::default()
            }],
            ..Default::default()
        };
        for part in [0.3, 0.5, 0.7] {
            pictures.push(stage.take(&project, 3 * SECOND / 2 + (part * SECOND as f64) as Time));
        }
    }
    sheet("transitions", 9, pictures);
}

#[test]
#[ignore = "makes pictures to look at"]
fn titles_and_shapes() {
    let mut stage = Stage::new();
    let text = |text: &str, style: TextStyle| {
        Content::Text(Text {
            text: text.into(),
            style,
            ..Default::default()
        })
    };
    let big = TextStyle {
        size: 0.22,
        weight: 900,
        ..Default::default()
    };
    let spoken = Text {
        text: "you did not just".into(),
        words: ["you", "did", "not", "just"]
            .iter()
            .enumerate()
            .map(|(n, w)| Word {
                from: n as Time * 100_000,
                to: 0,
                text: (*w).into(),
            })
            .collect(),
        style: TextStyle {
            size: 0.17,
            weight: 900,
            italic: true,
            caps: true,
            outline: Some(Outline {
                color: Color::BLACK,
                width: 0.09,
            }),
            spoken: Some(Spoken {
                color: Color::hex(0x52e05a),
                plate: None,
                grow: 1.,
            }),
            ..Default::default()
        },
    };
    let icon = |name: &str| Shape {
        kind: ShapeKind::Icon(name.into()),
        fill: Some(Fill::Color(Color::hex(0xffd21f))),
        outline: Some(Outline {
            color: Color::BLACK,
            width: 0.05,
        }),
        glow: Some(Glow {
            color: Color::hex(0xff9a00),
            size: 0.3,
        }),
        ..Default::default()
    };
    let contents = vec![
        text(
            "ACE",
            TextStyle {
                fill: Fill::Gradient(Color::hex(0xfff2a8), Color::hex(0xff8a00), 90.),
                outline: Some(Outline {
                    color: Color::hex(0x1a0d00),
                    width: 0.05,
                }),
                ..big.clone()
            },
        ),
        text(
            "neon",
            TextStyle {
                fill: Fill::Color(Color::WHITE),
                glow: Some(Glow {
                    color: Color::hex(0xff2bd6),
                    size: 0.45,
                }),
                shadow: None,
                ..big.clone()
            },
        ),
        text(
            "on a plate",
            TextStyle {
                size: 0.13,
                plate: Some(Plate {
                    color: Color::hex(0xffd21f),
                    padding: 0.35,
                    corner: 0.25,
                }),
                fill: Fill::Color(Color::BLACK),
                shadow: None,
                ..big.clone()
            },
        ),
        Content::Text(spoken),
        text("😂🔥💀", big),
        Content::Shape(icon("skull")),
        Content::Shape(icon("crown")),
        Content::Shape(Shape {
            kind: ShapeKind::Arrow,
            ..icon("skull")
        }),
        Content::Area(Area {
            kind: AreaKind::Magnify,
            amount: 0.4,
            round: true,
            aspect: 1.,
        }),
        Content::Area(Area {
            kind: AreaKind::Pixelate,
            amount: 0.6,
            ..Default::default()
        }),
        Content::Area(Area {
            kind: AreaKind::Spotlight,
            amount: 0.8,
            round: true,
            aspect: 1.,
        }),
        Content::Area(Area::default()),
    ];
    let mut pictures = Vec::new();
    for content in contents {
        let item = Item {
            id: 2,
            length: 2 * SECOND,
            content,
            ..Default::default()
        };
        pictures.push(stage.take(&project(vec![item, clip(1, 3 * SECOND)]), 250_000));
    }
    let mut tall = project(vec![clip(1, 3 * SECOND)]);
    (tall.width, tall.height, tall.background) = (1080, 1920, Background::Blur(0.8));
    let mut renderer = Renderer::new(&stage.gpu, (270, 480)).unwrap();
    let canvas = Canvas::new(&stage.gpu, (270, 480), false).unwrap();
    renderer
        .draw(&tall, 0, &canvas.target, canvas.size)
        .unwrap();
    let tall = image::imageops::resize(
        &canvas.read(&stage.gpu).unwrap(),
        152,
        270,
        image::imageops::FilterType::Triangle,
    );
    pictures.push(tall);
    sheet("titles", 5, pictures);
}
