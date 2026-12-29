//! Records one game: a thread for pictures and one for sound.

use crate::segments::{Store, StreamInfo, TrackDesc};
use capture::{Limit, ScreenCapture, Source, Ticker, WindowCapture, clock_now};
use detect::loud::Meter;
use encode::{Encoder, Packet};
use gpu::{Converter, Error, Gpu, Method, Result};
use link::TrackKind;
use settings::Encoder as Choice;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromWindow};
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, GetCurrentProcess,
};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow,
};
use windows::core::PCWSTR;

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Is told when it gets loud, with the time on the performance counter.
pub type Loud = Arc<dyn Fn(i64) + Send + Sync>;

#[derive(Clone)]
pub struct Options {
    /// Records a whole screen instead of a window: the one with this name, or the main one.
    pub desktop: Option<Option<String>>,
    pub window: isize,
    pub process: u32,
    /// Height of the recorded picture. `None` keeps the game's own.
    pub height: Option<u32>,
    pub fps: u32,
    /// Bits per second.
    pub bitrate: u32,
    pub encoder: Choice,
    pub cursor: bool,
    pub sound: settings::Sound,
    /// Where the last minutes go, and how many seconds of them are kept.
    pub folder: PathBuf,
    pub kept: u32,
    pub in_memory: bool,
    pub loud: Option<Loud>,
}

/// What both threads and the rest of the program share.
#[derive(Default)]
pub struct Shared {
    /// The files that are being written. Another size of the game's picture starts new ones.
    pub store: Mutex<Option<Arc<Mutex<Store>>>>,
    pub dropped: AtomicU64,
    pub size: Mutex<(u32, u32)>,
    pub encoder: Mutex<String>,
    pub sounds: Mutex<Vec<String>>,
    pub trouble: Mutex<Option<String>>,
    pub mic_muted: AtomicBool,
    pub paused: AtomicBool,
    /// Counts starts of the recording, so the sound knows when to begin anew.
    round: AtomicU32,
    stop: AtomicBool,
    /// Someone wants the next picture as an image.
    pub shot: Mutex<Option<Box<dyn FnOnce(Shot) + Send>>>,
}

/// A single picture of the game, in blue, green, red and nothing.
pub struct Shot {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub struct Session {
    pub shared: Arc<Shared>,
    pub fps: u32,
    threads: Vec<JoinHandle<()>>,
}

impl Session {
    pub fn start(options: Options) -> Self {
        let shared = Arc::new(Shared::default());
        let mut tracks = tracks(&options.sound);
        if options.desktop.is_some() {
            let whole = tracks.iter_mut().filter(|t| t.kind == TrackKind::Game);
            whole.for_each(|track| track.name = "Desktop".into());
        }
        *lock(&shared.sounds) = tracks.iter().map(|t| t.name.clone()).collect();
        let fps = options.fps;
        let start = |name: &str, work: Box<dyn FnOnce() + Send>| {
            std::thread::Builder::new()
                .name(name.into())
                .stack_size(512 * 1024)
                .spawn(work)
        };
        let mut threads = Vec::new();
        let (own, wishes, described) = (shared.clone(), options.clone(), tracks.clone());
        threads.extend(start(
            "pictures",
            Box::new(move || pictures(&wishes, &described, &own)),
        ));
        if !tracks.is_empty() {
            let own = shared.clone();
            threads.extend(start(
                "sound",
                Box::new(move || sounds(&options, &tracks, &own)),
            ));
        }
        Self {
            shared,
            fps,
            threads,
        }
    }

