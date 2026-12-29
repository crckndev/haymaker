//! Mixes the sound of an edit, 48 000 times a second, in stereo.

use crate::effects;
use crate::model::*;
use gpu::Result;
use media::{AudioReader, RATE};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

const SECONDS: i64 = RATE as i64;
/// Seconds of decoded sound that are kept in memory.
const KEPT: usize = 90;
/// Length of the pieces that stretched sound is made of, and how far each may move to fit.
const HOP: usize = 1024;
const REACH: i64 = 420;

fn frames(time: Time) -> i64 {
    time * SECONDS / SECOND
}

fn time_of(frame: i64) -> Time {
    frame * SECOND / SECONDS
}

/// One sound track of a file, decoded a second at a time.
struct Tape {
    reader: Option<AudioReader>,
    /// Where the reader continues, and samples it gave that belong to the next second.
    next: i64,
    rest: Vec<f32>,
}

#[derive(Default)]
struct Shelf {
    tapes: HashMap<(PathBuf, u32), Tape>,
    seconds: HashMap<(PathBuf, u32, i64), (u64, Arc<[i16]>)>,
    clock: u64,
}

impl Shelf {
    fn second(&mut self, file: &PathBuf, stream: u32, index: i64) -> Arc<[i16]> {
        self.clock += 1;
        let key = (file.clone(), stream, index);
        if let Some(kept) = self.seconds.get_mut(&key) {
            kept.0 = self.clock;
            return kept.1.clone();
        }
        let tape = self
            .tapes
            .entry((file.clone(), stream))
            .or_insert_with(|| Tape {
                reader: AudioReader::open(file, stream).ok(),
                next: -1,
                rest: Vec::new(),
            });
        let samples: Arc<[i16]> = tape.read(index).unwrap_or_default().into();
        if self.seconds.len() >= KEPT {
            let oldest = self
                .seconds
                .iter()
                .min_by_key(|s| s.1.0)
                .map(|s| s.0.clone());
            oldest.map(|key| self.seconds.remove(&key));
        }
        self.seconds.insert(key, (self.clock, samples.clone()));
        samples
    }

    /// Fills `out` with stereo samples that start at a frame of the file. Silence outside of it.
    fn read(&mut self, file: &PathBuf, stream: u32, from: i64, out: &mut [f32]) {
        let mut at = from;
        let mut done = 0;
        while done < out.len() {
            let index = at.div_euclid(SECONDS);
            let inside = at.rem_euclid(SECONDS) as usize * 2;
            let count = (SECONDS as usize * 2 - inside).min(out.len() - done);
            let part = &mut out[done..done + count];
            part.fill(0.);
            if index >= 0 {
                let second = self.second(file, stream, index);
                let known = second.get(inside..).unwrap_or_default();
                for (slot, &sample) in part.iter_mut().zip(known) {
                    *slot = f32::from(sample) / 32768.;
                }
            }
            done += count;
            at += count as i64 / 2;
        }
    }
}

impl Tape {
    fn read(&mut self, index: i64) -> Result<Vec<i16>> {
        let Some(reader) = &mut self.reader else {
            return Ok(Vec::new());
        };
        let whole = SECONDS as usize * 2;
        let start = index * SECONDS;
        let mut samples = std::mem::take(&mut self.rest);
        if self.next != index {
            samples.clear();
            reader.seek(index * 10_000_000)?;
            // Sound is packed in blocks. Whatever comes before the second is dropped, and a
            // block that starts late leaves silence.
            if let Some(time) = reader.read(&mut samples)? {
                let early = start - time * SECONDS / 10_000_000;
                if early > 0 {
                    samples.drain(..(early as usize * 2).min(samples.len()));
                } else {
                    samples.splice(
                        ..0,
                        std::iter::repeat_n(0., (-early).min(SECONDS) as usize * 2),
                    );
                }
            }
        }
        while samples.len() < whole && reader.read(&mut samples)?.is_some() {}
        self.rest = samples.split_off(whole.min(samples.len()));
        self.next = index + 1;
        Ok(samples
            .iter()
            .map(|s| (s.clamp(-1., 1.) * 32767.) as i16)
            .collect())
    }
}

/// Stretched sound of one item, made of overlapping pieces.
#[derive(Default)]
struct Stretch {
    /// The piece that comes next, and samples that are finished but not used.
    piece: i64,
    ready: Vec<f32>,
    /// The fading half of the last piece, and where in the file it goes on.
    tail: Vec<f32>,
    follow: i64,
    /// The frame of the item that is asked for next.
    expected: i64,
}

#[derive(Default)]
struct Voice {
    stretch: Stretch,
    /// For the noise gate: how loud it is, and how loud the quiet parts are.
    level: f32,
    floor: f32,
    gate: f32,
    used: u64,
}

