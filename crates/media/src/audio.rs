use crate::decode::{open_reader, read_sample, seek_reader};
use gpu::{Error, Result};
use std::path::Path;
use windows::Win32::Media::MediaFoundation::*;

/// Everything is recorded and mixed at this rate, in stereo.
pub const RATE: u32 = 48_000;

/// Windows lists a file's streams in its own order, which has been backwards so far, and its
/// stream ids follow that order. The recorder always writes the video first, so the video's
/// place in the list tells which way round it is.
unsafe fn nth_audio_stream(reader: &IMFSourceReader, position: u32) -> Result<u32> {
    let mut kinds = Vec::new();
    while let Ok(kind) = unsafe { reader.GetNativeMediaType(kinds.len() as u32, 0) } {
        kinds.push(unsafe { kind.GetMajorType()? });
    }
    let is_audio = |&stream: &u32| kinds[stream as usize] == MFMediaType_Audio;
    let backwards = kinds.first() == Some(&MFMediaType_Audio);
    let streams = 0..kinds.len() as u32;
    let position = position as usize;
    let found = if backwards {
        streams.rev().filter(is_audio).nth(position)
    } else {
        streams.filter(is_audio).nth(position)
    };
    found.ok_or(Error::Unsupported("a clip without that audio track"))
}

/// Decodes one of a file's audio tracks, whatever its format, to `RATE` and stereo.
pub struct AudioReader {
    reader: IMFSourceReader,
    stream: u32,
    /// Only for files in another format. The recorder's own files need nothing.
    converter: Option<Converter>,
    raw: Vec<f32>,
}

impl AudioReader {
    /// `position` counts the file's audio tracks from zero.
    pub fn open(path: &Path, position: u32) -> Result<Self> {
        let reader = open_reader(path, None)?;
        let stream = unsafe { nth_audio_stream(&reader, position)? };
        let converter = unsafe {
            reader.SetStreamSelection(stream, true)?;
            let wanted = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            reader.SetCurrentMediaType(stream, None, &wanted)?;
            let actual = reader.GetCurrentMediaType(stream)?;
            let rate = actual.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
            let channels = actual.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
            ((rate, channels) != (RATE, 2)).then(|| Converter::new(rate, channels as usize))
        };
        Ok(Self {
            reader,
            stream,
            converter,
            raw: Vec::new(),
        })
    }

    pub fn seek(&mut self, time: i64) -> Result<()> {
        if let Some(converter) = &mut self.converter {
            converter.restart();
        }
        seek_reader(&self.reader, time)
    }

    /// Appends the next stretch of left and right samples and returns when it starts, or
    /// `None` at the end.
    pub fn read(&mut self, samples: &mut Vec<f32>) -> Result<Option<i64>> {
        let Some(converter) = &mut self.converter else {
            return read_block(&self.reader, self.stream, samples);
        };
        // A converter needs a little of what comes next, so the first block may give nothing.
        loop {
            self.raw.clear();
            let time = read_block(&self.reader, self.stream, &mut self.raw)?;
            let start = converter.run(time.map(|time| (time, &self.raw[..])), samples);
            if start.is_some() || time.is_none() {
                return Ok(start);
            }
        }
    }
}

fn read_block(
    reader: &IMFSourceReader,
    stream: u32,
    samples: &mut Vec<f32>,
) -> Result<Option<i64>> {
    let Some((time, sample)) = read_sample(reader, stream)? else {
        return Ok(None);
    };
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut data, mut length) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let block = std::slice::from_raw_parts(data.cast::<f32>(), length as usize / 4);
        samples.extend_from_slice(block);
        buffer.Unlock()?;
    }
    Ok(Some(time))
}

/// Changes the sample rate and the number of channels.
struct Converter {
    rate: u32,
    channels: usize,
    /// Weights for reading between two samples, `PHASES` sets of `2 * half`.
    weights: Vec<f32>,
    half: usize,
    /// Left and right samples that are still needed, and the position of the first of them.
    kept: Vec<[f32; 2]>,
    first: i64,
    /// Samples given out since `origin`, which is when the sound started.
    made: i64,
    origin: Option<i64>,
}

const PHASES: usize = 256;

impl Converter {
    fn new(rate: u32, channels: usize) -> Self {
        let rate = rate.max(1);
        // Going down in rate, high tones have to go, which takes a longer look.
        let shrink = (f64::from(rate) / f64::from(RATE)).max(1.);
        let half = (8. * shrink).ceil() as usize;
        let cut = 0.94 / shrink;
        let weight = |distance: f64| {
            let x = distance * cut * std::f64::consts::PI;
            let sinc = if x.abs() < 1e-9 { 1. } else { x.sin() / x };
            let edge = (distance / half as f64).clamp(-1., 1.);
            sinc * cut * (0.5 + 0.5 * (edge * std::f64::consts::PI).cos())
        };
        let mut weights = Vec::with_capacity(PHASES * 2 * half);
        for phase in 0..PHASES {
            let part = phase as f64 / PHASES as f64;
            let set = (0..2 * half).map(|n| weight(n as f64 - (half - 1) as f64 - part));
            let set: Vec<f64> = set.collect();
            let sum: f64 = set.iter().sum();
            weights.extend(set.iter().map(|w| (w / sum) as f32));
        }
        let mut made = Self {
            rate,
            channels: channels.max(1),
            weights,
            half,
            kept: Vec::new(),
            first: 0,
            made: 0,
            origin: None,
        };
        made.restart();
        made
    }