    pub fn store(&self) -> Option<Arc<Mutex<Store>>> {
        lock(&self.shared.store).clone()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        lock(&self.shared.store).take();
    }
}

fn tracks(wanted: &settings::Sound) -> Vec<TrackDesc> {
    let mut tracks = Vec::new();
    if wanted.game {
        tracks.push(TrackDesc {
            kind: TrackKind::Game,
            name: "Game".into(),
            volume: wanted.game_volume,
        });
    }
    if wanted.voice {
        // Each program that runs now gets a track. Without any, the first one may still come.
        let mut names: Vec<String> = sound::programs(&wanted.voice_programs)
            .into_iter()
            .map(|p| p.1)
            .collect();
        names.dedup();
        names.truncate(3);
        if names.is_empty() {
            names.extend(wanted.voice_programs.first().cloned());
        }
        tracks.extend(names.into_iter().map(|program| {
            let end = program.len().saturating_sub(4);
            let name = if program.to_lowercase().ends_with(".exe") {
                program[..end].to_owned()
            } else {
                program
            };
            TrackDesc {
                kind: TrackKind::Voice,
                name,
                volume: wanted.voice_volume,
            }
        }));
    }
    if wanted.mic {
        tracks.push(TrackDesc {
            kind: TrackKind::Mic,
            name: "Microphone".into(),
            volume: wanted.mic_volume,
        });
    }
    tracks
}

/// Asks Windows to run this thread on time, also when a game keeps every core busy.
struct OnTime(Option<windows::Win32::Foundation::HANDLE>);

impl OnTime {
    fn new(task: PCWSTR) -> Self {
        let mut index = 0;
        Self(unsafe { AvSetMmThreadCharacteristicsW(task, &mut index).ok() })
    }
}

impl Drop for OnTime {
    fn drop(&mut self) {
        if let Some(handle) = self.0 {
            let _ = unsafe { AvRevertMmThreadCharacteristics(handle) };
        }
    }
}

enum End {
    /// The user, or the end of the game.
    Stop,
    /// The picture has another shape now, or the window was hidden for a while.
    Again,
}

fn pictures(options: &Options, tracks: &[TrackDesc], shared: &Shared) {
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let _on_time = OnTime::new(windows::core::w!("Capture"));
    let window = HWND(options.window as *mut _);
    // The desktop is always there, and never minimized.
    let desktop = options.desktop.is_some();
    let is_there = || desktop || unsafe { IsWindow(Some(window)).as_bool() };
    let is_small = || !desktop && unsafe { IsIconic(window).as_bool() };
    let stopped = || shared.stop.load(Ordering::Relaxed);
    // What has failed is not tried again before everything else.
    let mut failed: Vec<Choice> = Vec::new();
    let mut tries = 0;
    while !stopped() && is_there() {
        if shared.paused.load(Ordering::Relaxed) || is_small() {
            std::thread::sleep(Duration::from_millis(150));
            continue;
        }
        let started = Instant::now();
        let mut chosen = None;
        let ended = record(options, tracks, shared, window, &failed, &mut chosen);
        // The files stay for as long as someone needs them.
        if let Some(store) = lock(&shared.store).take() {
            lock(&store).finish();
        }
        match ended {
            Ok(End::Stop) => break,
            Ok(End::Again) => tries = 0,
            Err(error) => {
                if started.elapsed() > Duration::from_secs(20) {
                    (tries, failed) = (0, Vec::new());
                }
                failed.extend(chosen);
                tries += 1;
                *lock(&shared.trouble) = Some(error.to_string());
                let pause = if tries < 4 { 300 } else { 5000 };
                let until = Instant::now() + Duration::from_millis(pause);
                while Instant::now() < until && !stopped() {
                    std::thread::sleep(Duration::from_millis(100));
                }
                if tries > 6 {
                    failed.clear();
                }
            }
        }
    }
}

/// Size of the recorded picture: never larger than the game's, and in its shape.
fn output_size(game: (u32, u32), height: Option<u32>) -> (u32, u32) {
    let (w, h) = (game.0.max(2), game.1.max(2));
    let scale = height.map_or(1., |wanted| {
        (f64::from(wanted) / f64::from(w.min(h).max(1))).min(1.)
    });
    // H.264 goes up to 4096 pixels in each direction.
    let scale = scale.min(4096. / f64::from(w.max(h)));
    let even = |v: u32| ((f64::from(v) * scale / 2.).round() as u32 * 2).max(2);
    (even(w), even(h))
}

fn record(
    options: &Options,
    tracks: &[TrackDesc],
    shared: &Shared,
    window: HWND,
    failed: &[Choice],
    chosen: &mut Option<Choice>,
) -> Result<End> {
    let desktop = options.desktop.is_some();
    let monitor = match &options.desktop {
        Some(id) => {
            let screen = gpu::screen(id.as_deref());
            screen.ok_or(Error::Unsupported("a screen"))?.monitor
        }
        None => unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTOPRIMARY) },
    };
    let gpu = Gpu::for_monitor(monitor)?;
    let stopped = || shared.stop.load(Ordering::Relaxed);
    let (mut source, white) = open_source(options, &gpu, monitor, window)?;
    let started = Instant::now();
    let first = loop {
        if let Some(frame) = source.next()? {
            break (frame.width, frame.height);
        }
        if stopped() {
            return Ok(End::Stop);
        }
        if started.elapsed() > Duration::from_secs(4) {
            return Err(Error::Unsupported("a game that shows no picture"));
        }
        std::thread::sleep(Duration::from_millis(4));
    };
    source.release();
    let game = (first.0 & !1, first.1 & !1);
    let (width, height) = output_size(game, options.height);
    let mut converter = Converter::new(&gpu, Method::Pixel, game, (width, height))?;
    if let Some(white) = white {
        converter.expect_light(white);
    }
    let fresh = || {
        (0..encode::pictures(options.fps))
            .map(|_| converter.create_output(width, height))
            .collect::<Result<Vec<_>>>()
    };
    let settings = encode::Settings {
        width,
        height,
        fps: options.fps,
        bitrate: options.bitrate,
        max_bitrate: options.bitrate / 10 * 16,
    };
    let info = StreamInfo {
        width,
        height,
        fps: options.fps,
        hevc: false,
        tracks: tracks.to_vec(),
        start: clock_now(),
    };
    let place = options
        .folder
        .join(format!("{:03}", shared.round.load(Ordering::Relaxed)));
    let store = Arc::new(Mutex::new(Store::new(
        place,
        info,
        options.kept,
        options.in_memory,
    )?));
    let mut encoder: Option<Box<dyn Encoder>> = None;
    let mut problem = Error::Unsupported("a video encoder on this PC");
    for choice in encode::order(options.encoder == Choice::Auto, kind(options.encoder)) {
        let known = choice_of(choice);
        if failed.contains(&known) {
            continue;
        }
        let sink = {
            let store = store.clone();
            move |packet: Packet| lock(&store).video(packet.data, packet.frame, packet.keyframe)
        };
        match encode::open(choice, &gpu, &settings, fresh()?, Box::new(sink)) {
            Ok(made) => {
                (encoder, *chosen) = (Some(made), Some(known));
                break;
            }
            Err(error) => problem = error,
        }
    }
    let Some(mut encoder) = encoder else {
        return Err(problem);
    };
    *lock(&shared.encoder) = encoder.name();
    *lock(&shared.size) = (width, height);
    *lock(&shared.trouble) = None;
    shared.dropped.store(0, Ordering::Relaxed);

    if desktop {
        // Windows only sends a new picture when something on the screen has changed, which may
        // take hours. A new capture begins with what is there now.
        source = open_source(options, &gpu, monitor, window)?.0;
    }
    let mut ticker = Ticker::new(options.fps)?;
    // Pictures are taken at the end of each step.
    let taken = clock_now() + 10_000_000 / i64::from(options.fps);
    let mut age = Age::new(options.fps);
    lock(&store).info.start = taken - age.average();
    *lock(&shared.store) = Some(store.clone());
    shared.round.fetch_add(1, Ordering::Relaxed);
    let mut waiting: Option<Drawn> = None;
    // Nothing comes to go along with the image that waits.
    macro_rules! last {
        () => {
            hand_over(
                waiting.take(),
                None,
                &mut converter,
                encoder.as_mut(),
                source.as_mut(),
            )?
        };
    }
    let together = source.holds_two();
    let mut size = game;
    let mut last_new = Instant::now();
    let mut missed_all = 0;
    loop {
        let tick = ticker.wait()?;
        if stopped() {
            last!();
            encoder.finish()?;
            return Ok(End::Stop);
        }
        if tick.index == u64::from(options.fps) {
            // Starting up touches far more memory than recording does. This gives it back.
            let _ = unsafe { K32EmptyWorkingSet(GetCurrentProcess()) };
        }
        let missed = tick.missed.min(u64::from(options.fps));
        if missed > 0 {
            last!();
        }
        for index in tick.index - missed..tick.index {
            encoder.repeat(index)?;
        }
        missed_all += tick.missed;
        shared
            .dropped
            .store(missed_all + encoder.skipped(), Ordering::Relaxed);
        // On the screen, there could be anything in front of the game.
        let hidden = !desktop && source.sees_everything() && !is_in_front(window);
        let next = if hidden { None } else { source.next()? };
        let Some(frame) = next else {
            last!();
            encoder.repeat(tick.index)?;
            // Without a new picture for long, the game is hidden or gone.
            if last_new.elapsed() > Duration::from_secs(2) && tick.index % 30 == 0 {
                // A desktop can stand still for hours.
                let gone = !desktop
                    && unsafe { IsIconic(window).as_bool() || !IsWindow(Some(window)).as_bool() };
                if gone || shared.paused.load(Ordering::Relaxed) {
                    encoder.finish()?;
                    return Ok(End::Again);
                }
            }
            continue;
        };
        last_new = Instant::now();
        let step = (i128::from(tick.index) * 10_000_000 / i128::from(options.fps)) as i64;
        if age.add(taken + step - frame.time) {
            lock(&store).info.start = taken - age.average();
        }
        let now = (frame.width & !1, frame.height & !1);
        if now != size {
            last!();
            // The same shape in another size only changes the scaling.
            if output_size(now, options.height) != (width, height) {
                encoder.finish()?;
                return Ok(End::Again);
            }
            converter.reset_sources();
            size = now;
            encoder.repeat(tick.index)?;
            continue;
        }
        if shared.paused.load(Ordering::Relaxed) {
            last!();
            encoder.finish()?;
            return Ok(End::Again);
        }
        let wanted = lock(&shared.shot).take();
        if let Some(give) = wanted {
            match read_picture(&gpu, &frame.texture, size, white) {
                Ok(shot) => give(shot),
                Err(_) => drop(give),
            }
        }
        let Some(index) = encoder.acquire(waiting.as_ref().map(|w| w.index))? else {
            last!();
            encoder.skip();
            continue;
        };
        let drawn = Drawn {
            texture: frame.texture,
            size,
            index,
            tick: tick.index,
        };
        if together && waiting.is_none() {
            waiting = Some(drawn);
            continue;
        }
        let encoder = encoder.as_mut();
        hand_over(
            waiting.take(),
            Some(drawn),
            &mut converter,
            encoder,
            source.as_mut(),
        )?;
    }
}

