//! Finds the pieces of sound in which someone speaks, so that nothing is listened to while it is
//! quiet.

/// What the recognizer listens to: this many samples a second, one channel.
pub const HERTZ: u32 = 16_000;
/// Samples that are looked at together, 20 ms.
const PART: usize = HERTZ as usize / 50;
/// Parts from before someone speaks. The first letters are quiet.
const LEAD: usize = 15;
/// So many quiet parts end it.
const PAUSE: usize = 28;
/// Shorter pieces are clicks and coughs. Longer ones are cut, and go on in the next.
const SHORTEST: usize = 22;
const LONGEST: usize = 350;

/// Something that was said.
#[derive(Clone, Debug, PartialEq)]
pub struct Utterance {
    /// With 16 000 samples a second.
    pub samples: Vec<i16>,
    /// When it began, on the clock that `Cutter::hear` was given.
    pub time: i64,
}

/// Cuts endless sound into pieces of speech.
pub struct Cutter {
    /// Left over from the last sound, less than one new sample.
    rest: Vec<i16>,
    part: Vec<i16>,
    /// The last parts, while nobody speaks.
    lead: std::collections::VecDeque<Vec<i16>>,
    said: Vec<i16>,
    /// How loud it is while nobody speaks, in decibels.
    floor: f32,
    loud: usize,
    quiet: usize,
    speaking: bool,
    /// When the newest part began.
    time: i64,
}

impl Default for Cutter {
    fn default() -> Self {
        Self {
            rest: Vec::new(),
            part: Vec::with_capacity(PART),
            lead: Default::default(),
            said: Vec::new(),
            floor: -55.,
            loud: 0,
            quiet: 0,
            speaking: false,
            time: 0,
        }
    }
}

impl Cutter {
    /// Takes stereo sound with 48 000 samples a second, and the time of its first sample in units
    /// of 100 ns. `give` gets everything that was said, once it is over.
    pub fn hear(&mut self, time: i64, samples: &[i16], mut give: impl FnMut(Utterance)) {
        // Where this sound begins, less what is still held.
        self.time =
            time - ((self.part.len() * 3 + self.rest.len() / 2) as i64 * 10_000_000 / 48_000);
        self.rest.extend_from_slice(samples);
        let whole = self.rest.len() / 6 * 6;
        let rest = self.rest.split_off(whole);
        let taken = std::mem::replace(&mut self.rest, rest);
        for group in taken.as_chunks::<6>().0 {
            let sum: i32 = group.iter().map(|s| i32::from(*s)).sum();
            self.part.push((sum / 6) as i16);
            if self.part.len() == PART {
                let part = std::mem::replace(&mut self.part, Vec::with_capacity(PART));
                self.take(part, &mut give);
                self.time += 200_000;
            }
        }
    }

    fn take(&mut self, part: Vec<i16>, give: &mut impl FnMut(Utterance)) {
        let sum: f64 = part.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
        let level = 10. * ((sum / PART as f64 / 1_073_741_824.).max(1e-9) as f32).log10();
        let loud = level > (self.floor + 9.).max(-52.);
        if !self.speaking {
            // It follows quickly when it gets quieter, and slowly when it gets louder.
            let speed = if level < self.floor { 0.2 } else { 0.02 };
            self.floor += (level - self.floor) * speed;
            self.lead.push_back(part);
            if self.lead.len() > LEAD {
                self.lead.pop_front();
            }
            self.loud = if loud { self.loud + 1 } else { 0 };
            if self.loud >= 3 {
                self.speaking = true;
                self.quiet = 0;
                self.said = self.lead.drain(..).flatten().collect();
            }
            return;
        }
        // What never stops is not speech, but a fan or music.
        self.floor += (level - self.floor) * 0.004;
        self.said.extend(part);
        self.quiet = if loud { 0 } else { self.quiet + 1 };
        let parts = self.said.len() / PART;
        if self.quiet < PAUSE && parts < LONGEST {
            return;
        }
        let samples = std::mem::take(&mut self.said);
        if parts.saturating_sub(self.quiet + LEAD - 3) >= SHORTEST {
            let time = self.time - (parts as i64 - 1) * 200_000;
            give(Utterance { samples, time });
        }
        (self.speaking, self.loud, self.quiet) = (false, 0, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stereo sound with 48 000 samples a second: seconds, and how loud each is.
    fn sound(parts: &[(f32, f32)]) -> Vec<i16> {
        let mut out = Vec::new();
        for (seconds, height) in parts {
            for n in 0..(seconds * 48_000.) as usize {
                let sample = (height * (n as f32 * 0.05).sin()) as i16;
                out.extend([sample, sample]);
            }
        }
        out
    }

    fn cut(samples: &[i16]) -> Vec<(f32, f32)> {
        let mut cutter = Cutter::default();
        let mut found = Vec::new();
        let mut time = 0;
        // In pieces that fit nothing.
        for piece in samples.chunks(1702) {
            cutter.hear(time, piece, |u| {
                let length = u.samples.len() as f32 / HERTZ as f32;
                found.push((u.time as f32 / 1e7, length));
            });
            time += piece.len() as i64 / 2 * 10_000_000 / 48_000;
        }
        found
    }

    #[test]
    fn finds_what_is_said() {
        let samples = sound(&[(2., 20.), (1.2, 6000.), (1.5, 20.), (0.1, 9000.), (2., 20.)]);
        let found = cut(&samples);
        assert_eq!(found.len(), 1, "a click is not speech: {found:?}");
        let (from, length) = found[0];
        assert!((from - 1.75).abs() < 0.1, "{from}");
        assert!((length - 2.).abs() < 0.2, "{length}");
    }

    #[test]
    fn constant_noise_is_not_speech() {
        let mut parts = vec![(1., 30.)];
        parts.extend([(30., 900.)]);
        parts.extend([(1.5, 9000.), (1., 900.)]);
        let found = cut(&sound(&parts));
        // At first it may be taken for speech, but not for long.
        assert!(found.len() <= 8, "{found:?}");
        assert!(found.last().is_some_and(|last| last.0 > 30.), "{found:?}");
    }

    #[test]
    fn long_talks_are_cut() {
        // Syllables, with breaks that are too short for the end of a sentence.
        let mut parts = vec![(1., 20.)];
        parts.extend([(0.3, 6000.), (0.15, 40.)].repeat(45));
        parts.push((1., 20.));
        let found = cut(&sound(&parts));
        assert!(found.len() >= 3);
        assert!(found.iter().all(|f| f.1 <= 7.1));
    }
}
