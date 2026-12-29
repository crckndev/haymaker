//! Cuts a clip without touching its pictures. They are copied bit for bit, so nothing is lost
//! and it takes no time. Only the sound is new, because a file that leaves the library holds one
//! track with exactly what the user wants others to hear.

use crate::model::*;
use crate::sound::Mixer;
use encode::{Encoder, Kind, Packet, Settings};
use gpu::{Converter, Error, Gpu, Method, Result};
use media::{Aac, RATE, VideoReader};
use mp4::{Media, Source, TrackInfo, Writer};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use windows::Win32::Graphics::Direct3D11::D3D11_BOX;

const SOUND: u32 = 192_000;
const DRIVE: Error = Error::Unsupported("writing to that folder");

/// The clip that a project consists of, if the project shows nothing else and changes nothing
/// about how it looks.
pub fn untouched(project: &Project) -> Option<&Item> {
    let mut items = project
        .tracks
        .iter()
        .flat_map(|t| t.items.iter().map(move |i| (t, i)));
    let (track, item) = items.next()?;
    let Content::Video(video) = &item.content else {
        return None;
    };
    let plain = Place {
        fit: item.place.fit,
        ..Place::default()
    };
    let even = video.speed == Speed::default() && !video.reverse && !video.freeze;
    let same_shape = {
        let (a, b) = (
            u64::from(video.size.0) * u64::from(project.height),
            u64::from(video.size.1) * u64::from(project.width),
        );
        a.abs_diff(b) * 200 < a.max(1)
    };
    let alone = items.next().is_none() && !track.hidden && item.start == 0;
    let quiet = item.effects.iter().all(|e| !e.on)
        && item.enter.is_none()
        && item.leave.is_none()
        && item.always.is_none();
    (alone && even && same_shape && quiet && item.place == plain && item.look == Look::default())
        .then_some(item)
}

/// Pictures that were encoded for the start, each with whether it stands alone.
type Fresh = Vec<(Vec<u8>, bool)>;

