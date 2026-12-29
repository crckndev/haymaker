//! Makes a library of sample clips, so the interface can be worked on without real recordings.
//! Everything in them is generated: no game footage, no real names.

mod scene;
mod sound;

use encode::nvenc::{Nvenc, pictures as in_flight};
use encode::{Packet, Settings};
use gpu::{Converter, Gpu, Method};
use library::{Game, Kind, Library, Marker, NewClip, NewMatch, Outcome, Track, TrackKind};
use scene::{Place, Scene, Story};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const SIZE: (u32, u32) = (1920, 1080);
const FPS: u32 = 60;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["stills", folder] => stills(folder),
        ["library", folder] => make_library(Path::new(folder)),
        ["refresh", folder] => refresh(Path::new(folder)),
        _ => {
            println!(
                "samples stills FOLDER\nsamples library FOLDER    (an empty one)\nsamples refresh FOLDER    (new sound and small pictures)"
            );
            Ok(())
        }
    }
}

struct Sample {
    title: &'static str,
    detail: &'static str,
    weapon: Option<&'static str>,
    seconds: f32,
    /// When something happens, and what.
    events: &'static [(f32, &'static str)],
}

struct Session {
    game: Game,
    map: &'static str,
    place: Place,
    outcome: Outcome,
    score: Option<(u32, u32)>,
    minutes_ago: i64,
    clips: &'static [Sample],
}

const fn clip(
    title: &'static str,
    detail: &'static str,
    weapon: Option<&'static str>,
    seconds: f32,
    events: &'static [(f32, &'static str)],
) -> Sample {
    Sample {
        title,
        detail,
        weapon,
        seconds,
        events,
    }
}

const MIRAGE: &[Sample] = &[
    clip(
        "Ace",
        "round 14",
        Some("AK-47"),
        24.0,
        &[
            (5.2, "Kill"),
            (8.1, "Headshot"),
            (10.9, "Kill"),
            (14.6, "Headshot"),
            (18.3, "Kill"),
        ],
    ),
    clip(
        "Triple kill",
        "round 6",
        Some("M4A1-S"),
        16.0,
        &[(4.8, "Kill"), (7.3, "Headshot"), (10.6, "Kill")],
    ),
    clip(
        "Knife kill",
        "round 19",
        Some("Knife"),
        10.0,
        &[(6.2, "Kill")],
    ),
    clip(
        "Double kill",
        "round 21",
        Some("AWP"),
        12.0,
        &[(4.4, "Kill"), (7.9, "Headshot")],
    ),
];
const CLUBHOUSE: &[Sample] = &[
    clip(
        "Double kill",
        "round 2",
        Some("R4-C"),
        14.0,
        &[(5.0, "Kill"), (8.8, "Headshot")],
    ),
    clip(
        "Headshot",
        "round 5",
        Some("MP5"),
        9.0,
        &[(5.1, "Headshot")],
    ),
    clip("Saved with F9", "round 7", None, 15.0, &[]),
];
const ISLAND: &[Sample] = &[
    clip(
        "Final elimination",
        "1st of 100",
        Some("Pump Shotgun"),
        18.0,
        &[(12.4, "Elimination")],
    ),
    clip(
        "Double elimination",
        "14 left",
        Some("Assault Rifle"),
        12.0,
        &[(4.1, "Elimination"), (7.6, "Elimination")],
    ),
];
const ANCIENT: &[Sample] = &[
    clip(
        "Quad kill",
        "round 11",
        Some("AWP"),
        20.0,
        &[
            (4.6, "Kill"),
            (7.7, "Headshot"),
            (11.2, "Kill"),
            (15.0, "Kill"),
        ],
    ),
    clip(
        "Headshot",
        "round 3",
        Some("Desert Eagle"),
        8.0,
        &[(4.7, "Headshot")],
    ),
];
const INFERNO: &[Sample] = &[
    clip(
        "Triple kill",
        "round 9",
        Some("Galil AR"),
        15.0,
        &[(4.2, "Kill"), (7.0, "Kill"), (9.8, "Headshot")],
    ),
    clip(
        "Ace",
        "round 22",
        Some("M4A4"),
        22.0,
        &[
            (4.9, "Headshot"),
            (7.4, "Kill"),
            (10.0, "Kill"),
            (13.1, "Headshot"),
            (16.8, "Kill"),
        ],
    ),
    clip("Saved with F9", "round 24", None, 12.0, &[]),
];

