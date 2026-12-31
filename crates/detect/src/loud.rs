//! Notices when everything gets loud: a big fight, shouting, laughing. It only looks at sound
//! that is being recorded anyway.

/// Samples of both channels that are looked at together, a tenth of a second.
const PART: usize = 4800 * 2;
/// The last two seconds.
const PARTS: usize = 20;
/// How many of those have to be loud.
const MANY: u32 = 9;

/// Follows one source of sound.
pub struct Meter {
    /// How much louder than usual counts, in decibels, and what always counts as quiet.
    above: f32,
    least: f32,
    /// Of squares, in whole numbers. A tenth of a second always fits.
    sum: u64,
    count: usize,
    usual: f32,
    heard: u32,
    /// One bit for each of the last parts, the newest first.
    loud: u32,
    /// Parts until something can count again.
    rest: u32,
}

impl Meter {
    pub fn game() -> Self {
        Self::new(8., -26.)
    }

    pub fn voice() -> Self {
        Self::new(10., -24.)
    }

    fn new(above: f32, least: f32) -> Self {
        Self {
            above,
            least,
            sum: 0,
            count: 0,
            usual: least - above,
            heard: 0,
            loud: 0,
            rest: 0,
        }
    }

    /// Takes new samples of 48 kHz stereo. `true` at the moment when it has become loud.
    pub fn hear(&mut self, samples: &[i16]) -> bool {
        let mut found = false;
        for sample in samples {
            self.sum += u64::from(sample.unsigned_abs()).pow(2);
            self.count += 1;
            if self.count == PART {
                found |= self.part();
            }
        }
        found
    }

    fn part(&mut self) -> bool {
        let power = self.sum as f64 / PART as f64 / f64::from(1 << 30);
        let level = 10. * (power as f32).max(1e-9).log10();
        (self.sum, self.count) = (0, 0);
        let loud = level > self.least && level > self.usual + self.above;
        self.loud = (self.loud << 1 | u32::from(loud)) & ((1 << PARTS) - 1);
        // Silence says nothing about how loud a game usually is.
        if level > -55. {
            self.heard += 1;
            // Slowly, so that a fight does not become normal while it lasts.
            let weight = (1. / self.heard as f32).max(1. / 450.);
            self.usual += (level - self.usual) * weight;
        }
        if self.rest > 0 {
            self.rest -= 1;
            return false;
        }
        // At first, it is not clear yet what is usual.
        let found = self.heard > 200 && self.loud.count_ones() >= MANY;
        if found {
            (self.rest, self.loud) = (80, 0);
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Times in seconds at which something was found, with a level for every second.
    fn found(levels: &[f32]) -> Vec<usize> {
        let mut meter = Meter::game();
        let mut found = Vec::new();
        for (second, level) in levels.iter().enumerate() {
            let height = 32767. * 10f32.powf(level / 20.) * std::f32::consts::SQRT_2;
            let samples: Vec<i16> = (0..96_000)
                .map(|n| (height * ((n / 2) as f32 * 0.05).sin()) as i16)
                .collect();
            // In pieces of any size.
            if samples.chunks(1234).any(|part| meter.hear(part)) {
                found.push(second);
            }
        }
        found
    }

    #[test]
    fn notices_a_fight() {
        let mut levels = vec![-32.; 60];
        levels.extend([-16.; 6]);
        levels.extend([-32.; 20]);
        levels.extend([-15.; 5]);
        levels.extend([-32.; 5]);
        assert_eq!(found(&levels), [60, 86]);
    }

    #[test]
    fn stays_calm_otherwise() {
        assert!(found(&[-20.; 90]).is_empty(), "always the same");
        // One bang is not a fight.
        let mut meter = Meter::game();
        let calm = vec![300i16; 96_000 * 40];
        assert!(!meter.hear(&calm));
        assert!(!meter.hear(&[20_000; 96_000 / 5]));
        assert!(!meter.hear(&calm));
        // Quiet things that get a little less quiet.
        let mut levels = vec![-60.; 40];
        levels.extend([-40.; 40]);
        assert!(found(&levels).is_empty());
    }

    #[test]
    fn silence_is_never_loud() {
        for mut meter in [Meter::game(), Meter::voice()] {
            assert!(!(0..60).any(|_| meter.hear(&[0; 96_000])));
        }
    }
}
