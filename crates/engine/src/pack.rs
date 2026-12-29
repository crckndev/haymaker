//! Turns a part of the last minutes into a video file. Runs as a process of its own that ends
//! right after, so none of its memory stays around.

use crate::segments::{Reader, Record, StreamInfo};
use crate::timer;
use gpu::{Error, Result};
use link::{ClipInfo, TrackInfo, TrackKind};
use media::Aac;
use mp4::{Media, VIDEO_UNITS, Writer};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

const RATE: i64 = sound::RATE as i64;
const BLOCK: usize = Aac::BLOCK;
const BITRATE: u32 = 192_000;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Order {
    pub files: Vec<PathBuf>,
    /// First picture, and the one after the last.
    pub from: u64,
    pub to: u64,
    /// The library's folder. `info.file` lies inside of it.
    pub library: PathBuf,
    pub info: ClipInfo,
    /// Keep every sound on a track of its own as well.
    pub separate: bool,
    /// Which second makes the best picture for the list, in milliseconds.
    pub poster_ms: u32,
    /// What the game's timer showed and when, in milliseconds from the start. If it is given, the
    /// place of the clip is only known roughly, and looked for in this many pictures around it.
    pub timer: Vec<(u32, i64)>,
    pub reach: u64,
}

/// Does what an order says and returns the finished description.
pub fn run(order: &Order) -> Result<ClipInfo> {
    const FOLDER: Error = Error::Unsupported("writing to the clip folder");
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let video = order.library.join(&order.info.file);
    std::fs::create_dir_all(video.parent().unwrap_or(Path::new(""))).map_err(|_| FOLDER)?;
    let half = video.with_extension("part");
    let settled = (!order.timer.is_empty()).then(|| settle(order, &half));
    let order = settled.as_ref().unwrap_or(order);
    let mut info = order.info.clone();
    let written = write(order, &half, &mut info);
    if let Err(error) = written {
        let _ = std::fs::remove_file(&half);
        return Err(error);
    }
    std::fs::rename(&half, &video).map_err(|_| FOLDER)?;
    info.save(&video).map_err(|_| FOLDER)?;
    Ok(info)
}

/// Finds the exact place of a clip by reading the timer in the pictures around it.
fn settle(order: &Order, file: &Path) -> Order {
    let wide = Order {
        from: order.from.saturating_sub(order.reach),
        to: order.to + order.reach,
        ..order.clone()
    };
    let mut info = ClipInfo::default();
    let mut found = None;
    if let Ok(first) = write(&wide, file, &mut info)
        && info.fps > 0
    {
        let fps = i64::from(info.fps);
        // From the start of the file to where the clip is thought to start.
        let before = (order.from as i64 - first as i64) * 1000 / fps;
        let shown: Vec<_> = order.timer.iter().map(|t| (t.0, t.1 + before)).collect();
        let seen = gpu_of_main_screen().and_then(|gpu| timer::read(&gpu, file));
        let off = seen.ok().and_then(|seen| timer::align(&seen, &shown));
        found = off.map(|ms| ms * fps / 1000);
    }
    let _ = std::fs::remove_file(file);
    let mut new = order.clone();
    if let Some(off) = found {
        new.from = order.from.saturating_add_signed(off);
        new.to = order.to.saturating_add_signed(off);
    } else {
        // It is somewhere here, so the clip gets a little longer on both sides.
        let fps = u64::from(info.fps.max(1));
        let more = (6 * fps).min(order.from);
        (new.from, new.to) = (order.from - more, order.to + 6 * fps);
        let ms = (more * 1000 / fps) as u32;
        new.info.markers.iter_mut().for_each(|m| m.at_ms += ms);
        new.poster_ms += ms;
    }
    new
}

fn gpu_of_main_screen() -> Result<gpu::Gpu> {
    let main = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
    gpu::Gpu::for_monitor(main)
}