fn sessions() -> Vec<Session> {
    let cs2 = |map, place, outcome, score, minutes_ago, clips| Session {
        game: Game::CounterStrike2,
        map,
        place,
        outcome,
        score: Some(score),
        minutes_ago,
        clips,
    };
    vec![
        cs2(
            "Inferno",
            Place::Inferno,
            Outcome::Won,
            (13, 11),
            2 * 1440 + 205,
            INFERNO,
        ),
        cs2(
            "Ancient",
            Place::Ancient,
            Outcome::Lost,
            (8, 13),
            1440 + 96,
            ANCIENT,
        ),
        Session {
            game: Game::Fortnite,
            map: "Battle Royale",
            place: Place::Island,
            outcome: Outcome::Won,
            score: None,
            minutes_ago: 214,
            clips: ISLAND,
        },
        Session {
            game: Game::RainbowSixSiege,
            map: "Clubhouse",
            place: Place::Clubhouse,
            outcome: Outcome::Lost,
            score: Some((3, 4)),
            minutes_ago: 108,
            clips: CLUBHOUSE,
        },
        cs2("Mirage", Place::Mirage, Outcome::Won, (13, 9), 26, MIRAGE),
    ]
}

/// Goes through every clip with its number, its match, and what happens in it.
fn each_clip(mut act: impl FnMut(u32, &Session, &Sample, &Story) -> Result<()>) -> Result<()> {
    let mut number = 0;
    for session in sessions() {
        for sample in session.clips {
            number += 1;
            let kills: Vec<f32> = sample.events.iter().map(|e| e.0).collect();
            let story = Story {
                place: session.place,
                seed: number as f32 * 1.7,
                kills: &kills,
                knife: sample.weapon == Some("Knife"),
            };
            act(number, &session, sample, &story)?;
        }
    }
    Ok(())
}

fn make_library(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    if std::fs::read_dir(folder)?.next().is_some() {
        return Err("the folder is not empty".into());
    }
    let gpu = first_gpu()?;
    let mut library = Library::open(folder)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
    let track = |stream, kind, name: &str| Track {
        kind,
        name: name.into(),
        stream,
        muted: false,
        volume: 1.,
    };
    let tracks = [
        track(0, TrackKind::Mix, "Everything"),
        track(1, TrackKind::Game, "Game"),
        track(2, TrackKind::Voice, "Discord"),
        track(3, TrackKind::Mic, "Mic"),
    ];
    let mut current = (0, 0);
    each_clip(|number, session, sample, story| {
        if current.0 != session.minutes_ago {
            let play = library.add_match(&NewMatch {
                game: session.game.clone(),
                map: Some(session.map),
                outcome: Some(session.outcome),
                score: session.score,
                started: now - session.minutes_ago * 60,
                session: None,
            })?;
            current = (session.minutes_ago, play);
        }
        let name = format!("{number:02}.mp4");
        let file = folder.join(&name);
        render(&gpu, story, sample.seconds, &file)?;
        pack(story, sample.seconds, &file)?;
        preview(&gpu, story, sample.seconds, &file)?;
        let markers: Vec<Marker> = sample
            .events
            .iter()
            .map(|&(at, label)| Marker {
                at_ms: (at * 1000.0) as u32,
                label: label.into(),
            })
            .collect();
        library.add_clip(
            current.1,
            &NewClip {
                title: sample.title,
                detail: Some(sample.detail),
                weapon: sample.weapon,
                file: Path::new(&name),
                length_ms: (sample.seconds * 1000.0) as u32,
                size: SIZE,
                markers: &markers,
                tracks: &tracks,
                kind: if sample.events.is_empty() {
                    Kind::Saved
                } else {
                    Kind::Auto
                },
                created: now - session.minutes_ago * 60 + i64::from(number) * 40,
                fps: FPS,
                bytes: std::fs::metadata(&file)?.len(),
            },
        )?;
        println!("{name}  {} on {}", sample.title, session.map);
        Ok(())
    })
}

/// Makes the sound and the small pictures again, and keeps the video.
fn refresh(folder: &Path) -> Result<()> {
    let gpu = first_gpu()?;
    each_clip(|number, _, sample, story| {
        let file = folder.join(format!("{number:02}.mp4"));
        let mut extract = Command::new("ffmpeg");
        extract.args(["-v", "error", "-y", "-i"]).arg(&file);
        run(extract
            .args(["-map", "0:v", "-c", "copy"])
            .arg(file.with_extension("h264")))?;
        pack(story, sample.seconds, &file)?;
        preview(&gpu, story, sample.seconds, &file)?;
        println!("{}", file.display());
        Ok(())
    })
}

fn preview(gpu: &Gpu, story: &Story, seconds: f32, file: &Path) -> Result<()> {
    let poster_at = story.kills.last().map_or(seconds * 0.4, |kill| kill - 0.05);
    let length = (seconds * 1000.0) as i64 * media::MS;
    media::make_preview(gpu, file, length, (poster_at * 1e7) as i64, 4)?;
    Ok(())
}

