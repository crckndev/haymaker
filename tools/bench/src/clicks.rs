//! A click every second, far too quiet to hear, to check that sound and picture of a recording
//! line up.

use crate::Result;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};

const RATE: i64 = 48_000;
/// 72 decibels below the loudest possible sound.
const LOUD: f32 = 8.;
/// Length of a click, in samples.
const LONG: i64 = 2400;

/// Starts clicking. The result always holds when the latest click began or will begin, in 100 ns
/// units of the performance counter.
pub fn start() -> Arc<AtomicI64> {
    let at = Arc::new(AtomicI64::new(i64::MAX));
    let told = at.clone();
    std::thread::spawn(move || {
        if let Err(error) = play(&told) {
            eprintln!("no clicks: {error}");
        }
    });
    at
}

fn play(told: &AtomicI64) -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = all.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 2,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &format, None)?;
        let (size, render) = (
            client.GetBufferSize()?,
            client.GetService::<IAudioRenderClient>()?,
        );
        let clock: IAudioClock = client.GetService()?;
        let frequency = clock.GetFrequency()? as i64;
        client.Start()?;
        let mut written = 0i64;
        loop {
            let free = size - client.GetCurrentPadding()?;
            if free > 0 {
                let data = std::slice::from_raw_parts_mut(
                    render.GetBuffer(free)?.cast::<i16>(),
                    free as usize * 2,
                );
                for (n, pair) in data.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let at = (written + n as i64) % RATE;
                    let wave = (at as f32 / RATE as f32 * 1000. * std::f32::consts::TAU).sin();
                    *pair = [if at < LONG {
                        (wave * LOUD).round() as i16
                    } else {
                        0
                    }; 2];
                }
                render.ReleaseBuffer(free, 0)?;
                written += i64::from(free);
            }
            let (mut place, mut time) = (0, 0);
            clock.GetPosition(&mut place, Some(&mut time))?;
            if place > 0 {
                let now = place as i64 * RATE / frequency;
                // The click that plays now, or the next one shortly before it begins.
                let click = (now + RATE / 5) / RATE * RATE;
                told.store(
                    time as i64 + (click - now) * 10_000_000 / RATE,
                    Ordering::Relaxed,
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