/// An order for everything that is left of a recording that was cut off. `None` when that is
/// not worth a clip.
pub fn rescue(files: &[PathBuf], library: &Path, name: &str) -> Option<Order> {
    let mut frames: Option<(u64, u64)> = None;
    let mut stream = StreamInfo::default();
    let mut usable = Vec::new();
    // The newest files that follow each other without a gap.
    for file in files.iter().rev() {
        let mut reader = Reader::open(file).ok()?;
        let (mut first, mut last) = (None, 0);
        while let Some(record) = reader.next() {
            if let Record::Video { frame, .. } = record {
                first.get_or_insert(frame);
                last = frame + 1;
            }
        }
        let Some(first) = first else {
            continue;
        };
        if frames.is_some_and(|f| f.0 != last) {
            break;
        }
        frames = Some((first, frames.map_or(last, |f| f.1)));
        stream = reader.info;
        usable.insert(0, file.clone());
        let fps = u64::from(stream.fps.max(1));
        // Two minutes are enough to find what was lost.
        if frames.is_some_and(|f| f.1 - f.0 > 120 * fps) {
            break;
        }
    }
    let (from, to) = frames?;
    if to - from < 5 * u64::from(stream.fps.max(1)) {
        return None;
    }
    let created = std::fs::metadata(usable.last()?)
        .and_then(|m| m.modified())
        .ok()?;
    let created = created
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| t.as_secs() as i64);
    let info = ClipInfo {
        file: Path::new("Recovered").join(format!("{name}.mp4")),
        title: "Recovered recording".into(),
        game: "Recovered".into(),
        session: format!("recovered-{created}"),
        session_started: created,
        created,
        ..Default::default()
    };
    Some(Order {
        files: usable,
        from,
        to,
        library: library.to_owned(),
        info,
        separate: true,
        poster_ms: 1000,
        ..Default::default()
    })
}

/// Makes the small pictures and waveforms for the list.
pub fn make_previews(order: &Order, info: &ClipInfo) -> Result<()> {
    let video = order.library.join(&info.file);
    let gpu = gpu_of_main_screen()?;
    let length = i64::from(info.length_ms) * media::MS;
    let poster = i64::from(order.poster_ms.min(info.length_ms.saturating_sub(100))) * media::MS;
    media::make_preview(&gpu, &video, length, poster, info.tracks.len() as u32)?;
    Ok(())
}

/// Writes the file and returns with which picture it begins.
fn write(order: &Order, path: &Path, info: &mut ClipInfo) -> Result<u64> {
    const BROKEN: Error = Error::Unsupported("the recorded part, it is damaged");
    const DRIVE: Error = Error::Unsupported("writing to the clip folder");
    let mut writer: Option<Writer> = None;
    let mut sounds: Option<Sounds> = None;
    let mut stream = StreamInfo::default();
    // The first picture that is used, and how many there are so far.
    let (mut first, mut count) = (0u64, 0u64);
    let mut held: Option<(Vec<u8>, u64, bool)> = None;
    // The last picture that stands alone before the wanted start, with what follows it.
    let mut before: Vec<Record> = Vec::new();
    let mut settings: Option<Vec<u8>> = None;
    for file in &order.files {
        let Ok(mut reader) = Reader::open(file) else {
            continue;
        };
        stream = reader.info.clone();
        while let Some(record) = reader.next() {
            if let Record::Video { frame, key, data } = &record {
                if *frame >= order.to {
                    break;
                }
                if *key && settings.is_none() {
                    settings = decoder_settings(data, stream.hevc);
                }
                if writer.is_none() && *key && *frame <= order.from {
                    before.clear();
                }
            }
            before.push(record);
            // Everything is held back until it is clear with which picture the clip starts.
            let begins =
                |r: &Record| matches!(r, Record::Video { frame, .. } if *frame >= order.from);
            if writer.is_none() && !before.last().is_some_and(begins) {
                continue;
            }
            for record in before.drain(..) {
                if writer.is_none() {
                    let Record::Video {
                        frame, key: true, ..
                    } = &record
                    else {
                        continue;
                    };
                    first = *frame;
                    let made = Sounds::new(&stream, first, order.separate)?;
                    let samples = (order.to - first) as usize * 2
                        + ((order.to - first) as usize * 48 / stream.fps.max(1) as usize + 50)
                            * made.tracks.len();
                    let tracks = describe(&stream, settings.clone().ok_or(BROKEN)?, &made);
                    writer = Some(Writer::create(path, tracks, samples).map_err(|_| DRIVE)?);
                    sounds = Some(made);
                }
                let Some((writer, sounds)) = writer.as_mut().zip(sounds.as_mut()) else {
                    continue;
                };
                match record {
                    Record::Video { data, frame, key } => {
                        // A picture stays until the next one, also when some between them were
                        // left out. So each is written once the next one is known.
                        if let Some((data, from, key)) = held.replace((data, frame, key)) {
                            let units = VIDEO_UNITS / stream.fps.max(1) * (frame - from) as u32;
                            writer
                                .sample(0, &with_lengths(&data), units, key)
                                .map_err(|_| DRIVE)?;
                        }
                        count = frame + 1 - first;
                    }
                    Record::Sound {
                        track,
                        time,
                        samples,
                    } => sounds.take(track, time, &samples),
                }
                // Sound follows once all sources have delivered it.
                sounds.encode(false, count, stream.fps, writer)?;
            }
        }
    }
    let (Some(mut writer), Some(mut sounds)) = (writer, sounds) else {
        return Err(BROKEN);
    };
    if let Some((data, _, key)) = held {
        let units = VIDEO_UNITS / stream.fps.max(1);
        writer
            .sample(0, &with_lengths(&data), units, key)
            .map_err(|_| DRIVE)?;
    }
    sounds.encode(true, count, stream.fps, &mut writer)?;
    writer.finish().map_err(|_| DRIVE)?;
    let fps = u64::from(stream.fps.max(1));
    info.length_ms = (count * 1000 / fps) as u32;
    info.size = (stream.width, stream.height);
    info.fps = stream.fps;
    info.tracks = sounds.tracks.iter().map(|t| t.info.clone()).collect();
    // The clip starts a little earlier than asked, with a picture that stands alone. Or later,
    // if there is nothing from before.
    let earlier = (order.from as i64 - first as i64) * 1000 / fps as i64;
    for mark in &mut info.markers {
        mark.at_ms = (i64::from(mark.at_ms) + earlier).max(0) as u32;
    }
    Ok(first)
}