#[derive(Default)]
pub struct Mixer {
    shelf: Shelf,
    voices: HashMap<(u64, u32), Voice>,
    /// How far music is turned down at the moment.
    ducked: f32,
    clock: u64,
}

/// One thing that sounds: an item, or one of the tracks of a video.
struct Part<'a> {
    item: &'a Item,
    source: Source<'a>,
    stream: u32,
    volume: f32,
    role: Role,
    speed: &'a Speed,
    from: Time,
    span: Time,
    reverse: bool,
    keep_pitch: bool,
}

enum Source<'a> {
    File(&'a PathBuf),
    Memory(Arc<[f32]>),
}

fn parts(project: &Project) -> impl Iterator<Item = Part<'_>> {
    let items = project
        .tracks
        .iter()
        .filter(|t| !t.muted)
        .flat_map(|t| &t.items);
    items
        .filter(|i| !i.sound.muted)
        .flat_map(|item| -> Vec<Part<'_>> {
            match &item.content {
                Content::Video(v) if !v.freeze => {
                    let heard = v.streams.iter().filter(|s| !s.muted && s.volume > 0.);
                    heard
                        .map(|s| Part {
                            item,
                            source: Source::File(&v.file),
                            stream: s.index,
                            volume: s.volume,
                            role: s.role,
                            speed: &v.speed,
                            from: v.from,
                            span: v.span,
                            reverse: v.reverse,
                            keep_pitch: v.keep_pitch,
                        })
                        .collect()
                }
                Content::Sound(s) => {
                    let (source, stream) = match &s.source {
                        SoundSource::File(file, stream) => (Source::File(file), *stream),
                        SoundSource::Effect(name) => match effects::samples(name) {
                            Some(samples) => (Source::Memory(samples), 0),
                            None => return Vec::new(),
                        },
                    };
                    vec![Part {
                        item,
                        source,
                        stream,
                        volume: 1.,
                        role: s.role,
                        speed: &s.speed,
                        from: s.from,
                        span: s.span,
                        reverse: false,
                        keep_pitch: s.keep_pitch,
                    }]
                }
                _ => Vec::new(),
            }
        })
}

impl Part<'_> {
    /// The file frame that plays at a frame of the item.
    fn file_frame(&self, frame: i64) -> f64 {
        let covered = self.speed.covered(time_of(frame), self.span);
        let time = if self.reverse {
            self.from + self.span - covered
        } else {
            self.from + covered
        };
        time as f64 * SECONDS as f64 / SECOND as f64
    }

    fn read(&self, shelf: &mut Shelf, from: i64, out: &mut [f32]) {
        match &self.source {
            Source::File(file) => shelf.read(file, self.stream, from, out),
            Source::Memory(samples) => {
                for (n, slot) in out.iter_mut().enumerate() {
                    let at = from * 2 + n as i64;
                    *slot = usize::try_from(at)
                        .ok()
                        .and_then(|at| samples.get(at))
                        .copied()
                        .unwrap_or(0.);
                }
            }
        }
    }
}

impl Stretch {
    /// Sound at another speed but the same pitch: short pieces are taken from where the file
    /// should be, moved a little so that they continue the one before.
    fn fill(&mut self, part: &Part, shelf: &mut Shelf, frame: i64, out: &mut [f32]) {
        if self.tail.is_empty() || self.expected != frame {
            *self = Self {
                piece: frame.div_euclid(HOP as i64) - 1,
                tail: vec![0.; HOP * 2],
                follow: i64::MIN,
                ..Default::default()
            };
            self.make(part, shelf);
            self.ready.clear();
            self.make(part, shelf);
            self.ready
                .drain(..frame.rem_euclid(HOP as i64) as usize * 2);
        }
        while self.ready.len() < out.len() {
            self.make(part, shelf);
        }
        out.copy_from_slice(&self.ready[..out.len()]);
        self.ready.drain(..out.len());
        self.expected = frame + out.len() as i64 / 2;
    }

