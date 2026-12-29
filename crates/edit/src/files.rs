//! What is known about files that go into an edit.

use crate::model::{SECOND, Time};
use gpu::{Error, Gpu, Result};
use media::{AudioReader, PictureChain, RATE, VideoReader, WAVE_RATE};
use std::path::Path;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::HSTRING;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileInfo {
    pub length: Time,
    /// Size and pictures per second.
    pub video: Option<((u32, u32), f64)>,
    /// How many sound tracks there are.
    pub sounds: u32,
    /// The size, for files that are a single picture.
    pub picture: Option<(u32, u32)>,
}

pub fn probe(file: &Path) -> Result<FileInfo> {
    if let Ok(size) = image::image_dimensions(file) {
        return Ok(FileInfo {
            picture: Some(size),
            ..Default::default()
        });
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(file), None)?;
        let source = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
        let length = reader.GetPresentationAttribute(source, &MF_PD_DURATION)?;
        let length = u64::try_from(&length).unwrap_or(0) as Time / 10;
        let mut info = FileInfo {
            length,
            ..Default::default()
        };
        let mut stream = 0;
        while let Ok(kind) = reader.GetNativeMediaType(stream, 0) {
            let major = kind.GetMajorType()?;
            if major == MFMediaType_Audio {
                info.sounds += 1;
            } else if major == MFMediaType_Video && info.video.is_none() {
                let size = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
                let rate = kind.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(60 << 32 | 1);
                let fps = (rate >> 32) as f64 / f64::from((rate as u32).max(1));
                info.video = Some((((size >> 32) as u32, size as u32), fps));
            }
            stream += 1;
        }
        if info.video.is_none() && info.sounds == 0 {
            return Err(Error::Unsupported("this kind of file"));
        }
        Ok(info)
    }
}

/// Small pictures of a video at these times, all `height` tall.
pub fn filmstrip(
    gpu: &Gpu,
    file: &Path,
    times: &[Time],
    height: u32,
) -> Result<Vec<image::RgbaImage>> {
    let mut reader = VideoReader::open(gpu, file)?;
    let source = (reader.width, reader.height);
    let width = (height * source.0 / source.1.max(1)).max(1);
    let mut chain = PictureChain::new(gpu, source, (width, height))?;
    let mut pictures = Vec::with_capacity(times.len());
    for &time in times {
        reader.seek(time * 10)?;
        // Keyframes are close enough for a strip, and much faster.
        let Some(decoded) = reader.read()? else {
            break;
        };
        pictures.push(chain.read(&decoded)?);
    }
    Ok(pictures)
}

/// Loudness of a sound track, `WAVE_RATE` values a second from 0 to 255.
pub fn waveform(file: &Path, sound: u32) -> Result<Vec<u8>> {
    let mut reader = AudioReader::open(file, sound)?;
    let mut peaks: Vec<f32> = Vec::new();
    let mut samples = Vec::new();
    while let Some(time) = reader.read(&mut samples)? {
        let first = time * i64::from(RATE) / 10_000_000;
        for (index, pair) in samples.as_chunks::<2>().0.iter().enumerate() {
            let slot =
                ((first + index as i64) * i64::from(WAVE_RATE) / i64::from(RATE)).max(0) as usize;
            if slot >= peaks.len() {
                peaks.resize(slot + 1, 0.);
            }
            peaks[slot] = peaks[slot].max(pair[0].abs()).max(pair[1].abs());
        }
        samples.clear();
    }
    Ok(peaks
        .into_iter()
        .map(|p| (p.min(1.).powf(0.6) * 255.) as u8)
        .collect())
}

/// The beats of a song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Beats {
    pub per_minute: f32,
    pub beats: Vec<Time>,
}

/// Finds the beats of a song from how suddenly its low sounds get louder.
pub fn find_beats(file: &Path, sound: u32) -> Result<Beats> {
    let mut reader = AudioReader::open(file, sound)?;
    let mut low = 0f32;
    let mut power = Vec::new();
    let (mut sum, mut count) = (0f32, 0);
    let mut samples = Vec::new();
    while reader.read(&mut samples)?.is_some() {
        for pair in samples.as_chunks::<2>().0 {
            let mono = (pair[0] + pair[1]) / 2.;
            low += (mono - low) * 0.022;
            sum += low * low * 6. + mono * mono * 0.4;
            count += 1;
            if count == STEP {
                power.push((sum / STEP as f32).sqrt());
                (sum, count) = (0., 0);
            }
        }
        samples.clear();
    }
    Ok(beats_of(&power))
}

const STEP: usize = 480;

