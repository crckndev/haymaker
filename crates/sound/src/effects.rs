//! Sound effects that are calculated instead of recorded, so there is nothing to license.

use std::collections::HashMap;
use std::f32::consts::TAU;
use std::sync::{Arc, LazyLock, Mutex};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

const RATE: f32 = 48_000.;

pub struct SoundEffect {
    pub id: &'static str,
    pub name: &'static str,
    pub group: &'static str,
    /// Seconds.
    pub length: f32,
}

const fn effect(
    id: &'static str,
    name: &'static str,
    group: &'static str,
    length: f32,
) -> SoundEffect {
    SoundEffect {
        id,
        name,
        group,
        length,
    }
}

static ALL: [SoundEffect; 26] = [
    effect("whoosh", "Whoosh", "Movement", 0.5),
    effect("whoosh fast", "Fast whoosh", "Movement", 0.28),
    effect("whoosh deep", "Deep whoosh", "Movement", 0.9),
    effect("swipe", "Swipe", "Movement", 0.2),
    effect("rise short", "Short rise", "Movement", 1.0),
    effect("rise", "Rise", "Movement", 2.0),
    effect("fall", "Fall", "Movement", 1.2),
    effect("hit", "Hit", "Impact", 0.7),
    effect("boom", "Boom", "Impact", 2.2),
    effect("punch", "Punch", "Impact", 0.3),
    effect("drop", "Bass drop", "Impact", 1.8),
    effect("slam", "Slam", "Impact", 1.2),
    effect("reverse hit", "Reversed hit", "Impact", 1.0),
    effect("hitmarker", "Hit marker", "Game", 0.12),
    effect("headshot", "Headshot", "Game", 0.45),
    effect("coin", "Coin", "Game", 0.5),
    effect("level up", "Level up", "Game", 0.9),
    effect("fail", "Fail", "Game", 1.1),
    effect("error", "Error", "Game", 0.5),
    effect("click", "Click", "Small", 0.05),
    effect("pop", "Pop", "Small", 0.14),
    effect("tick", "Tick", "Small", 0.06),
    effect("shutter", "Camera", "Small", 0.22),
    effect("scratch", "Record scratch", "Retro", 0.55),
    effect("glitch", "Glitch", "Retro", 0.6),
    effect("tape stop", "Tape stop", "Retro", 1.0),
];

pub fn sound_effects() -> &'static [SoundEffect] {
    &ALL
}

/// The samples of an effect, in stereo.
pub fn samples(id: &str) -> Option<Arc<[f32]>> {
    static MADE: LazyLock<Mutex<HashMap<String, Arc<[f32]>>>> = LazyLock::new(Mutex::default);
    let mut made = MADE.lock().unwrap();
    if let Some(samples) = made.get(id) {
        return Some(samples.clone());
    }
    let length = match id {
        "test tone" => 4.,
        _ => ALL.iter().find(|e| e.id == id)?.length,
    };
    let samples: Arc<[f32]> = make(id, length).into();
    made.insert(id.to_owned(), samples.clone());
    Some(samples)
}

/// What is being played. Windows reads from this memory until it is done.
static PLAYING: Mutex<Option<Vec<u8>>> = Mutex::new(None);

/// Plays an effect on the default device, and stops the one before.
pub fn play(id: &str, volume: f32) {
    let Some(samples) = samples(id) else {
        return;
    };
    let volume = volume.clamp(0., 1.) * 32767.;
    let data: Vec<u8> = samples
        .iter()
        .flat_map(|s| ((s * volume) as i16).to_le_bytes())
        .collect();
    let rate = RATE as u32;
    let mut wave = Vec::with_capacity(data.len() + 44);
    wave.extend(b"RIFF");
    wave.extend((data.len() as u32 + 36).to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16u32.to_le_bytes());
    // Plain samples, two channels.
    wave.extend([1, 0, 2, 0]);
    wave.extend(rate.to_le_bytes());
    wave.extend((rate * 4).to_le_bytes());
    wave.extend([4, 0, 16, 0]);
    wave.extend(b"data");
    wave.extend((data.len() as u32).to_le_bytes());
    wave.extend(data);
    quiet();
    let flags = SND_MEMORY | SND_ASYNC | SND_NODEFAULT;
    let mut playing = PLAYING.lock().unwrap();
    let wave = playing.insert(wave);
    let _ = unsafe { PlaySoundW(PCWSTR(wave.as_ptr().cast()), None, flags) };
}