fn describe(stream: &StreamInfo, settings: Vec<u8>, sounds: &Sounds) -> Vec<mp4::TrackInfo> {
    let (width, height) = (stream.width, stream.height);
    let media = if stream.hevc {
        Media::Hevc {
            width,
            height,
            settings,
        }
    } else {
        Media::Avc {
            width,
            height,
            settings,
        }
    };
    let video = mp4::TrackInfo {
        media,
        name: "Video".into(),
        on: true,
    };
    let sound = sounds
        .tracks
        .iter()
        .enumerate()
        .map(|(index, track)| mp4::TrackInfo {
            media: Media::Aac {
                rate: RATE as u32,
                channels: 2,
                settings: track.encoder.settings.clone(),
                bitrate: BITRATE,
                priming: Aac::PRIMING,
            },
            name: track.info.name.clone(),
            on: index == 0,
        });
    std::iter::once(video).chain(sound).collect()
}

/// The parameter sets that every picture that stands alone brings along.
fn decoder_settings(data: &[u8], hevc: bool) -> Option<Vec<u8>> {
    if hevc {
        let kind = |unit: &&[u8]| unit.first().map(|b| b >> 1 & 63);
        let find = |wanted| mp4::units(data).find(|unit| kind(unit) == Some(wanted));
        return Some(mp4::hevc_settings(find(32)?, find(33)?, find(34)?));
    }
    let find = |wanted| mp4::units(data).find(|unit| unit.first().map(|b| b & 31) == Some(wanted));
    Some(mp4::avc_settings(find(7)?, find(8)?))
}

/// Files store the length of each unit in front of it, where streams have start codes.
fn with_lengths(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    for unit in mp4::units(data) {
        out.extend((unit.len() as u32).to_be_bytes());
        out.extend(unit);
    }
    out
}

struct SoundTrack {
    info: TrackInfo,
    /// Position among the recorded sources. `None` is all of them together.
    source: Option<usize>,
    encoder: Aac,
}

/// Puts the sounds in line with the pictures.
struct Sounds {
    /// Where each source's samples go, from the start of the clip.
    lines: Vec<Line>,
    tracks: Vec<SoundTrack>,
    start: i64,
    /// Blocks that are encoded.
    done: usize,
}

/// One source, as an endless series of samples.
struct Line {
    volume: f32,
    /// Samples from `from` on, left and right.
    samples: Vec<i16>,
    from: i64,
}