    fn make(&mut self, part: &Part, shelf: &mut Shelf) {
        let wanted = part.file_frame(self.piece * HOP as i64).round() as i64;
        let mut best = wanted;
        if self.follow != i64::MIN {
            let mut goal = vec![0.; HOP * 2];
            part.read(shelf, self.follow, &mut goal);
            let mut near = vec![0.; (HOP + 2 * REACH as usize) * 2];
            part.read(shelf, wanted - REACH, &mut near);
            let fit = |shift: i64, step: usize| {
                let at = (shift + REACH) as usize * 2;
                let (mut same, mut power) = (0f32, 1e-3f32);
                for n in (0..HOP * 2).step_by(step) {
                    same += goal[n] * near[at + n];
                    power += near[at + n] * near[at + n];
                }
                same / power.sqrt()
            };
            let pick = |shifts: &mut dyn Iterator<Item = i64>, step| {
                shifts
                    .map(|s| (fit(s, step), s))
                    .fold((f32::MIN, 0), |a, b| if b.0 > a.0 { b } else { a })
                    .1
            };
            let rough = pick(&mut (-REACH..=REACH).step_by(6), 14);
            let fine = pick(&mut ((rough - 5).max(-REACH)..=(rough + 5).min(REACH)), 6);
            best = wanted + fine;
        }
        let mut piece = vec![0.; HOP * 4];
        part.read(shelf, best, &mut piece);
        let rise =
            |n: usize| 0.5 - 0.5 * (std::f32::consts::PI * (n / 2) as f32 / HOP as f32).cos();
        self.ready
            .extend((0..HOP * 2).map(|n| self.tail[n] + piece[n] * rise(n)));
        self.tail = (0..HOP * 2)
            .map(|n| piece[HOP * 2 + n] * (1. - rise(n)))
            .collect();
        self.follow = best + HOP as i64;
        self.piece += 1;
    }
}

/// Loud peaks are bent instead of cut.
pub fn soften(sample: f32) -> f32 {
    const KNEE: f32 = 0.8;
    let loud = sample.abs();
    if loud <= KNEE {
        return sample;
    }
    let over = (loud - KNEE) / (1. - KNEE);
    sample.signum() * (KNEE + (1. - KNEE) * over.tanh())
}

impl Mixer {
    /// Fills `out` with stereo samples of the edit from a frame on.
    pub fn mix(&mut self, project: &Project, from: i64, out: &mut [f32]) {
        self.clock += 1;
        out.fill(0.);
        let count = out.len() / 2;
        let (start, end) = (time_of(from), time_of(from + count as i64) + 1);
        let mut music = vec![0.; out.len()];
        let mut block = vec![0.; out.len()];
        let mut talk = 0f32;
        for part in parts(project).filter(|p| p.item.start < end && p.item.end() > start) {
            let voice = self.voices.entry((part.item.id, part.stream)).or_default();
            voice.used = self.clock;
            let frame = from - frames(part.item.start);
            let even = part.speed.curve.is_empty() && (part.speed.factor - 1.).abs() < 1e-4;
            if even && !part.reverse {
                part.read(
                    &mut self.shelf,
                    part.file_frame(frame).round() as i64,
                    &mut block,
                );
            } else if part.keep_pitch && !part.reverse {
                voice
                    .stretch
                    .fill(&part, &mut self.shelf, frame, &mut block);
            } else {
                let (a, b) = (
                    part.file_frame(frame),
                    part.file_frame(frame + count as i64),
                );
                let low = a.min(b).floor() as i64;
                let mut source = vec![0.; ((a.max(b).ceil() as i64 - low) as usize + 2) * 2];
                part.read(&mut self.shelf, low, &mut source);
                for n in 0..count {
                    let at = a + (b - a) * n as f64 / count as f64 - low as f64;
                    let (whole, rest) = (at as usize * 2, at.fract() as f32);
                    for c in 0..2 {
                        block[n * 2 + c] =
                            source[whole + c] * (1. - rest) + source[whole + 2 + c] * rest;
                    }
                }
            }
            if part.item.sound.clean {
                voice.clean(&mut block);
            }
            let sound = &part.item.sound;
            let (first, last) = (
                sound.volume.at(time_of(frame)),
                sound.volume.at(time_of(frame + count as i64)),
            );
            let length = frames(part.item.length);
            // A few milliseconds at each edge, because a hard cut clicks.
            let rise = frames(sound.fade_in).max(96) as f32;
            let fall = frames(sound.fade_out).max(96) as f32;
            let mut loudest = 0f32;
            let target: &mut [f32] = if part.role == Role::Music {
                &mut music
            } else {
                out
            };
            for n in 0..count {
                let at = frame + n as i64;
                if at < 0 || at >= length {
                    continue;
                }
                let edge = ((at as f32 + 1.) / rise)
                    .min((length - at) as f32 / fall)
                    .min(1.);
                let volume = first + (last - first) * n as f32 / count as f32;
                let gain = volume.max(0.) * part.volume * edge;
                for c in 0..2 {
                    let sample = block[n * 2 + c] * gain;
                    target[n * 2 + c] += sample;
                    loudest = loudest.max(sample.abs());
                }
            }
            if matches!(part.role, Role::Voice | Role::Mic) {
                talk = talk.max(loudest);
            }
        }
        // Music makes way quickly and comes back slowly.
        let wanted = if talk > 0.02 {
            project.master.duck.clamp(0., 1.)
        } else {
            0.
        };
        let seconds = count as f32 / RATE as f32;
        let pace = if wanted > self.ducked { 0.08 } else { 0.6 };
        let before = self.ducked;
        self.ducked += (wanted - self.ducked) * (1. - (-seconds / pace).exp());
        for (n, (slot, music)) in out.iter_mut().zip(&music).enumerate() {
            let ducked = before + (self.ducked - before) * n as f32 / (count * 2) as f32;
            *slot = soften((*slot + music * (1. - ducked * 0.88)) * project.master.volume);
        }
        let clock = self.clock;
        self.voices.retain(|_, voice| clock - voice.used < 2000);
    }
}

