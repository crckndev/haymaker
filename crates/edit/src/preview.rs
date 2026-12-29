//! Plays an edit while it is being changed: pictures on one thread, sound on another, both
//! following one clock.

use crate::model::*;
use crate::render::{Canvas, Renderer};
use crate::sound::Mixer;
use gpu::{Error, Gpu, Result};
use media::RATE;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIResource;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Interface;

pub struct PreviewOptions {
    pub size: (u32, u32),
    /// Never open a sound device.
    pub silent: bool,
}

/// What a preview reports, on threads of its own.
pub enum PreviewEvent {
    /// The shared handle of a new picture.
    Picture(isize),
    /// Playback reached the end.
    Stopped,
    Failed(Error),
}

struct State {
    project: Arc<Project>,
    /// Where playback was at `known`. While running, time moves on from there.
    media: Time,
    known: Instant,
    running: bool,
    rate: f64,
    size: (u32, u32),
    /// The picture on screen is out of date.
    redraw: bool,
    /// Counts jumps, so the sound knows when to start over.
    jumps: u32,
    around: Option<(Time, Time)>,
    volume: f32,
    quit: bool,
}

impl State {
    fn now(&self) -> Time {
        if self.running {
            self.media + (self.known.elapsed().as_micros() as f64 * self.rate) as Time
        } else {
            self.media
        }
    }

    fn set(&mut self, media: Time) {
        (self.media, self.known) = (media, Instant::now());
    }

    fn end(&self) -> Time {
        self.around.map_or(self.project.length(), |around| around.1)
    }