/// An image of the game that waits for the next one.
struct Drawn {
    texture: ID3D11Texture2D,
    size: (u32, u32),
    /// The encoder's picture that it goes into.
    index: usize,
    tick: u64,
}

/// Converts one or two images, gives all images back, and passes the results on to the encoder.
/// Both are converted before the encoder gets the first, so that the GPU does it in one go.
fn hand_over(
    first: Option<Drawn>,
    second: Option<Drawn>,
    converter: &mut Converter,
    encoder: &mut dyn Encoder,
    source: &mut dyn Source,
) -> Result<()> {
    let all = [first, second];
    for image in all.iter().flatten() {
        converter.convert(&image.texture, image.size, encoder.picture(image.index))?;
    }
    // Talking to the encoder takes a few milliseconds. If the images came back only after that,
    // every second one would be taken late, and motion would stutter.
    converter.flush();
    source.release();
    for image in all.iter().flatten() {
        encoder.submit(image.index, image.tick)?;
    }
    Ok(())
}

/// Opens the best way to get pictures that this Windows version has. Also says how bright white is,
/// if the pictures hold linear light.
fn open_source(
    options: &Options,
    gpu: &Gpu,
    monitor: HMONITOR,
    window: HWND,
) -> Result<(Box<dyn Source>, Option<f32>)> {
    let desktop = options.desktop.is_some();
    // On HDR screens, pictures with eight bits per color would look washed out.
    let white = gpu::white_of(monitor);
    let capture = WindowCapture::supported().and_then(|()| match white {
        _ if desktop => WindowCapture::for_monitor(gpu, monitor, Limit::Pairs, white.is_some()),
        Some(_) => WindowCapture::with_light(gpu, window, Limit::Pairs),
        None => WindowCapture::new(gpu, window, Limit::Pairs),
    });
    Ok(match capture {
        Ok(capture) if capture.is_borderless => {
            // Without the pointer, nobody can follow what happens on a desktop.
            capture.show_cursor(options.cursor || desktop);
            (Box::new(capture), white)
        }
        // Older versions draw a frame around the game, so there the screen is recorded, but
        // only the part with the game, and only while it is in front.
        _ => (Box::new(ScreenCapture::new(gpu, monitor, window)?), None),
    })
}

