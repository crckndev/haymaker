//! Made-up sound: shots and steps for the game, mumbling for voice chat and the microphone.

use crate::Result;
use crate::scene::{Story, shots};
use std::f32::consts::TAU;
use std::path::Path;

const RATE: f32 = 48_000.0;

/// The mix first, then game, voice chat and microphone. One channel each.
pub fn make(story: &Story, seconds: f32) -> [Vec<f32>; 4] {
    let length = (seconds * RATE) as usize;
    let mut random = Random(story.seed.to_bits() | 1);
    let game = game(story, length, &mut random);

    let mut voice = vec![0.0; length];
    let mut at = 0.8 + random.unit() * 1.5;
    while at < seconds - 1.0 {
        let span = 0.7 + random.unit() * 1.6;
        speak(&mut voice, at, span, 118.0, 0.2, &mut random);
        at += span + 0.8 + random.unit() * 3.2;
    }
    let mut mic = vec![0.0; length];
    for (index, kill) in story.kills.iter().enumerate() {
        let excited = 1.0 + index as f32 * 0.12;
        speak(
            &mut mic,
            kill + 0.35,
            0.5 + random.unit() * 0.7,
            165.0 * excited,
            0.17 * excited,
            &mut random,
        );
    }
    if story.kills.is_empty() {
        speak(&mut mic, seconds * 0.45, 1.6, 170.0, 0.2, &mut random);
    }
    let game = level(game, 0.6);
    let voice = level(voice, 0.28);
    let mic = level(mic, 0.32);
    let mix = (0..length)
        .map(|i| (game[i] + voice[i] + mic[i]).clamp(-1.0, 1.0))
        .collect();
    [mix, game, voice, mic]
}

/// Scales a track so that its loudest moment reaches `peak`.
fn level(mut track: Vec<f32>, peak: f32) -> Vec<f32> {
    let loudest = track
        .iter()
        .fold(0f32, |most, sample| most.max(sample.abs()));
    if loudest > 0.0 {
        track
            .iter_mut()
            .for_each(|sample| *sample *= peak / loudest);
    }
    track
}

fn game(story: &Story, length: usize, random: &mut Random) -> Vec<f32> {
    let mut out = vec![0.0; length];
    let mut low = 0.0;
    for sample in &mut out {
        low += (random.noise() - low) * 0.012;
        *sample += low * 0.12;
    }
    let seconds = length as f32 / RATE;
    let mut step = 0.3;
    while step < seconds {
        let hard = 0.08 + random.unit() * 0.16;
        thump(&mut out, step, 78.0, 34.0, hard, random);
        step += 0.33;
    }
    for &kill in story.kills {
        for shot in shots(kill, story.knife) {
            if story.knife {
                thump(&mut out, shot, 210.0, 24.0, 0.3, random);
            } else {
                gunshot(&mut out, shot, 0.55, random);
            }
        }
    }
    // Someone else's fight, far away.
    let mut distant = 1.6;
    while distant < seconds - 1.0 {
        let far = 0.03 + random.unit() * 0.12;
        for n in 0..3 + (random.unit() * 6.0) as usize {
            gunshot(&mut out, distant + n as f32 * 0.11, far, random);
        }
        distant += 2.6 + random.unit() * 3.0;
    }
    out
}

fn gunshot(out: &mut [f32], at: f32, volume: f32, random: &mut Random) {
    let mut smooth = 0.0;
    add(out, at, 0.55, |t| {
        smooth += (random.noise() - smooth) * (0.75 * (-t * 14.0).exp() + 0.06);
        let crack = smooth * (-t * 26.0).exp() * 1.5;
        let boom = (TAU * 74.0 * t).sin() * (-t * 19.0).exp() * 0.8;
        (crack + boom + smooth * (-t * 6.0).exp() * 0.25) * volume
    });
}

fn thump(out: &mut [f32], at: f32, pitch: f32, decay: f32, volume: f32, random: &mut Random) {
    let mut smooth = 0.0;
    add(out, at, 0.2, |t| {
        smooth += (random.noise() - smooth) * 0.1;
        ((TAU * pitch * t * (1.0 - t)).sin() + smooth * 1.4) * (-t * decay).exp() * volume
    });
}

/// Nonsense syllables: a buzzing voice through two resonances that wander between vowels.
fn speak(out: &mut [f32], at: f32, span: f32, pitch: f32, volume: f32, random: &mut Random) {
    const VOWELS: [(f32, f32); 5] = [
        (730.0, 1090.0),
        (530.0, 1840.0),
        (390.0, 1990.0),
        (570.0, 840.0),
        (440.0, 1020.0),
    ];
    let mut start = at;
    while start < at + span {
        let long = 0.11 + random.unit() * 0.1;
        let (first, second) = VOWELS[(random.unit() * 4.99) as usize];
        let height = pitch * (1.08 - 0.2 * (start - at) / span) * (0.94 + random.unit() * 0.12);
        let (mut a, mut b) = (Resonance::new(first, 90.0), Resonance::new(second, 130.0));
        let mut phase = 0.0f32;
        add(out, start, long, |t| {
            phase = (phase + height / RATE).fract();
            let buzz = 1.0 - 2.0 * phase;
            let shape = (std::f32::consts::PI * (t / long).min(1.0)).sin().powf(0.6);
            (a.run(buzz) + 0.55 * b.run(buzz)) * shape * volume
        });
        start += long + 0.02 + random.unit() * 0.05;
    }
}

struct Resonance {
    gain: f32,
    back: (f32, f32),
    past: (f32, f32),
}

impl Resonance {
    fn new(pitch: f32, width: f32) -> Self {
        let r = (-std::f32::consts::PI * width / RATE).exp();
        let turn = 2.0 * r * (TAU * pitch / RATE).cos();
        Self {
            gain: 1.0 - r,
            back: (turn, -r * r),
            past: (0.0, 0.0),
        }
    }

    fn run(&mut self, input: f32) -> f32 {
        let out = input * self.gain + self.past.0 * self.back.0 + self.past.1 * self.back.1;
        self.past = (out, self.past.0);
        out
    }
}

fn add(out: &mut [f32], at: f32, span: f32, mut sample: impl FnMut(f32) -> f32) {
    let start = (at.max(0.0) * RATE) as usize;
    for index in 0..(span * RATE) as usize {
        let value = sample(index as f32 / RATE);
        if let Some(slot) = out.get_mut(start + index) {
            *slot += value;
        }
    }
}

struct Random(u32);

impl Random {
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1 << 24) as f32
    }

    fn noise(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
}

/// Writes one channel as 16-bit stereo.
pub fn write_wav(path: &Path, samples: &[f32]) -> Result<()> {
    let size = samples.len() as u32 * 4;
    let rate = RATE as u32;
    let mut bytes = Vec::with_capacity(size as usize + 44);
    bytes.extend(b"RIFF");
    bytes.extend((size + 36).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend([1, 0, 2, 0]);
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * 4).to_le_bytes());
    bytes.extend([4, 0, 16, 0]);
    bytes.extend(b"data");
    bytes.extend(size.to_le_bytes());
    for sample in samples {
        let value = ((sample.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes();
        bytes.extend([value[0], value[1], value[0], value[1]]);
    }
    Ok(std::fs::write(path, bytes)?)
}
