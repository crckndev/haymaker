//! Exports real footage and checks the finished file. Needs `CLIP`, a video of ten seconds or
//! more with sound, and `OUT`, a folder.

use edit::model::*;
use edit::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};

fn gpu() -> gpu::Gpu {
    let main = unsafe { MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY) };
    gpu::Gpu::for_monitor(main).unwrap()
}

fn paths() -> (PathBuf, PathBuf) {
    let get =
        |name| PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("{name} is not set")));
    let out: PathBuf = get("OUT");
    std::fs::create_dir_all(&out).unwrap();
    (get("CLIP"), out)
}

/// Two pieces of the clip with a transition, one of them slow, a title and a sound effect.
fn sample() -> Project {
    let (file, _) = paths();
    let info = probe(&file).unwrap();
    let size = info.video.unwrap().0;
    let streams: Vec<Stream> = (0..info.sounds)
        .map(|index| Stream {
            index,
            volume: 1.,
            muted: index > 0,
            ..Default::default()
        })
        .collect();
    let piece = |from: Time, span: Time, speed: Speed| Item {
        length: speed.length(span),
        content: Content::Video(Video {
            file: file.clone(),
            size,
            full: info.length,
            from,
            span,
            speed,
            streams: streams.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut project = Project {
        width: 1920,
        height: 1080,
        fps: 60,
        ..Default::default()
    };
    project.add(piece(SECOND, 3 * SECOND, Speed::even(1.)), None);
    let mut second = piece(6 * SECOND, SECOND, Speed::even(0.5));
    second.transition = Some(Transition {
        kind: TransitionKind::ALL[1],
        length: SECOND / 2,
    });
    project.append(second, 0);
    project.add(
        Item {
            start: SECOND,
            length: 2 * SECOND,
            content: Content::Text(Text {
                text: "ACE".into(),
                ..Default::default()
            }),
            ..Default::default()
        },
        None,
    );
    project
}

#[test]
#[ignore = "needs footage"]
fn exports_a_file_of_the_right_length_and_size() {
    let (_, out) = paths();
    let gpu = gpu();
    let project = sample();
    assert_eq!(project.length(), 5 * SECOND);
    let mega = 1 << 20;
    let limit = 4 * mega;
    let fit = fitting(limit, project.length(), 1080, 60);
    let jobs = [
        ("full.mp4", (1920, 1080), 60, Limit::Bitrate(20_000_000)),
        (
            "small.mp4",
            ((fit.0 * 16 / 9) & !1, fit.0),
            fit.1,
            Limit::Size(limit),
        ),
    ];
    for (name, size, fps, limit) in jobs {
        let file = out.join(name);
        let settings = ExportSettings {
            file: file.clone(),
            size,
            fps,
            limit,
            hevc: false,
            range: None,
        };
        let mut last = 0.;
        let report = export(&gpu, &project, &settings, |done| {
            assert!(done >= last || done == 0.);
            last = done;
            true
        })
        .unwrap();
        println!(
            "{name}: {size:?} {fps} fps, {} KB in {:?}",
            report.bytes / 1024,
            report.took
        );
        let info = probe(&file).unwrap();
        assert!(
            (info.length - project.length()).abs() < 60_000,
            "{} long",
            info.length
        );
        assert_eq!(info.sounds, 1, "one mixed sound track");
        assert_eq!(info.video.unwrap().0, size);
        if let Limit::Size(limit) = limit {
            assert!(report.bytes <= limit);
        }
        let wave = waveform(&file, 0).unwrap();
        assert!(wave.iter().any(|&v| v > 20), "there is sound");
    }
    // Cancelling leaves nothing behind.
    let file = out.join("cancelled.mp4");
    let settings = ExportSettings {
        file: file.clone(),
        size: (640, 360),
        fps: 30,
        limit: Limit::Bitrate(2_000_000),
        hevc: false,
        range: None,
    };
    assert!(export(&gpu, &project, &settings, |done| done < 0.3).is_err());
    assert!(!file.exists() && !file.with_extension("part.mp4").exists());
}

#[test]
#[ignore = "needs footage"]
fn previews_at_full_speed() {
    let gpu = gpu();
    let project = Arc::new(sample());
    let (send, events) = channel();
    let options = PreviewOptions {
        size: (1280, 720),
        silent: true,
    };
    let preview = Preview::new(&gpu, options, move |event| {
        let _ = send.send((Instant::now(), event));
    });
    preview.set_project(project.clone());
    std::thread::sleep(Duration::from_millis(700));
    while events.try_recv().is_ok() {}
    let started = Instant::now();
    preview.play();
    let mut pictures = 0;
    loop {
        match events.recv_timeout(Duration::from_secs(9)).unwrap().1 {
            PreviewEvent::Picture(handle) => {
                assert_ne!(handle, 0);
                pictures += 1;
            }
            PreviewEvent::Stopped => break,
            PreviewEvent::Failed(error) => panic!("{error}"),
        }
    }
    let took = started.elapsed().as_secs_f32();
    println!("{pictures} pictures in {took:.2} s");
    assert!((4.9..5.4).contains(&took));
    assert!(pictures > 270, "only {pictures} pictures");
    // Jumping around answers quickly.
    let mut waits = Vec::new();
    for time in [1, 4, 2, 0, 3] {
        while events.try_recv().is_ok() {}
        let asked = Instant::now();
        preview.seek(time * SECOND + 123_456);
        let shown = events.recv_timeout(Duration::from_secs(2)).unwrap().0;
        waits.push((shown - asked).as_millis());
    }
    println!("jumps took {waits:?} ms");
    assert!(!preview.placed().is_empty());
}

/// Cuts the clip in the middle of everything and leaves the result for a closer look.
#[test]
#[ignore = "needs footage"]
fn copies_without_loss() {
    let (file, out) = paths();
    let gpu = gpu();
    let info = probe(&file).unwrap();
    for (name, from, span) in [
        ("copy-key.mp4", 4 * SECOND, 5 * SECOND),
        (
            "copy-between.mp4",
            4 * SECOND + 350_000,
            5 * SECOND + 100_000,
        ),
    ] {
        let video = Video {
            file: file.clone(),
            size: info.video.unwrap().0,
            full: info.length,
            from,
            span,
            streams: vec![Stream::default()],
            ..Default::default()
        };
        let mut project = Project {
            width: 1920,
            height: 1080,
            fps: 60,
            ..Default::default()
        };
        project.append(
            Item {
                length: span,
                content: Content::Video(video),
                ..Default::default()
            },
            0,
        );
        assert!(untouched(&project).is_some());
        let target = out.join(name);
        let settings = ExportSettings {
            file: target.clone(),
            size: (1920, 1080),
            fps: 60,
            limit: Limit::Original,
            hevc: false,
            range: None,
        };
        let report = export(&gpu, &project, &settings, |_| true).unwrap();
        println!(
            "{name}.mp4: {} KB in {:?}",
            report.bytes / 1024,
            report.took
        );
        let made = probe(&target).unwrap();
        assert!((made.length - span).abs() < 40_000, "{} long", made.length);
        assert_eq!(made.sounds, 1);
    }
}