/// Whether the user is in this window, or in another one of the same program.
fn is_in_front(window: HWND) -> bool {
    let process = |window: HWND| {
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        process
    };
    let front = unsafe { GetForegroundWindow() };
    front == window || process(front) == process(window)
}

/// How long ago pictures were shown when they are taken. Sound is placed by this.
struct Age {
    average: f64,
    count: u32,
    fps: u32,
}

impl Age {
    /// Windows copies the next picture as soon as the last one was given back, so most of them
    /// are nearly a step old.
    fn new(fps: u32) -> Self {
        Self {
            average: 8_000_000. / f64::from(fps),
            count: 0,
            fps,
        }
    }

    fn average(&self) -> i64 {
        self.average as i64
    }

    /// Takes one picture into account. `true` every second, when it is worth telling others.
    fn add(&mut self, age: i64) -> bool {
        // Single pictures can be very late or come from another clock.
        let age = (age as f64).clamp(0., 2_000_000.);
        self.count += 1;
        let weight = (1. / f64::from(self.count)).max(0.01);
        self.average += (age - self.average) * weight;
        self.count.is_multiple_of(self.fps)
    }
}

fn kind(choice: Choice) -> encode::Kind {
    match choice {
        Choice::Auto | Choice::Nvidia => encode::Kind::Nvidia,
        Choice::Windows => encode::Kind::Windows,
        Choice::Software => encode::Kind::Software,
    }
}