fn run(command: &mut Command) -> Result<()> {
    if command.status()?.success() {
        Ok(())
    } else {
        Err("ffmpeg failed".into())
    }
}

/// Renders and encodes the video of one clip.
fn render(gpu: &Gpu, story: &Story, seconds: f32, file: &Path) -> Result<()> {
    let video = file.with_extension("h264");
    let scene = Scene::new(gpu, SIZE)?;
    let mut converter = Converter::new(gpu, Method::Pixel, SIZE, SIZE)?;
    let pictures = (0..in_flight(120))
        .map(|_| converter.create_output(SIZE.0, SIZE.1))
        .collect::<gpu::Result<_>>()?;
    let settings = Settings {
        width: SIZE.0,
        height: SIZE.1,
        fps: FPS,
        bitrate: 14_000_000,
        max_bitrate: 24_000_000,
    };
    let mut out = BufWriter::new(std::fs::File::create(&video)?);
    let mut failed = None;
    let sink = |packet: Packet| {
        if let Err(error) = out.write_all(packet.data) {
            failed = Some(error);
        }
    };
    let mut encoder = Nvenc::new(gpu, &settings, 4, pictures, sink)?;
    for frame in 0..(seconds * FPS as f32) as u64 {
        let index = loop {
            match encoder.acquire(None)? {
                Some(index) => break index,
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        };
        scene.draw(story, frame as f32 / FPS as f32);
        converter.convert(&scene.texture, SIZE, encoder.picture(index))?;
        encoder.submit(index, frame)?;
    }
    encoder.finish()?;
    if let Some(error) = failed {
        return Err(error.into());
    }
    out.flush()?;
    Ok(())
}

/// Puts the video and its sound into one file: everything mixed first, then each source.
fn pack(story: &Story, seconds: f32, file: &Path) -> Result<()> {
    let video = file.with_extension("h264");
    let tracks = sound::make(story, seconds);
    let mut command = Command::new("ffmpeg");
    command
        .args(["-v", "error", "-y", "-r", "60", "-i"])
        .arg(&video);
    let mut parts = vec![video.clone()];
    for (name, samples) in ["mix", "game", "voice", "mic"].iter().zip(&tracks) {
        let path = file.with_extension(format!("{name}.wav"));
        sound::write_wav(&path, samples)?;
        command.arg("-i").arg(&path);
        parts.push(path);
    }
    command.args([
        "-map", "0:v", "-map", "1:a", "-map", "2:a", "-map", "3:a", "-map", "4:a",
    ]);
    command
        .args([
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-movflags",
            "+faststart",
        ])
        .arg(file);
    run(&mut command)?;
    for part in parts {
        std::fs::remove_file(part)?;
    }
    Ok(())
}

fn first_gpu() -> Result<Gpu> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))? };
    Ok(Gpu::for_adapter(&unsafe { factory.EnumAdapters1(0)? })?)
}

/// One picture of every place, to judge the look before rendering minutes of video.
fn stills(folder: &str) -> Result<()> {
    let gpu = first_gpu()?;
    let size = (960, 540);
    let scene = Scene::new(&gpu, size)?;
    let places = [
        Place::Mirage,
        Place::Ancient,
        Place::Inferno,
        Place::Clubhouse,
        Place::Island,
    ];
    for (index, place) in places.into_iter().enumerate() {
        let story = Story {
            place,
            seed: 1.0 + index as f32 * 2.7,
            kills: &[4.0, 6.0],
            knife: false,
        };
        for (name, time) in [("walk", 1.7), ("kill", 4.04)] {
            scene.draw(&story, time);
            let path = format!("{folder}/{place:?}-{name}.jpg");
            image::save_buffer(
                &path,
                &read(&gpu, &scene.texture, size)?,
                size.0,
                size.1,
                image::ColorType::Rgb8,
            )?;
        }
    }
    Ok(())
}

fn read(gpu: &Gpu, texture: &ID3D11Texture2D, size: (u32, u32)) -> Result<Vec<u8>> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    let (mut staging, mut map) = (None, D3D11_MAPPED_SUBRESOURCE::default());
    let mut rgb = Vec::new();
    unsafe {
        texture.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        gpu.device
            .CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging: ID3D11Texture2D = staging.ok_or("staging")?;
        gpu.context.CopyResource(&staging, texture);
        gpu.context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        for y in 0..size.1 {
            let line = map.pData.cast::<u8>().add((y * map.RowPitch) as usize);
            let line = std::slice::from_raw_parts(line, size.0 as usize * 4);
            rgb.extend(
                line.as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|&[b, g, r, _]| [r, g, b]),
            );
        }
        gpu.context.Unmap(&staging, 0);
    }
    Ok(rgb)
}
