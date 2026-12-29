//! Plays a clip: pictures on one thread, sound on another, both following one clock.

use crate::{AudioReader, Decoded, MS, PictureChain, RATE, VideoReader};
use gpu::{Error, Gpu, Result};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

pub struct PlayerOptions {
    pub file: PathBuf,
    /// Which of the file's audio tracks to mix, counted from zero, and whether each is muted.
    pub tracks: Vec<(u32, bool)>,
    /// The part to play, from and to.
    pub range: (i64, i64),
    /// Size of the pictures handed out, in pixels.
    pub size: (u32, u32),
    /// Play without opening a sound device.
    pub silent: bool,
}

/// What a player reports, on a thread of its own.
pub enum Event {
    /// The shared handle of a new picture.
    Picture(isize),
    /// The clip cannot be played.
    Failed(Error),
}

/// Where playback is. While running, time moves on from the last point that was known.
struct Clock {
    media: i64,
    known: Instant,
    running: bool,
    rate: f64,
}

impl Clock {
    fn now(&self) -> i64 {
        let passed = if self.running {
            (self.known.elapsed().as_nanos() as f64 / 100. * self.rate) as i64
        } else {
            0
        };
        self.media + passed
    }

    fn audible(&self) -> bool {
        self.running && self.rate == 1.
    }

    fn set(&mut self, media: i64, running: bool) {
        *self = Self {
            media,
            known: Instant::now(),
            running,
            rate: self.rate,
        };
    }
}

struct Shared {
    clock: Mutex<Clock>,
    /// Told when playback starts, and before quitting.
    started: Condvar,
    from: AtomicI64,
    to: AtomicI64,
    muted: Vec<AtomicBool>,
    /// Loudness of each track, and of everything together, as the bits of an `f32`.
    volumes: Vec<AtomicU32>,
    master: AtomicU32,
    repeat: AtomicBool,
    /// Counts jumps, so the sound thread knows when to start over.
    jumps: AtomicU32,
    quit: AtomicBool,
}

impl Shared {
    fn now(&self) -> i64 {
        self.clock.lock().unwrap().now()
    }

    fn running(&self) -> bool {
        self.clock.lock().unwrap().running
    }

    fn audible(&self) -> bool {
        self.clock.lock().unwrap().audible()
    }
}

enum Command {
    Play,
    Pause,
    /// Go to a time. While dragging, only the newest request matters.
    Seek(i64),
    /// Show a time without moving there, for trimming.
    Peek(i64),
    Resize(u32, u32),
    /// Something changed that affects how long to wait.
    Wake,
}

pub struct Player {
    shared: Arc<Shared>,
    commands: Option<Sender<Command>>,
    threads: Vec<JoinHandle<()>>,
}

impl Player {
    /// Opens a clip and shows its first picture.
    pub fn open(
        gpu: &Gpu,
        options: PlayerOptions,
        on_event: impl Fn(Event) + Send + 'static,
    ) -> Self {
        let start = Clock {
            media: options.range.0,
            known: Instant::now(),
            running: false,
            rate: 1.,
        };
        let shared = Arc::new(Shared {
            clock: Mutex::new(start),
            started: Condvar::new(),
            from: AtomicI64::new(options.range.0),
            to: AtomicI64::new(options.range.1),
            muted: options
                .tracks
                .iter()
                .map(|t| AtomicBool::new(t.1))
                .collect(),
            volumes: options
                .tracks
                .iter()
                .map(|_| AtomicU32::new(1f32.to_bits()))
                .collect(),
            master: AtomicU32::new(1f32.to_bits()),
            repeat: AtomicBool::new(false),
            jumps: AtomicU32::new(0),
            quit: AtomicBool::new(false),
        });
        let (commands, queue) = channel();
        let mut threads = Vec::new();
        let has_sound = !options.silent && !options.tracks.is_empty();
        if has_sound {
            let shared = shared.clone();
            let (file, tracks) = (
                options.file.clone(),
                options.tracks.iter().map(|t| t.0).collect::<Vec<_>>(),
            );
            threads.push(std::thread::spawn(move || {
                // Starts over when the device changes, such as a headset being plugged in.
                // Without any device the clip still plays, just quietly.
                for _ in 0..20 {
                    if play_sound(&shared, &file, &tracks).is_ok() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
            }));
        }
        threads.push(std::thread::spawn({
            let (shared, gpu) = (shared.clone(), gpu.clone());
            move || {
                let on_picture = |picture| on_event(Event::Picture(picture));
                let played = play_pictures(&shared, &gpu, &options, &queue, &on_picture);
                if let Err(error) = played {
                    on_event(Event::Failed(error));
                }
            }
        }));
        Self {
            shared,
            commands: Some(commands),
            threads,
        }
    }

    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }

    pub fn play(&self) {
        self.send(Command::Play);
    }

    pub fn pause(&self) {
        self.send(Command::Pause);
    }

    pub fn seek(&self, time: i64) {
        let range = (
            self.shared.from.load(Ordering::Relaxed),
            self.shared.to.load(Ordering::Relaxed),
        );
        self.send(Command::Seek(time.clamp(range.0, range.1)));
    }

    /// Shows the picture at `time` without going there.
    pub fn peek(&self, time: i64) {
        self.send(Command::Peek(time));
    }

    pub fn resize(&self, width: u32, height: u32) {
        self.send(Command::Resize(width, height));
    }

    pub fn set_range(&self, from: i64, to: i64) {
        self.shared.from.store(from, Ordering::Relaxed);
        self.shared.to.store(to, Ordering::Relaxed);
    }

    /// Takes effect within a few milliseconds.
    pub fn set_muted(&self, track: usize, muted: bool) {
        if let Some(slot) = self.shared.muted.get(track) {
            slot.store(muted, Ordering::Relaxed);
        }
    }

    /// How loud a track is. 1 is unchanged.
    pub fn set_volume(&self, track: usize, volume: f32) {
        if let Some(slot) = self.shared.volumes.get(track) {
            slot.store(volume.to_bits(), Ordering::Relaxed);
        }
    }

    /// How loud everything is together.
    pub fn set_master(&self, volume: f32) {
        self.shared
            .master
            .store(volume.to_bits(), Ordering::Relaxed);
    }

    /// Plays slower or faster. There is only sound at normal speed.
    pub fn set_rate(&self, rate: f32) {
        let mut clock = self.shared.clock.lock().unwrap();
        let (now, running) = (clock.now(), clock.running);
        clock.rate = f64::from(rate.clamp(0.1, 4.));
        clock.set(now, running);
        self.shared.jumps.fetch_add(1, Ordering::Release);
        self.shared.started.notify_all();
        drop(clock);
        self.send(Command::Wake);
    }

    /// Starts over at the end instead of stopping.
    pub fn set_repeat(&self, repeat: bool) {
        self.shared.repeat.store(repeat, Ordering::Relaxed);
    }

    pub fn position(&self) -> i64 {
        self.shared
            .now()
            .min(self.shared.to.load(Ordering::Relaxed))
    }

    pub fn is_playing(&self) -> bool {
        self.shared.running()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        {
            let _clock = self.shared.clock.lock().unwrap();
            self.shared.quit.store(true, Ordering::Relaxed);
            self.shared.started.notify_all();
        }
        drop(self.commands.take());
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

struct Pictures<'a> {
    reader: VideoReader,
    chain: PictureChain,
    next: Option<Decoded>,
    on_picture: &'a dyn Fn(isize),
    /// Half the time one picture is on screen.
    half: i64,
}

impl Pictures<'_> {
    /// Shows the picture at `time`. Decodes forward from the current one when that is enough,
    /// and from the last keyframe otherwise.
    fn jump(&mut self, time: i64) -> Result<()> {
        let just_ahead = self
            .next
            .as_ref()
            .is_some_and(|next| (next.time - self.half..next.time + 1000 * MS).contains(&time));
        if !just_ahead {
            self.reader.seek(time)?;
            self.next = self.reader.read()?;
        }
        while let Some(current) = &self.next
            && current.time + self.half < time
        {
            match self.reader.read()? {
                Some(later) => self.next = Some(later),
                None => break,
            }
        }
        if let Some(current) = &self.next {
            (self.on_picture)(self.chain.show(current)?);
        }
        Ok(())
    }

    /// Shows the newest picture that is due, and returns when the following one is.
    fn advance(&mut self, now: i64) -> Result<Option<i64>> {
        let mut due = None;
        while let Some(current) = &self.next
            && current.time <= now + self.half
        {
            due = self.next.take();
            self.next = self.reader.read()?;
        }
        if let Some(picture) = due {
            (self.on_picture)(self.chain.show(&picture)?);
        }
        Ok(self.next.as_ref().map(|p| p.time))
    }
}