/// Stops what `play` started.
pub fn quiet() {
    let mut playing = PLAYING.lock().unwrap();
    if playing.is_some() {
        let _ = unsafe { PlaySoundW(PCWSTR::null(), None, SND_NODEFAULT) };
        *playing = None;
    }
}

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1 << 23) as f32 - 1.
    }
}

/// A filter that lets a band of frequencies through and can move while it runs.
#[derive(Default)]
struct Band {
    low: f32,
    band: f32,
}

impl Band {
    fn run(&mut self, input: f32, pitch: f32, narrow: f32) -> f32 {
        let f = 2. * (std::f32::consts::PI * (pitch / RATE).min(0.23)).sin();
        self.low += f * self.band;
        let high = input - self.low - narrow * self.band;
        self.band += f * high;
        self.band
    }
}

fn make(id: &str, length: f32) -> Vec<f32> {
    let count = (length * RATE) as usize;
    let mut noise = Noise(
        id.bytes()
            .fold(0x9e37_79b9_u32, |h, b| h.rotate_left(5) ^ u32::from(b))
            | 1,
    );
    let (mut left, mut right, mut low) = (Band::default(), Band::default(), Band::default());
    let mut phase = 0f32;
    let mut turn = |pitch: f32| {
        phase = (phase + pitch / RATE).fract();
        phase
    };
    let hump = |t: f32, peak: f32| {
        if t < peak {
            (t / peak).powi(2)
        } else {
            ((1. - t) / (1. - peak)).max(0.).powf(1.6)
        }
    };
    let mut out = Vec::with_capacity(count * 2);
    for n in 0..count {
        let s = n as f32 / RATE;
        let t = n as f32 / count as f32;
        let decay = |by: f32| (-s * by).exp();
        // Noise that sweeps by, louder on one side and then on the other.
        let mut sweep = |from: f32, to: f32, peak: f32, narrow: f32, loud: f32| {
            let pitch = from
                * (to / from).powf(if t < peak {
                    t / peak
                } else {
                    1. - (t - peak) / (1. - peak) * 0.8
                });
            let (a, b) = (
                left.run(noise.next(), pitch, narrow),
                right.run(noise.next(), pitch * 1.06, narrow),
            );
            let volume = hump(t, peak) * loud;
            [a * volume * (1.25 - t * 0.7), b * volume * (0.55 + t * 0.7)]
        };
        let mono = |v: f32| [v, v];
        let sample = match id {
            "whoosh" => sweep(260., 2600., 0.45, 0.55, 0.55),
            "whoosh fast" => sweep(500., 5200., 0.4, 0.6, 0.55),
            "whoosh deep" => sweep(90., 900., 0.5, 0.5, 0.9),
            "swipe" => sweep(1200., 8000., 0.3, 0.7, 0.4),
            "rise short" | "rise" => {
                let [a, b] = sweep(300., 7000., 0.97, 0.4, 0.4);
                let tone = (turn(110. * 8f32.powf(t)) * TAU).sin() * t * t * 0.28;
                [a + tone, b + tone]
            }
            "fall" => mono(((turn(900. * 0.08f32.powf(t)) * TAU).sin() * 0.5) * (1. - t).powf(0.7)),
            "hit" => mono(
                (turn(150. * decay(16.) + 46.) * TAU).sin() * decay(7.) * 0.85
                    + low.run(noise.next(), 1800., 0.9) * decay(28.) * 0.7,
            ),
            "boom" => mono(
                (turn(90. * decay(5.) + 34.) * TAU).sin() * decay(2.2) * 0.9
                    + low.run(noise.next(), 240., 0.8) * decay(3.) * 0.8,
            ),
            "punch" => mono(
                (turn(260. * decay(40.) + 60.) * TAU).sin() * decay(17.) * 0.9
                    + low.run(noise.next(), 2600., 0.8) * decay(60.) * 0.6,
            ),
            "drop" => {
                mono((turn(210. * 0.13f32.powf(t) + 26.) * TAU).sin() * (1. - t).powf(0.5) * 0.85)
            }
            "slam" => mono(
                (turn(120. * decay(9.) + 40.) * TAU).sin() * decay(4.) * 0.8
                    + low.run(noise.next(), 900. * decay(2.) + 200., 0.5) * decay(6.) * 0.9,
            ),
            "reverse hit" => {
                let back = 1. - t;
                mono(
                    (turn(46. + 100. * t.powi(6)) * TAU).sin() * t.powi(3) * 0.7
                        + low.run(noise.next(), 600. + 2500. * t, 0.7) * (-back * 7.).exp() * 0.6,
                )
            }
            "hitmarker" => mono(
                low.run(noise.next(), 4200., 0.35) * decay(70.) * 0.8
                    + (turn(2100.) * TAU).sin() * decay(90.) * 0.4,
            ),
            "headshot" => mono(
                (s * 2350. * TAU).sin() * decay(11.) * 0.34
                    + (s * 3520. * TAU).sin() * decay(15.) * 0.22
                    + noise.next() * decay(120.) * 0.4,
            ),
            "coin" => {
                let pitch = if s < 0.08 { 988. } else { 1319. };
                mono(
                    ((turn(pitch) - 0.5).signum() * 0.6 + (phase_sin(s, pitch)) * 0.4)
                        * decay(if s < 0.08 { 0. } else { 6. })
                        * 0.22,
                )
            }
            "level up" => {
                let step = [523., 659., 784., 1047., 1319., 1568.][((t * 7.) as usize).min(5)];
                let wave = turn(step);
                mono((4. * (wave - 0.5).abs() - 1.) * (1. - t).powf(0.6) * 0.32)
            }
            "fail" => {
                let step = [392., 370., 349., 311.][((t * 4.) as usize).min(3)];
                let wobble = if t > 0.75 {
                    1. + 0.03 * (s * 38.).sin()
                } else {
                    1.
                };
                mono(
                    (2. * turn(step * wobble) - 1.)
                        * (1. - (t * 4.).fract()).powf(0.3)
                        * 0.24
                        * (1. - t * 0.4),
                )
            }
            "error" => mono(
                (turn(if t < 0.5 { 190. } else { 150. }) - 0.5).signum()
                    * 0.2
                    * f32::from(u8::from((t * 2.).fract() < 0.8)),
            ),
            "click" => mono(low.run(noise.next(), 3000., 0.4) * decay(150.)),
            "pop" => mono((turn(420. + 900. * t) * TAU).sin() * decay(32.) * 0.6),
            "tick" => mono((turn(1800.) * TAU).sin() * decay(110.) * 0.5),
            "shutter" => {
                let second = (s - 0.11).max(0.);
                let burst = decay(90.)
                    + if s > 0.11 {
                        (-second * 75.).exp() * 0.8
                    } else {
                        0.
                    };
                mono(low.run(noise.next(), 2400., 0.5) * burst * 0.8)
            }
            "scratch" => {
                let speed = (t * 3. * TAU).sin();
                mono(
                    (low.run(noise.next(), 500. + 2600. * speed.abs(), 0.25) * 0.5
                        + (2. * turn(140. + 700. * speed.abs()) - 1.) * 0.25)
                        * speed.abs().sqrt()
                        * hump(t, 0.2).sqrt(),
                )
            }
            "glitch" => {
                let cell = (t * 22.).floor();
                let kind = (cell * 7.31).sin().abs();
                let on = f32::from(u8::from((cell * 3.77).sin() > -0.35));
                mono(
                    on * if kind > 0.55 {
                        (turn(200. + kind * 2600.) - 0.5).signum() * 0.2
                    } else {
                        noise.next() * 0.25
                    },
                )
            }
            "tape stop" => mono(
                ((2. * turn(330. * (1. - t).powi(2) + 1.) - 1.) * 0.3
                    + low.run(noise.next(), 900. * (1. - t) + 60., 0.6) * 0.3)
                    * (1. - t).sqrt(),
            ),
            "test tone" => mono((s * 440. * TAU).sin() * 0.4),
            _ => [0., 0.],
        };
        // Ends without a click.
        let end = ((count - n) as f32 / 240.).min(1.);
        out.extend(sample.map(|v| (v * end).clamp(-1., 1.)));
    }
    out
}

fn phase_sin(s: f32, pitch: f32) -> f32 {
    (s * pitch * TAU).sin()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_effect_is_audible_and_clean() {
        for effect in sound_effects() {
            let samples = samples(effect.id).unwrap();
            assert_eq!(
                samples.len(),
                (effect.length * RATE) as usize * 2,
                "{}",
                effect.id
            );
            let loudest = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
            assert!(
                (0.12..=1.).contains(&loudest),
                "{} reaches {loudest}",
                effect.id
            );
            assert!(samples.iter().all(|s| s.is_finite()), "{}", effect.id);
            let pinned = samples.iter().filter(|s| s.abs() >= 1.).count();
            assert!(
                pinned < samples.len() / 200,
                "{} is cut off {pinned} times",
                effect.id
            );
            assert!(
                samples[samples.len() - 1].abs() < 0.02,
                "{} ends quietly",
                effect.id
            );
        }
        assert!(samples_of_unknown().is_none());
    }

    fn samples_of_unknown() -> Option<Arc<[f32]>> {
        samples("no such sound")
    }
}