fn choice_of(kind: encode::Kind) -> Choice {
    match kind {
        encode::Kind::Nvidia => Choice::Nvidia,
        encode::Kind::Windows => Choice::Windows,
        encode::Kind::Software => Choice::Software,
    }
}

/// Brings one picture back to normal memory.
fn read_picture(
    gpu: &Gpu,
    texture: &ID3D11Texture2D,
    (width, height): (u32, u32),
    white: Option<f32>,
) -> Result<Shot> {
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        (desc.Usage, desc.BindFlags, desc.MiscFlags) = (D3D11_USAGE_STAGING, 0, 0);
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut copy = None;
        gpu.device.CreateTexture2D(&desc, None, Some(&mut copy))?;
        let copy = copy.ok_or(Error::Unsupported("picture memory"))?;
        gpu.context.CopyResource(&copy, texture);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        gpu.context
            .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        // Light comes as four half numbers per pixel.
        let bytes = if white.is_some() { 8 } else { 4 };
        let line = width.min(desc.Width) as usize * bytes;
        let mut pixels = Vec::with_capacity(line * height as usize);
        for y in 0..height.min(desc.Height) {
            let from = map.pData.cast::<u8>().add((y * map.RowPitch) as usize);
            pixels.extend_from_slice(std::slice::from_raw_parts(from, line));
        }
        gpu.context.Unmap(&copy, 0);
        if let Some(white) = white {
            pixels = gpu::to_visible(&pixels, white);
        }
        Ok(Shot {
            width: width.min(desc.Width),
            height: height.min(desc.Height),
            pixels,
        })
    }
}

/// Programs hand their sound over before the speakers play it, while pictures are taken after they
/// were shown. This much lies between the two, in 100 ns units, measured with a program that
/// does both at once.
const EARLY: i64 = 330_000;

/// One source of sound that may come and go.
struct Line {
    track: usize,
    from: From,
    open: Option<sound::Capture>,
    next_try: Instant,
    meter: Option<Meter>,
}

enum From {
    Game(u32),
    /// Everything that is audible, except for one program.
    Everything(Option<String>),
    Program(String),
    Mic(Option<String>),
}

