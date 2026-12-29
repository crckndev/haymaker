//! Plays a real clip without a sound. Needs one that is at least 6 seconds long:
//! `CLIP=clip.mp4 cargo test -p media -- --ignored`

use gpu::Gpu;
use media::{AudioReader, Event, MS, PictureChain, Player, PlayerOptions, VideoReader};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Graphics::Direct3D11::*;

const SECOND: i64 = 1000 * MS;
const SIZE: (u32, u32) = (640, 360);

fn clip() -> PathBuf {
    std::env::var_os("CLIP")
        .expect("set CLIP to a video")
        .into()
}

fn gpu() -> Gpu {
    let main = unsafe {
        windows::Win32::Graphics::Gdi::MonitorFromWindow(
            HWND::default(),
            windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTOPRIMARY,
        )
    };
    Gpu::for_monitor(main).unwrap()
}

fn open(tracks: Vec<(u32, bool)>, range: (i64, i64), silent: bool) -> (Player, Receiver<isize>) {
    let (send, pictures) = channel();
    let options = PlayerOptions {
        file: clip(),
        tracks,
        range,
        size: SIZE,
        silent,
    };
    let player = Player::open(&gpu(), options, move |event| match event {
        Event::Picture(picture) => drop(send.send(picture)),
        Event::Failed(error) => panic!("{error}"),
    });
    (player, pictures)
}

/// The newest picture once no more arrive.
fn settled(pictures: &Receiver<isize>) -> isize {
    let mut last = pictures
        .recv_timeout(Duration::from_secs(5))
        .expect("no picture");
    while let Ok(next) = pictures.recv_timeout(Duration::from_millis(250)) {
        last = next;
    }
    last
}

fn pixels(gpu: &Gpu, picture: isize) -> Vec<u8> {
    unsafe {
        let mut shared: Option<ID3D11Texture2D> = None;
        gpu.device
            .OpenSharedResource(HANDLE(picture as *mut _), &mut shared)
            .unwrap();
        let shared = shared.unwrap();
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        shared.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut copy = None;
        gpu.device
            .CreateTexture2D(&desc, None, Some(&mut copy))
            .unwrap();
        let copy = copy.unwrap();
        gpu.context.CopyResource(&copy, &shared);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        gpu.context
            .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))
            .unwrap();
        let line = |y| {
            let start = map.pData.cast::<u8>().add((y * map.RowPitch) as usize);
            std::slice::from_raw_parts(start, desc.Width as usize * 4)
        };
        let all = (0..desc.Height).flat_map(line).copied().collect();
        gpu.context.Unmap(&copy, 0);
        all
    }
}

/// The picture at `time`, found by reading the file from the start.
fn expected(gpu: &Gpu, time: i64) -> Vec<u8> {
    let mut reader = VideoReader::open(gpu, &clip()).unwrap();
    let mut chain = PictureChain::new(gpu, (reader.width, reader.height), SIZE).unwrap();
    while let Some(decoded) = reader.read().unwrap() {
        if decoded.time + SECOND / 120 >= time {
            return pixels(gpu, chain.show(&decoded).unwrap());
        }
    }
    panic!("the clip is too short");
}

#[test]
#[ignore = "needs a clip"]
fn shows_exactly_the_requested_picture() {
    let gpu = gpu();
    let (player, pictures) = open(Vec::new(), (0, 6 * SECOND), true);
    assert!(
        pixels(&gpu, settled(&pictures)) == expected(&gpu, 0),
        "first picture"
    );
    // Backwards, just ahead, and across a keyframe.
    for time in [
        4 * SECOND + SECOND / 2,
        SECOND + 7 * SECOND / 60,
        SECOND + 9 * SECOND / 60,
        5 * SECOND,
    ] {
        let asked = Instant::now();
        player.seek(time);
        let first = pictures.recv_timeout(Duration::from_secs(5)).unwrap();
        println!(
            "picture at {:.2} s after {:?}",
            time as f64 / 1e7,
            asked.elapsed()
        );
        assert!(
            pixels(&gpu, first) == expected(&gpu, time),
            "picture at {time}"
        );
        assert_eq!(player.position(), time);
    }
    player.peek(2 * SECOND);
    assert!(
        pixels(&gpu, settled(&pictures)) == expected(&gpu, 2 * SECOND),
        "peeked picture"
    );
    assert_eq!(player.position(), 5 * SECOND, "peeking does not move");
    // Playing goes on from the position, not from the picture that was peeked at.
    player.play();
    player.pause();
    let shown = pixels(&gpu, settled(&pictures));
    let near = (0..3).any(|n| shown == expected(&gpu, 5 * SECOND + n * SECOND / 60));
    assert!(near, "back at the position");
}