impl Voice {
    /// Turns the quiet between words down, following how loud that quiet is.
    fn clean(&mut self, block: &mut [f32]) {
        for pair in block.as_chunks_mut::<2>().0 {
            let loud = pair[0].abs().max(pair[1].abs());
            self.level = loud.max(self.level * 0.9995);
            self.floor = if self.floor == 0. || self.level < self.floor {
                self.level.max(1e-4)
            } else {
                self.floor * 1.000_01
            };
            let open = f32::from(u8::from(self.level > self.floor * 3.5));
            self.gate += (open - self.gate) * if open > self.gate { 0.01 } else { 0.0006 };
            pair.iter_mut().for_each(|s| *s *= 0.06 + 0.94 * self.gate);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(speed: Speed, keep_pitch: bool, length: Time) -> Project {
        let span = 4 * SECOND;
        let clip = SoundClip {
            source: SoundSource::Effect("test tone".into()),
            full: span,
            span,
            speed,
            keep_pitch,
            role: Role::Effect,
            ..Default::default()
        };
        let item = Item {
            id: 1,
            length,
            content: Content::Sound(clip),
            ..Default::default()
        };
        Project {
            tracks: vec![Track::new(1, vec![item])],
            ..Default::default()
        }
    }

    /// Counts how often the wave rises through zero in the second after the first tenth.
    fn pitch(project: &Project) -> usize {
        let mut mixer = Mixer::default();
        let mut all = Vec::new();
        for block in 0..110 {
            let mut out = vec![0.; 960];
            mixer.mix(project, block * 480, &mut out);
            all.extend(out);
        }
        let left: Vec<f32> = all.iter().step_by(2).copied().skip(4800).collect();
        left.windows(2).filter(|w| w[0] <= 0. && w[1] > 0.).count()
    }

    #[test]
    fn keeps_the_pitch_when_asked() {
        let cases = [
            (1., true, 4 * SECOND, 440),
            (2., false, 2 * SECOND, 880),
            (2., true, 2 * SECOND, 440),
            (0.5, true, 8 * SECOND, 440),
        ];
        for (speed, keep, length, wanted) in cases {
            let found = pitch(&tone(Speed::even(speed), keep, length));
            assert!(
                found.abs_diff(wanted) < 12,
                "{found} Hz at speed {speed}, keep {keep}"
            );
        }
    }

    #[test]
    fn fades_mutes_and_never_clips() {
        let mut project = tone(Speed::even(1.), true, 4 * SECOND);
        let item = &mut project.tracks[0].items[0];
        item.sound.fade_in = SECOND;
        item.sound.volume = Value::fixed(9.);
        let loud = |project: &Project, from: i64| {
            let mut out = vec![0.; 4800];
            Mixer::default().mix(project, from, &mut out);
            out.iter().fold(0f32, |m, s| m.max(s.abs()))
        };
        assert!(loud(&project, 0) < loud(&project, 60_000));
        assert!(loud(&project, 60_000) <= 1.);
        assert_eq!(loud(&project, 4 * SECONDS), 0., "nothing after the end");
        project.tracks[0].muted = true;
        assert_eq!(loud(&project, 60_000), 0.);
    }

    #[test]
    fn music_makes_way_for_voices() {
        let mut project = tone(Speed::even(1.), true, 4 * SECOND);
        let mut voice = project.tracks[0].items[0].clone();
        if let Content::Sound(s) = &mut project.tracks[0].items[0].content {
            s.role = Role::Music;
        }
        project.master.duck = 1.;
        let mut mixer = Mixer::default();
        let mut out = vec![0.; 48_000];
        mixer.mix(&project, 0, &mut out);
        assert!(mixer.ducked < 0.01);
        if let Content::Sound(s) = &mut voice.content {
            s.role = Role::Mic;
        }
        voice.id = 2;
        project.tracks.push(Track::new(2, vec![voice]));
        mixer.mix(&project, 24_000, &mut out);
        assert!(mixer.ducked > 0.9);
    }
}