/// Writes the clip of an untouched project. `Ok(false)` means that this file cannot be cut this
/// way and has to be encoded.
pub fn copy(
    gpu: &Gpu,
    project: &Project,
    file: &Path,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<bool> {
    let Some(item) = untouched(project) else {
        return Ok(false);
    };
    let Content::Video(video) = &item.content else {
        return Ok(false);
    };
    // Other programs store their pictures in ways that this does not know.
    let Ok(mut source) = Source::video(&video.file) else {
        return Ok(false);
    };
    let units = i64::from(source.units);
    let to_units = |time: Time| (i128::from(time) * i128::from(units) / i128::from(SECOND)) as i64;
    let Some(step) = source.samples.first().map(|s| i64::from(s.duration.max(1))) else {
        return Ok(false);
    };
    // Half a picture of tolerance: times are rounded on the way here.
    let (from, to) = (
        to_units(video.from) - step / 2,
        to_units(video.from + video.span) - step / 2,
    );
    let wanted = |time: i64| (from..to).contains(&time);
    let count = source.samples.len();
    let Some(key) = (0..count).find(|&n| source.samples[n].key && source.samples[n].time >= from)
    else {
        return Ok(false);
    };
    let last = (0..count).rev().find(|&n| wanted(source.samples[n].time));
    let shown_first = source
        .samples
        .iter()
        .map(|s| s.time)
        .filter(|&t| wanted(t))
        .min();
    let (Some(last), Some(shown_first)) = (last, shown_first) else {
        return Ok(false);
    };
    // Pictures before the first one that stands alone cannot be copied, because what they build
    // on would be missing.
    let begin = source.samples[key].time.min(to);
    let before = source
        .samples
        .iter()
        .filter(|s| wanted(s.time) && s.time < begin)
        .count();
    let mut fresh = Fresh::new();
    let sets = source.parameter_sets();
    if before > 0 {
        let simple = source
            .samples
            .iter()
            .all(|s| s.shift == source.samples[0].shift);
        if sets.is_none() || !simple {
            return Ok(false);
        }
        let start = (i128::from(shown_first) * 10_000_000 / i128::from(units)) as i64;
        let fps = (units as f64 / step as f64).round().clamp(1., 480.) as u32;
        fresh = encode_start(gpu, &video.file, start, before, fps)?;
        if fresh.len() != before {
            return Ok(false);
        }
    }
    let copied = if key <= last { last + 1 - key } else { 0 };
    let length = (before + copied) as i64 * step;
    let blocks = (length * i64::from(RATE) / units) as usize / Aac::BLOCK + 2;
    let mut sound = Aac::new(SOUND)?;
    let described = Media::Copied {
        width: source.width,
        height: source.height,
        units: source.units,
        entry: source.entry.clone(),
    };
    let heard = Media::Aac {
        rate: RATE,
        channels: 2,
        settings: sound.settings.clone(),
        bitrate: SOUND,
        priming: Aac::PRIMING,
    };
    let tracks = vec![
        TrackInfo {
            media: described,
            name: "Video".into(),
            on: true,
        },
        TrackInfo {
            media: heard,
            name: "Sound".into(),
            on: true,
        },
    ];
    let mut writer = Writer::create(file, tracks, before + copied + blocks).map_err(|_| DRIVE)?;
    let mut mixer = Mixer::default();
    // The sound begins with exactly the picture that is shown first.
    let late =
        (i128::from(shown_first) * i128::from(SECOND) / i128::from(units)) as Time - video.from;
    let first_frame = late * i64::from(RATE) / SECOND;
    let total = length * i64::from(RATE) / units;
    let mut mixed = 0i64;
    let mut add_sound = |until: i64, writer: &mut Writer| -> Result<()> {
        while mixed < until.min(total) {
            let mut samples = vec![0.; Aac::BLOCK * 2];
            mixer.mix(project, first_frame + mixed, &mut samples);
            let block: Vec<i16> = samples
                .iter()
                .map(|s| (s.clamp(-1., 1.) * 32767.) as i16)
                .collect();
            sound.run(Some(&block), |data| {
                writer.sample(1, data, Aac::BLOCK as u32, true).is_ok()
            })?;
            mixed += Aac::BLOCK as i64;
        }
        if until > total {
            sound.run(None, |data| {
                writer.sample(1, data, Aac::BLOCK as u32, true).is_ok()
            })?;
        }
        Ok(())
    };
    let duration = step as u32;
    let mut done = 0i64;
    let shift = source.samples[0].shift;
    for (data, alone) in &fresh {
        writer
            .shifted_sample(0, data, duration, *alone, shift)
            .map_err(|_| DRIVE)?;
        done += 1;
        add_sound(
            (done * step * i64::from(RATE) / units + 4800).min(total),
            &mut writer,
        )?;
    }
    for index in key..key + copied {
        let sample = source.samples[index];
        let mut data = source
            .read(index)
            .map_err(|_| Error::Unsupported("this file, it is damaged"))?;
        // After pictures of another encoder, the old one's settings have to come again.
        if index == key && before > 0 && !has_sets(&data) {
            let mut whole = sets.clone().unwrap_or_default();
            whole.append(&mut data);
            data = whole;
        }
        writer
            .shifted_sample(0, &data, sample.duration, sample.key, sample.shift)
            .map_err(|_| DRIVE)?;
        done += 1;
        add_sound(
            (done * step * i64::from(RATE) / units + 4800).min(total),
            &mut writer,
        )?;
        if done % 30 == 0 && !progress(done as f32 / (before + copied) as f32) {
            drop(writer);
            let _ = std::fs::remove_file(file);
            return Err(Error::Unsupported("a cancelled export"));
        }
    }
    add_sound(total + 1, &mut writer)?;
    writer.finish().map_err(|_| DRIVE)?;
    Ok(true)
}

/// Whether a picture with lengths in front of its units brings its parameter sets along.
fn has_sets(data: &[u8]) -> bool {
    let mut at = 0;
    while let Some(head) = data.get(at..at + 5) {
        if head[4] & 31 == 7 {
            return true;
        }
        at += 4 + u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    }
    false
}

/// Encodes the pictures between the start of the cut and the first one that can be copied, with
/// so much data that no difference is visible.
fn encode_start(gpu: &Gpu, file: &Path, start: i64, count: usize, fps: u32) -> Result<Fresh> {
    let mut reader = VideoReader::open(gpu, file)?;
    let size = (reader.width, reader.height);
    let out: Rc<RefCell<Fresh>> = Rc::default();
    let converter = Converter::new(gpu, Method::Pixel, size, size)?;
    let per_second = u64::from(size.0) * u64::from(size.1) * u64::from(fps);
    // Close to one bit for every pixel, several times what a recording has.
    let bitrate = per_second.clamp(20_000_000, 160_000_000) as u32;
    let settings = Settings {
        width: size.0,
        height: size.1,
        fps,
        bitrate,
        max_bitrate: bitrate / 4 * 5,
    };
    let mut problem = Error::Unsupported("a video encoder on this PC");
    let mut encoder: Option<Box<dyn Encoder>> = None;
    for kind in encode::order(true, Kind::Nvidia) {
        let pictures = (0..encode::pictures(120))
            .map(|_| converter.create_output(size.0, size.1))
            .collect::<Result<_>>()?;
        let sink = {
            let out = out.clone();
            move |packet: Packet| {
                let mut data = Vec::with_capacity(packet.data.len() + 16);
                for unit in mp4::units(packet.data) {
                    data.extend((unit.len() as u32).to_be_bytes());
                    data.extend(unit);
                }
                out.borrow_mut().push((data, packet.keyframe));
            }
        };
        match encode::open(kind, gpu, &settings, pictures, Box::new(sink)) {
            Ok(made) => {
                encoder = Some(made);
                break;
            }
            Err(error) => problem = error,
        }
    }
    let Some(mut encoder) = encoder else {
        return Err(problem);
    };
    reader.seek(start)?;
    let near = 10_000_000 / i64::from(fps) / 2;
    let area = D3D11_BOX {
        left: 0,
        top: 0,
        front: 0,
        right: size.0,
        bottom: size.1,
        back: 1,
    };
    let mut taken = 0;
    while taken < count {
        let Some(decoded) = reader.read()? else {
            break;
        };
        if decoded.time < start - near {
            continue;
        }
        // The encoder works beside the decoder and may need a moment.
        let index = loop {
            if let Some(index) = encoder.acquire(None)? {
                break index;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        unsafe {
            let picture = &encoder.picture(index).texture;
            gpu.context.CopySubresourceRegion(
                picture,
                0,
                0,
                0,
                0,
                &decoded.texture,
                decoded.slice,
                Some(&area),
            );
            gpu.context.Flush();
        }
        encoder.submit(index, taken as u64)?;
        taken += 1;
    }
    encoder.finish()?;
    drop(encoder);
    Ok(out.take())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_when_nothing_was_changed() {
        let video = Video {
            size: (1920, 1080),
            full: 9 * SECOND,
            span: 3 * SECOND,
            ..Default::default()
        };
        let item = Item {
            length: 3 * SECOND,
            content: Content::Video(video),
            ..Default::default()
        };
        let mut project = Project::default();
        let id = project.append(item, 0);
        assert!(untouched(&project).is_some());
        // Only sound: that is mixed anew anyway.
        project.item_mut(id).unwrap().sound.volume = Value::fixed(0.4);
        assert!(untouched(&project).is_some());
        let changes: [fn(&mut Project); 5] = [
            |p| (p.width, p.height) = (1080, 1920),
            |p| p.tracks[0].items[0].look.contrast = 0.1,
            |p| {
                p.tracks[0].items[0]
                    .effects
                    .push(Effect::new(EffectKind::Glow))
            },
            |p| p.set_speed(p.tracks[0].items[0].id, Speed::even(2.)),
            |p| drop(p.split(&[p.tracks[0].items[0].id], SECOND)),
        ];
        for (index, change) in changes.iter().enumerate() {
            let mut changed = project.clone();
            change(&mut changed);
            assert!(untouched(&changed).is_none(), "change {index}");
        }
    }
}