    fn audible(&self) -> bool {
        self.running && self.rate == 1.
    }
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    placed: Mutex<Vec<(u64, [[f32; 2]; 4])>>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

pub struct Preview {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl Preview {
    pub fn new(
        gpu: &Gpu,
        options: PreviewOptions,
        on_event: impl Fn(PreviewEvent) + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                project: Arc::default(),
                media: 0,
                known: Instant::now(),
                running: false,
                rate: 1.,
                size: options.size,
                redraw: true,
                jumps: 0,
                around: None,
                volume: 1.,
                quit: false,
            }),
            changed: Condvar::new(),
            placed: Mutex::default(),
        });
        let mut threads = Vec::new();
        if !options.silent {
            let shared = shared.clone();
            threads.push(std::thread::spawn(move || {
                // Starts over when the device changes. Without one it stays quiet.
                for _ in 0..20 {
                    if play_sound(&shared).is_ok() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
            }));
        }
        threads.push(std::thread::spawn({
            let (shared, gpu) = (shared.clone(), gpu.clone());
            move || {
                if let Err(error) = play_pictures(&shared, &gpu, &on_event) {
                    on_event(PreviewEvent::Failed(error));
                }
            }
        }));
        Self { shared, threads }
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.shared.lock());
        self.shared.changed.notify_all();
    }

    /// Shows another version of the edit from now on. Cheap enough for every mouse movement.
    pub fn set_project(&self, project: Arc<Project>) {
        self.change(|s| (s.project, s.redraw) = (project, true));
    }

    pub fn play(&self) {
        self.change(|s| {
            let from = s.around.map_or(0, |around| around.0);
            let now = s.now();
            // Pressing play at the end starts over.
            let start = if now >= s.end() - s.project.frame() || now < from {
                from
            } else {
                now
            };
            s.set(start);
            s.running = true;
            s.jumps += 1;
        });
    }

    pub fn pause(&self) {
        self.change(|s| {
            let now = s.now();
            s.set(now);
            s.running = false;
        });
    }

    pub fn seek(&self, time: Time) {
        self.change(|s| {
            s.set(time.max(0));
            (s.redraw, s.jumps) = (true, s.jumps + 1);
        });
    }

    /// Goes on by single pictures.
    pub fn step(&self, frames: i64) {
        self.change(|s| {
            let fps = i64::from(s.project.fps.max(1));
            let frame = (s.now() * fps + SECOND / 2) / SECOND + frames;
            s.running = false;
            s.set((frame.max(0) * SECOND + fps - 1) / fps);
            s.redraw = true;
        });
    }

    /// Negative plays backwards. There is only sound at 1.
    pub fn set_rate(&self, rate: f32) {
        self.change(|s| {
            let now = s.now();
            s.set(now);
            s.rate = f64::from(rate.clamp(-8., 8.));
            s.jumps += 1;
        });
    }

    pub fn set_volume(&self, volume: f32) {
        self.change(|s| s.volume = volume);
    }

    /// Plays only this part, again and again.
    pub fn set_loop(&self, around: Option<(Time, Time)>) {
        self.change(|s| s.around = around);
    }

    pub fn resize(&self, width: u32, height: u32) {
        self.change(|s| (s.size, s.redraw) = ((width.max(2), height.max(2)), true));
    }

    pub fn position(&self) -> Time {
        let state = self.shared.lock();
        state.now().clamp(0, state.end().max(state.media))
    }

    pub fn is_playing(&self) -> bool {
        self.shared.lock().running
    }

    /// Corner points of every visible item in the last picture, topmost first, in canvas
    /// coordinates from 0 to 1, clockwise from the item's own top left.
    pub fn placed(&self) -> Vec<(u64, [[f32; 2]; 4])> {
        self.shared.placed.lock().unwrap().clone()
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.change(|s| s.quit = true);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// A few pictures that the window can show, used in turn.
struct Screens {
    pictures: Vec<(Canvas, isize)>,
    next: usize,
    finished: ID3D11Query,
}

impl Screens {
    fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let mut pictures = Vec::new();
        for _ in 0..3 {
            let canvas = Canvas::new(gpu, size, true)?;
            let handle = unsafe { canvas.texture.cast::<IDXGIResource>()?.GetSharedHandle()? };
            pictures.push((canvas, handle.0 as isize));
        }
        let mut finished = None;
        let desc = D3D11_QUERY_DESC {
            Query: D3D11_QUERY_EVENT,
            MiscFlags: 0,
        };
        unsafe { gpu.device.CreateQuery(&desc, Some(&mut finished))? };
        Ok(Self {
            pictures,
            next: 0,
            finished: finished.ok_or(Error::Unsupported("GPU queries"))?,
        })
    }

    /// Waits until the GPU has finished what was drawn into the next picture, and hands it out.
    fn show(&mut self, gpu: &Gpu) -> Result<isize> {
        let mut done = 0u32;
        unsafe {
            gpu.context.End(&self.finished);
            gpu.context.Flush();
            while done == 0 {
                gpu.context
                    .GetData(&self.finished, Some((&raw mut done).cast()), 4, 0)?;
                if done == 0 {
                    std::thread::sleep(Duration::from_micros(300));
                }
            }
        }
        let handle = self.pictures[self.next].1;
        self.next = (self.next + 1) % self.pictures.len();
        Ok(handle)
    }
}