impl Line {
    fn open(&mut self) {
        self.next_try = Instant::now() + Duration::from_secs(3);
        let source = match &self.from {
            From::Game(process) => sound::Source::Program(*process),
            From::Everything(but) => {
                let found = but
                    .as_ref()
                    .map(|name| sound::programs(std::slice::from_ref(name)));
                let found = found.as_ref().and_then(|found| found.first());
                // Without a voice chat, only the sounds of this program are left out.
                sound::Source::AllBut(found.map_or(std::process::id(), |found| found.0))
            }
            From::Program(name) => match sound::programs(std::slice::from_ref(name)).first() {
                Some((process, _)) => sound::Source::Program(*process),
                None => return,
            },
            From::Mic(device) => sound::Source::Microphone(device.clone()),
        };
        self.open = sound::Capture::open(source).ok();
        // Windows 10 before 2004 cannot listen to single programs.
        if self.open.is_none() && matches!(self.from, From::Game(_) | From::Everything(_)) {
            self.open = sound::Capture::open(sound::Source::All).ok();
        }
    }
}

fn sounds(options: &Options, tracks: &[TrackDesc], shared: &Shared) {
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let _on_time = OnTime::new(windows::core::w!("Audio"));
    let now = Instant::now();
    let mut lines: Vec<Line> = tracks
        .iter()
        .enumerate()
        .map(|(track, desc)| {
            let from = match desc.kind {
                TrackKind::Voice => From::Program(format!("{}.exe", desc.name)),
                TrackKind::Mic => From::Mic(options.sound.mic_device.clone()),
                _ if options.desktop.is_some() => {
                    // What has a track of its own is left out here, or it would be there twice.
                    let voice = tracks.iter().find(|t| t.kind == TrackKind::Voice);
                    From::Everything(voice.map(|t| format!("{}.exe", t.name)))
                }
                _ => From::Game(options.process),
            };
            Line {
                track,
                from,
                open: None,
                next_try: now,
                meter: options.loud.as_ref().map(|_| match desc.kind {
                    TrackKind::Game => Meter::game(),
                    _ => Meter::voice(),
                }),
            }
        })
        .collect();
    let Ok(mut ticker) = Ticker::new((1000 / sound::VISIT.as_millis()) as u32) else {
        return;
    };
    while !shared.stop.load(Ordering::Relaxed) {
        if ticker.wait().is_err() {
            break;
        }
        let store = lock(&shared.store).clone();
        let muted = shared.mic_muted.load(Ordering::Relaxed);
        // Once the voice chat has started, the desktop goes on without it.
        let apart = |line: &Line| matches!(line.from, From::Program(_)) && line.open.is_some();
        let apart = lines.iter().any(apart);
        for line in &mut lines {
            let own = sound::Source::AllBut(std::process::id());
            let all = |open: &sound::Capture| open.source == own;
            let twice = apart && matches!(line.from, From::Everything(Some(_)));
            if twice && line.open.as_ref().is_some_and(all) && Instant::now() >= line.next_try {
                line.open();
            }
            if line.open.is_none() && Instant::now() >= line.next_try {
                line.open();
            }
            let Some(open) = &mut line.open else {
                continue;
            };
            let quiet = muted && matches!(line.from, From::Mic(_));
            let early = if matches!(line.from, From::Mic(_)) {
                0
            } else {
                EARLY
            };
            let meter = &mut line.meter;
            let read = open.read(|time, samples| {
                let time = time + early;
                if let Some((meter, loud)) = meter.as_mut().zip(options.loud.as_ref())
                    && !quiet
                    && meter.hear(samples)
                {
                    loud(time);
                }
                if let Some(store) = store.as_ref().filter(|_| !quiet) {
                    lock(store).sound(line.track as u8, time, samples);
                }
            });
            // The device was unplugged or the program ended. Another try finds what is there now.
            if read.is_err() {
                line.open = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::output_size;

    #[test]
    fn keeps_the_shape_of_the_game() {
        assert_eq!(output_size((1920, 1080), Some(1080)), (1920, 1080));
        assert_eq!(output_size((2560, 1440), Some(1080)), (1920, 1080));
        assert_eq!(
            output_size((1280, 720), Some(1080)),
            (1280, 720),
            "never larger"
        );
        assert_eq!(output_size((3440, 1440), Some(1080)), (2580, 1080));
        assert_eq!(output_size((1280, 960), None), (1280, 960));
        assert_eq!(output_size((5120, 1440), None).0, 4096);
    }
}