#[test]
#[ignore = "needs a clip"]
fn plays_every_picture_and_stops_at_the_end() {
    for silent in [true, false] {
        // All tracks are muted, so this opens the sound device but stays inaudible.
        let tracks = vec![(1, true), (2, true), (3, true)];
        let (player, pictures) = open(tracks, (SECOND, 4 * SECOND), silent);
        settled(&pictures);
        let start = Instant::now();
        player.play();
        std::thread::sleep(Duration::from_secs(2));
        let (position, wall) = (player.position() - SECOND, start.elapsed().as_secs_f64());
        let shown = pictures.try_iter().count();
        println!(
            "silent {silent}: {shown} pictures, position {:.3} s after {wall:.3} s",
            position as f64 / 1e7
        );
        assert!(
            (115..=125).contains(&shown),
            "{shown} pictures in 2 seconds"
        );
        assert!(
            (position as f64 / 1e7 - wall).abs() < 0.1,
            "the clock runs at normal speed"
        );
        std::thread::sleep(Duration::from_millis(1400));
        assert!(!player.is_playing());
        assert_eq!(player.position(), 4 * SECOND);
        player.play();
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            player.is_playing() && player.position() < 2 * SECOND,
            "starts over"
        );
        player.pause();
        std::thread::sleep(Duration::from_millis(50));
        let paused = player.position();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(player.position(), paused);
        let closing = Instant::now();
        drop(player);
        println!("closed in {:?}", closing.elapsed());
    }
}

#[test]
#[ignore = "needs a clip"]
fn changes_size_while_playing() {
    let (player, pictures) = open(Vec::new(), (0, 6 * SECOND), true);
    settled(&pictures);
    player.play();
    player.resize(960, 540);
    std::thread::sleep(Duration::from_millis(500));
    let last = pictures.try_iter().last().unwrap();
    assert_eq!(pixels(&gpu(), last).len(), 960 * 540 * 4);
}

/// The first track holds everything, so it can never be the quietest.
#[test]
#[ignore = "needs a clip"]
fn reads_audio_tracks_in_the_file_order() {
    let loudness = |track| {
        let mut reader = AudioReader::open(&clip(), track).unwrap();
        let mut samples = Vec::new();
        while reader.read(&mut samples).unwrap().is_some() {}
        samples.iter().map(|s| f64::from(s * s)).sum::<f64>() / samples.len() as f64
    };
    let all: Vec<f64> = (0..4).map(loudness).collect();
    println!("mean square per track: {all:?}");
    assert!(all[1..].iter().all(|&other| other < all[0]));
    assert!(AudioReader::open(&clip(), 4).is_err());
}

/// Another device shows the pictures. Scaling runs on a part of the GPU that is easy to forget
/// to wait for, and then a picture still changes after it was handed out.
#[test]
#[ignore = "needs a clip"]
fn hands_out_only_finished_pictures() {
    let (own, other) = (gpu(), gpu());
    let mut reader = VideoReader::open(&own, &clip()).unwrap();
    let mut chain = PictureChain::new(&own, (reader.width, reader.height), SIZE).unwrap();
    for jump in [0, 11, 5, 19, 40, 2, 33, 28] {
        reader.seek(jump * SECOND / 10).unwrap();
        for index in 0..12 {
            let picture = chain.show(&reader.read().unwrap().unwrap()).unwrap();
            let first = pixels(&other, picture);
            std::thread::sleep(Duration::from_millis(3));
            assert!(
                first == pixels(&other, picture),
                "picture {index} after {jump}"
            );
        }
    }
}