fn play_pictures(
    shared: &Shared,
    gpu: &Gpu,
    options: &PlayerOptions,
    commands: &Receiver<Command>,
    on_picture: &dyn Fn(isize),
) -> Result<()> {
    let reader = VideoReader::open(gpu, &options.file)?;
    let source = (reader.width, reader.height);
    let half = (5_000_000.0 / reader.fps.max(1.0)) as i64;
    let chain = PictureChain::new(gpu, source, options.size)?;
    let mut pictures = Pictures {
        reader,
        chain,
        next: None,
        on_picture,
        half,
    };
    pictures.jump(options.range.0)?;
    // Whether the picture on screen belongs to another time than the clock.
    let mut away = false;
    let mut wait = Duration::from_secs(3600);
    loop {
        let mut command = match commands.recv_timeout(wait) {
            Ok(command) => Some(command),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        let (mut target, mut resized) = (None, false);
        while let Some(current) = command {
            match current {
                Command::Play => {
                    let (from, to) = (
                        shared.from.load(Ordering::Relaxed),
                        shared.to.load(Ordering::Relaxed),
                    );
                    let now = target.map_or_else(|| shared.now(), |(time, _)| time);
                    // Pressing play at the end starts over.
                    let start = if now >= to - 50 * MS || now < from {
                        from
                    } else {
                        now
                    };
                    if start != now || target.is_some() || away {
                        pictures.jump(start)?;
                        (target, away) = (None, false);
                    }
                    shared.clock.lock().unwrap().set(start, true);
                    shared.jumps.fetch_add(1, Ordering::Release);
                    shared.started.notify_all();
                }
                Command::Pause => {
                    let mut clock = shared.clock.lock().unwrap();
                    let now = clock.now();
                    clock.set(now, false);
                }
                Command::Seek(time) => target = Some((time, true)),
                Command::Peek(time) => target = Some((time, false)),
                Command::Wake => {}
                Command::Resize(width, height) => {
                    pictures.chain = PictureChain::new(gpu, source, (width, height))?;
                    resized = true;
                }
            }
            command = commands.try_recv().ok();
        }
        if let Some((time, go)) = target {
            pictures.jump(time)?;
            away = !go;
            if go {
                let mut clock = shared.clock.lock().unwrap();
                let running = clock.running;
                clock.set(time, running);
                shared.jumps.fetch_add(1, Ordering::Release);
            }
        } else if resized && !away {
            pictures.jump(shared.now())?;
        }
        if !shared.running() {
            wait = Duration::from_secs(3600);
            continue;
        }
        let now = shared.now();
        if away {
            pictures.jump(now)?;
            away = false;
        }
        let end = shared.to.load(Ordering::Relaxed);
        if now >= end && shared.repeat.load(Ordering::Relaxed) {
            let from = shared.from.load(Ordering::Relaxed);
            pictures.jump(from)?;
            shared.clock.lock().unwrap().set(from, true);
            shared.jumps.fetch_add(1, Ordering::Release);
            wait = Duration::ZERO;
            continue;
        }
        if now >= end {
            shared.clock.lock().unwrap().set(end, false);
            // One more call, so the window learns that playback has stopped.
            pictures.jump(end)?;
            continue;
        }
        let due = pictures.advance(now)?.unwrap_or(end).min(end);
        let rate = shared.clock.lock().unwrap().rate;
        let left = (due - pictures.half - shared.now()) as f64 / rate;
        wait = Duration::from_nanos(left.max(5_000.) as u64 * 100);
    }
}

/// One track's decoded samples that have not been played yet.
struct Source {
    reader: AudioReader,
    waiting: VecDeque<f32>,
    finished: bool,
    /// Fades towards 0 or 1, because a hard cut clicks.
    volume: f32,
}

impl Source {
    fn restart(&mut self, time: i64) -> Result<()> {
        self.reader.seek(time)?;
        self.waiting.clear();
        self.finished = false;
        let mut samples = Vec::new();
        // Audio is packed in blocks. Drop the part of the first one before `time`.
        if let Some(start) = self.reader.read(&mut samples)? {
            let early = (time - start) * i64::from(RATE) / (1000 * MS) * 2;
            self.waiting
                .extend(samples.into_iter().skip(early.max(0) as usize));
        }
        Ok(())
    }

    fn fill(&mut self, wanted: usize) -> Result<()> {
        let mut samples = Vec::new();
        while !self.finished && self.waiting.len() < wanted {
            self.finished = self.reader.read(&mut samples)?.is_none();
            self.waiting.extend(samples.drain(..));
        }
        Ok(())
    }
}

struct Signal(HANDLE);

impl Drop for Signal {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn play_sound(shared: &Shared, file: &std::path::Path, tracks: &[u32]) -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
            nChannels: 2,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        // Windows converts to whatever the device wants.
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 400_000, 0, &format, None)?;
        let ready = Signal(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(ready.0)?;
        let render: IAudioRenderClient = client.GetService()?;
        let position: IAudioClock = client.GetService()?;
        let (size, frequency) = (client.GetBufferSize()?, position.GetFrequency()?);

        let mut sources = Vec::new();
        for (index, &track) in tracks.iter().enumerate() {
            let volume = if shared.muted[index].load(Ordering::Relaxed) {
                0.0
            } else {
                1.0
            };
            let reader = AudioReader::open(file, track)?;
            sources.push(Source {
                reader,
                waiting: VecDeque::new(),
                finished: false,
                volume,
            });
        }

        let (mut jumps, mut started, mut start) = (0, false, 0);
        while !shared.quit.load(Ordering::Relaxed) {
            if !shared.audible() {
                if started {
                    client.Stop()?;
                    client.Reset()?;
                    started = false;
                }
                let quit = || shared.quit.load(Ordering::Relaxed);
                let clock = shared.clock.lock().unwrap();
                drop(
                    shared
                        .started
                        .wait_while(clock, |clock| !clock.audible() && !quit()),
                );
                continue;
            }
            let jump = shared.jumps.load(Ordering::Acquire);
            if !started || jump != jumps {
                jumps = jump;
                if started {
                    client.Stop()?;
                    client.Reset()?;
                }
                start = shared.now();
                for source in &mut sources {
                    source.restart(start)?;
                }
                mix(shared, &mut sources, &render, size)?;
                client.Start()?;
                started = true;
            }
            WaitForSingleObject(ready.0, 100);
            let free = size - client.GetCurrentPadding()?;
            if free > 0 {
                mix(shared, &mut sources, &render, free)?;
            }
            // Pictures follow what is actually coming out of the speakers.
            let mut played = 0;
            position.GetPosition(&mut played, None)?;
            let heard =
                start + (u128::from(played) * 10_000_000 / u128::from(frequency.max(1))) as i64;
            let mut clock = shared.clock.lock().unwrap();
            if clock.audible() && jump == shared.jumps.load(Ordering::Acquire) && played > 0 {
                let drift = heard - clock.now();
                // Small steps are not visible. A big one means the device stalled.
                let correction = if drift.abs() > 80 * MS {
                    drift
                } else {
                    drift / 8
                };
                let corrected = clock.now() + correction;
                clock.set(corrected, true);
            }
        }
        client.Stop()?;
    }
    Ok(())
}