impl Sounds {
    fn new(stream: &StreamInfo, first: u64, separate: bool) -> Result<Self> {
        let start =
            stream.start + (i128::from(first) * 10_000_000 / i128::from(stream.fps.max(1))) as i64;
        let lines = stream.tracks.iter().map(|t| Line {
            volume: t.volume,
            samples: Vec::new(),
            from: 0,
        });
        let mut tracks = Vec::new();
        if !stream.tracks.is_empty() {
            let info = TrackInfo {
                kind: TrackKind::Mix,
                name: "Everything".into(),
            };
            tracks.push(SoundTrack {
                info,
                source: None,
                encoder: Aac::new(BITRATE)?,
            });
        }
        if separate && stream.tracks.len() > 1 {
            for (index, track) in stream.tracks.iter().enumerate() {
                let info = TrackInfo {
                    kind: track.kind,
                    name: track.name.clone(),
                };
                tracks.push(SoundTrack {
                    info,
                    source: Some(index),
                    encoder: Aac::new(BITRATE)?,
                });
            }
        }
        Ok(Self {
            lines: lines.collect(),
            tracks,
            start,
            done: 0,
        })
    }

    fn take(&mut self, track: usize, time: i64, samples: &[i16]) {
        let Some(line) = self.lines.get_mut(track) else {
            return;
        };
        let at = (i128::from(time - self.start) * i128::from(RATE) / 10_000_000) as i64;
        let end = line.from + line.samples.len() as i64 / 2;
        // Clocks of sound cards run a little fast or slow. Small steps are not audible, and
        // larger ones only happen when a source was gone for a while.
        let off = at - end;
        let samples = if off.abs() < 480 {
            samples
        } else if off > 0 {
            line.samples
                .resize(line.samples.len() + off as usize * 2, 0);
            samples
        } else {
            samples.get((-off * 2) as usize..).unwrap_or_default()
        };
        line.samples.extend_from_slice(samples);
    }

    /// Encodes everything that all sources have reached, or up to the last picture.
    fn encode(&mut self, all: bool, pictures: u64, fps: u32, writer: &mut Writer) -> Result<()> {
        let shown = (pictures * RATE as u64 / u64::from(fps.max(1))) as i64;
        // Sources can be quiet for a while without sending anything, so nobody waits for them
        // longer than a second.
        let ready = if all { shown } else { shown - RATE };
        while !self.tracks.is_empty()
            && ((self.done + 1) * BLOCK) as i64 <= ready + if all { BLOCK as i64 } else { 0 }
        {
            let from = (self.done * BLOCK) as i64;
            let mut mix = vec![0f32; BLOCK * 2];
            let mut blocks: Vec<Vec<i16>> = Vec::with_capacity(self.lines.len());
            for line in &mut self.lines {
                let skip = ((from - line.from).max(0) as usize * 2).min(line.samples.len());
                line.samples.drain(..skip);
                line.from += skip as i64 / 2;
                let mut block = vec![0i16; BLOCK * 2];
                // Before the clip there can be sound with a negative position. It is dropped.
                let late = ((line.from - from).max(0) as usize * 2).min(block.len());
                let count = (block.len() - late).min(line.samples.len());
                block[late..late + count].copy_from_slice(&line.samples[..count]);
                for (sum, sample) in mix.iter_mut().zip(&block) {
                    *sum += f32::from(*sample) / 32768. * line.volume;
                }
                blocks.push(block);
            }
            let mix: Vec<i16> = mix.iter().map(|s| (soften(*s) * 32767.) as i16).collect();
            for (index, track) in self.tracks.iter_mut().enumerate() {
                let samples = track.source.map_or(&mix, |n| &blocks[n]);
                track.encoder.run(Some(samples), |data| {
                    writer.sample(index + 1, data, BLOCK as u32, true).is_ok()
                })?;
            }
            self.done += 1;
        }
        if all {
            for (index, track) in self.tracks.iter_mut().enumerate() {
                track.encoder.run(None, |data| {
                    writer.sample(index + 1, data, BLOCK as u32, true).is_ok()
                })?;
            }
        }
        Ok(())
    }
}

/// Loud peaks are bent instead of cut.
fn soften(sample: f32) -> f32 {
    let loud = sample.abs();
    if loud <= 0.8 {
        sample
    } else {
        sample.signum() * (0.8 + 0.2 * ((loud - 0.8) / 0.2).tanh())
    }
}