fn beats_of(power: &[f32]) -> Beats {
    if power.len() < 400 {
        return Beats::default();
    }
    let rise: Vec<f32> = power.windows(3).map(|w| (w[2] - w[0]).max(0.)).collect();
    let average = rise.iter().sum::<f32>() / rise.len() as f32;
    let rise: Vec<f32> = rise.iter().map(|r| (r - average).max(0.)).collect();
    // The distance at which the song looks most like itself, between 75 and 190 beats a minute.
    let per_second = RATE as f32 / STEP as f32;
    let like = |lag: f32| {
        let whole = lag as usize;
        let part = lag - whole as f32;
        rise.iter()
            .zip(&rise[whole..])
            .zip(&rise[(whole + 1).min(rise.len())..])
            .map(|((a, b), c)| a * (b * (1. - part) + c * part))
            .sum::<f32>()
    };
    let score = |bpm: f32| {
        let lag = per_second * 60. / bpm;
        // Whole bars should fit as well, and people prefer tempos near 125.
        let taste = (-((bpm / 125.).log2()).powi(2) * 0.8).exp();
        (like(lag) + like(lag * 2.) * 0.6 + like(lag * 4.) * 0.4) * taste
    };
    let best = |from: f32, to: f32, step: f32| {
        let count = ((to - from) / step) as usize;
        (0..=count)
            .map(|n| from + n as f32 * step)
            .max_by(|a, b| score(*a).total_cmp(&score(*b)))
            .unwrap_or(120.)
    };
    let rough = best(75., 190., 0.5);
    // Tempo and first beat together, so that the last beat of a song still sits on its hit.
    let hits = |bpm: f32, phase: f32| {
        let lag = per_second * 60. / bpm;
        let at = (0..).map(|n| (phase + n as f32 * lag).round() as usize);
        at.take_while(|&p| p + 1 < rise.len())
            .map(|p| rise[p] + (rise[p + 1] + rise[p.saturating_sub(1)]) * 0.5)
            .sum::<f32>()
    };
    let (mut bpm, mut phase, mut most) = (rough, 0., f32::MIN);
    for step in -35..=35 {
        let tempo = rough + step as f32 * 0.02;
        for first in 0..(per_second * 60. / tempo) as usize {
            let found = hits(tempo, first as f32);
            if found > most {
                (bpm, phase, most) = (tempo, first as f32, found);
            }
        }
    }
    let mut lag = per_second * 60. / bpm;
    // Hits halfway between that are as strong as the others mean that every second was missed.
    if bpm * 2. <= 190. && hits(bpm, phase + lag / 2.) > most * 0.7 {
        (bpm, lag) = (bpm * 2., lag / 2.);
    }
    let time =
        |step: f32| (f64::from(step + 1.) * STEP as f64 / f64::from(RATE) * SECOND as f64) as Time;
    let beats = (0..)
        .map(|n| phase + n as f32 * lag)
        .take_while(|p| (*p as usize) < rise.len());
    Beats {
        per_minute: bpm,
        beats: beats.map(time).collect(),
    }
}

/// Stretches in which someone talks, for placing captions.
pub fn find_speech(file: &Path, sound: u32) -> Result<Vec<(Time, Time)>> {
    Ok(speech_of(&waveform(file, sound)?))
}

fn speech_of(wave: &[u8]) -> Vec<(Time, Time)> {
    let mut sorted: Vec<u8> = wave.to_vec();
    sorted.sort_unstable();
    let quiet = sorted.get(sorted.len() / 3).copied().unwrap_or(0);
    let loud = quiet.saturating_add(26).max(34);
    let slot = SECOND / Time::from(WAVE_RATE);
    let mut found: Vec<(Time, Time)> = Vec::new();
    for (index, _) in wave.iter().enumerate().filter(|(_, v)| **v > loud) {
        let (from, to) = (index as Time * slot, (index as Time + 1) * slot);
        match found.last_mut() {
            // Short pauses belong to a sentence.
            Some(last) if from - last.1 < 380_000 && to - last.0 < 3_500_000 => last.1 = to,
            _ => found.push((from, to)),
        }
    }
    found.retain(|(from, to)| to - from > 160_000);
    found
        .iter()
        .map(|(from, to)| ((from - 60_000).max(0), to + 120_000))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_tempo() {
        for bpm in [90f32, 128., 174.] {
            let lag = 100. * 60. / bpm;
            let power: Vec<f32> = (0..6000)
                .map(|n| {
                    let since = (n as f32 - 12.).rem_euclid(lag);
                    0.1 + (-since * 0.25).exp() + 0.05 * (n as f32 * 1.7).sin().abs()
                })
                .collect();
            let found = beats_of(&power);
            assert!(
                (found.per_minute - bpm).abs() < 0.6,
                "{} for {bpm}",
                found.per_minute
            );
            let first = found.beats[4] as f32 / 1e4;
            let off = (first - 12.).rem_euclid(lag);
            assert!(
                off.min(lag - off) < 3.,
                "beats sit on the hits, off by {off}"
            );
        }
    }

    #[test]
    fn finds_sentences() {
        let mut wave = vec![10u8; 500];
        wave[50..100].fill(120);
        wave[110..150].fill(100);
        wave[300..340].fill(140);
        let found = speech_of(&wave);
        assert_eq!(found.len(), 2);
        assert!(found[0].0 < SECOND && found[0].1 > 3 * SECOND);
        assert!(speech_of(&[]).is_empty());
    }
}