    fn restart(&mut self) {
        self.kept = vec![[0.; 2]; self.half];
        self.first = -(self.half as i64);
        (self.made, self.origin) = (0, None);
    }

    /// Takes a block with its time, or `None` at the end. Returns when the new samples start.
    fn run(&mut self, block: Option<(i64, &[f32])>, out: &mut Vec<f32>) -> Option<i64> {
        match block {
            Some((time, samples)) => {
                self.origin.get_or_insert(time);
                let stereo = samples.chunks_exact(self.channels).map(stereo);
                self.kept.extend(stereo);
            }
            // Silence after the end lets the last samples out, once.
            None if self.origin.is_some() => {
                let silence = std::iter::repeat_n([0.; 2], self.half);
                self.kept.extend(silence);
            }
            None => return None,
        }
        let origin = self.origin?;
        let start = origin + self.made * 10_000_000 / i64::from(RATE);
        let before = out.len();
        loop {
            // Where in the source the next sample is: whole samples, and parts of `RATE`.
            let at = self.made * i64::from(self.rate);
            let whole = at.div_euclid(i64::from(RATE)) - self.first;
            let part = at.rem_euclid(i64::from(RATE)) as usize * PHASES / RATE as usize;
            let from = whole as usize + 1 - self.half;
            let Some(near) = self.kept.get(from..from + 2 * self.half) else {
                break;
            };
            let weights = &self.weights[part * 2 * self.half..][..2 * self.half];
            let mut sum = [0f32; 2];
            for (sample, weight) in near.iter().zip(weights) {
                sum[0] += sample[0] * weight;
                sum[1] += sample[1] * weight;
            }
            out.extend(sum);
            self.made += 1;
        }
        let next = self.made * i64::from(self.rate) / i64::from(RATE);
        let unused = (next - self.first + 1 - self.half as i64).clamp(0, self.kept.len() as i64);
        self.kept.drain(..unused as usize);
        self.first += unused;
        if block.is_none() {
            self.origin = None;
        }
        (out.len() > before).then_some(start)
    }
}

/// Mixes any number of speakers down to two.
fn stereo(frame: &[f32]) -> [f32; 2] {
    match *frame {
        [one] => [one, one],
        [left, right] => [left, right],
        [left, right, middle] => [left + middle * 0.7, right + middle * 0.7],
        [left, right, back_left, back_right] => [
            (left + back_left * 0.7) * 0.75,
            (right + back_right * 0.7) * 0.75,
        ],
        // Front left and right, middle, bass, and pairs for the back and the sides.
        [left, right, middle, _, ref rest @ ..] => {
            let side = |n: usize| rest.iter().skip(n).step_by(2).sum::<f32>();
            [
                (left + (middle + side(0)) * 0.7) * 0.6,
                (right + (middle + side(1)) * 0.7) * 0.6,
            ]
        }
        [] => [0., 0.],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Converts two seconds of a tone, handed over in blocks of odd sizes.
    fn convert(rate: u32, channels: usize, pitch: f32) -> Vec<f32> {
        let mut converter = Converter::new(rate, channels);
        let tone: Vec<f32> = (0..rate as usize * 2)
            .flat_map(|n| {
                let value = (n as f32 * pitch / rate as f32 * std::f32::consts::TAU).sin() * 0.5;
                std::iter::repeat_n(value, channels)
            })
            .collect();
        let mut out = Vec::new();
        let (mut time, mut expected) = (0i64, 0i64);
        for block in tone.chunks(1021 * channels) {
            let before = out.len() as i64 / 2;
            if let Some(start) = converter.run(Some((time, block)), &mut out) {
                assert!((start - before * 10_000_000 / 48_000).abs() < 2);
                expected += 1;
            }
            time += (block.len() / channels) as i64 * 10_000_000 / i64::from(rate);
        }
        assert!(expected > 10);
        converter.run(None, &mut out);
        assert!(converter.run(None, &mut out).is_none(), "ends only once");
        out
    }

    #[test]
    fn converts_other_formats() {
        for (rate, channels) in [
            (44_100, 2),
            (22_050, 1),
            (96_000, 6),
            (48_000, 1),
            (8_000, 2),
        ] {
            let out = convert(rate, channels, 1000.);
            assert!(
                (out.len() as i64 / 2 - 96_000).abs() < 40,
                "{rate}: {}",
                out.len() / 2
            );
            let left: Vec<f32> = out.iter().step_by(2).copied().collect();
            let rises = left.windows(2).filter(|w| w[0] <= 0. && w[1] > 0.).count();
            assert!(rises.abs_diff(2000) <= 2, "{rate}: {rises} waves");
            // The wave itself has to be clean, not only its pitch.
            let level = left[500..95_000].iter().fold(0f32, |m, s| m.max(s.abs()));
            let wanted = if channels == 6 { 0.5 * 0.6 * 2.4 } else { 0.5 };
            assert!((level / wanted - 1.).abs() < 0.03, "{rate}: {level}");
        }
        // Tones above what fits are gone instead of coming back lower.
        let high = convert(96_000, 1, 30_000.);
        assert!(high[2000..150_000].iter().all(|s| s.abs() < 0.02));
    }
}