fn mix(
    shared: &Shared,
    sources: &mut [Source],
    render: &IAudioRenderClient,
    frames: u32,
) -> Result<()> {
    /// Reaches full volume or silence in about 10 ms.
    const FADE: f32 = 1.0 / 480.0;
    let wanted = frames as usize * 2;
    for source in &mut *sources {
        source.fill(wanted)?;
    }
    unsafe {
        let output =
            std::slice::from_raw_parts_mut(render.GetBuffer(frames)?.cast::<f32>(), wanted);
        output.fill(0.0);
        let master = f32::from_bits(shared.master.load(Ordering::Relaxed));
        for (index, source) in sources.iter_mut().enumerate() {
            let target = if shared.muted[index].load(Ordering::Relaxed) {
                0.0
            } else {
                master * f32::from_bits(shared.volumes[index].load(Ordering::Relaxed))
            };
            for frame in output.as_chunks_mut::<2>().0 {
                source.volume += (target - source.volume).clamp(-FADE, FADE);
                for channel in frame {
                    *channel += source.waiting.pop_front().unwrap_or(0.0) * source.volume;
                }
            }
        }
        for sample in output {
            *sample = sample.clamp(-1.0, 1.0);
        }
        render.ReleaseBuffer(frames, 0).map_err(Error::from)
    }
}