fn play_pictures(shared: &Shared, gpu: &Gpu, on_event: &dyn Fn(PreviewEvent)) -> Result<()> {
    let mut size = (0, 0);
    let mut tools: Option<(Renderer, Screens)> = None;
    let mut last = Time::MIN;
    loop {
        let (project, time, wanted) = {
            let mut state = shared.lock();
            loop {
                if state.quit {
                    return Ok(());
                }
                if state.running {
                    let (now, end) = (state.now(), state.end());
                    let begin = state.around.map_or(0, |around| around.0);
                    let (over, under) = (
                        now >= end && state.rate > 0.,
                        now <= begin && state.rate < 0.,
                    );
                    if over && state.around.is_some() && end > begin {
                        state.set(begin);
                        state.jumps += 1;
                        shared.changed.notify_all();
                    } else if over || under {
                        state.set(if over { end } else { begin });
                        (state.running, state.redraw) = (false, true);
                        drop(state);
                        on_event(PreviewEvent::Stopped);
                        state = shared.lock();
                    }
                }
                let now = state.now();
                let fps = i64::from(state.project.fps.max(1));
                let frame = now * fps / SECOND;
                if state.redraw || (state.running && frame != last) {
                    break;
                }
                state = if state.running {
                    // Until the next picture is due, but never longer than a change may take.
                    let next = (frame + 1) * SECOND / fps - now;
                    let wait = (next as f64 / state.rate.abs().max(0.01)).clamp(300., 20_000.);
                    let wait = Duration::from_micros(wait as u64);
                    shared.changed.wait_timeout(state, wait).unwrap().0
                } else {
                    shared.changed.wait(state).unwrap()
                };
            }
            state.redraw = false;
            let now = state.now();
            last = now * i64::from(state.project.fps.max(1)) / SECOND;
            // The end itself is past every item, so the last picture stays.
            let end = state.project.length();
            let time = now.min((end - 1).max(0));
            (state.project.clone(), time, state.size)
        };
        if wanted != size || tools.is_none() {
            tools = Some((Renderer::new(gpu, wanted)?, Screens::new(gpu, wanted)?));
            size = wanted;
        }
        let Some((renderer, screens)) = &mut tools else {
            continue;
        };
        let canvas = &screens.pictures[screens.next].0;
        // A file that has gone missing should not end the whole preview.
        if renderer.draw(&project, time, &canvas.target, size).is_ok() {
            *shared.placed.lock().unwrap() = renderer.placed();
            on_event(PreviewEvent::Picture(screens.show(gpu)?));
        }
    }
}

struct Signal(HANDLE);

impl Drop for Signal {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn play_sound(shared: &Shared) -> Result<()> {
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
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 500_000, 0, &format, None)?;
        let ready = Signal(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(ready.0)?;
        let render: IAudioRenderClient = client.GetService()?;
        let position: IAudioClock = client.GetService()?;
        let (size, frequency) = (client.GetBufferSize()?, position.GetFrequency()?);
        let mut mixer = Mixer::default();
        let (mut started, mut jumps, mut start, mut next) = (false, 0, 0, 0i64);
        let mut fill = |frames: u32, next: &mut i64| -> Result<()> {
            let (project, volume) = {
                let state = shared.lock();
                (state.project.clone(), state.volume)
            };
            let mut samples = vec![0.; frames as usize * 2];
            mixer.mix(&project, *next, &mut samples);
            let out = std::slice::from_raw_parts_mut(
                render.GetBuffer(frames)?.cast::<f32>(),
                samples.len(),
            );
            out.iter_mut()
                .zip(samples)
                .for_each(|(slot, sample)| *slot = sample * volume);
            render.ReleaseBuffer(frames, 0)?;
            *next += i64::from(frames);
            Ok(())
        };
        loop {
            let (now, jump) = {
                let mut state = shared.lock();
                if started && !state.audible() {
                    client.Stop()?;
                    client.Reset()?;
                    started = false;
                }
                while !state.audible() && !state.quit {
                    state = shared.changed.wait(state).unwrap();
                }
                if state.quit {
                    break;
                }
                (state.now(), state.jumps)
            };
            if !started || jump != jumps {
                jumps = jump;
                if started {
                    client.Stop()?;
                    client.Reset()?;
                }
                start = now;
                next = start * i64::from(RATE) / SECOND;
                fill(size, &mut next)?;
                client.Start()?;
                started = true;
            }
            WaitForSingleObject(ready.0, 100);
            let free = size - client.GetCurrentPadding()?;
            if free > 0 {
                fill(free, &mut next)?;
            }
            // Pictures follow what is actually coming out of the speakers.
            let mut played = 0;
            position.GetPosition(&mut played, None)?;
            let heard = start
                + (u128::from(played) * SECOND as u128 / u128::from(frequency.max(1))) as Time;
            let mut state = shared.lock();
            if state.audible() && jump == state.jumps && played > 0 {
                let drift = heard - state.now();
                // Small steps are not visible. A big one means the device stalled.
                let step = if drift.abs() > 80_000 {
                    drift
                } else {
                    drift / 8
                };
                let corrected = state.now() + step;
                state.set(corrected);
            }
        }
        if started {
            client.Stop()?;
        }
    }
    Ok(())
}
