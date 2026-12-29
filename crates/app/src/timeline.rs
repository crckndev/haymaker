//! Draws the waveforms of a clip's tracks and the line where playback is.

use crate::theme;
use gpui::*;

/// Distance between bars, and how wide each is.
const PITCH: f32 = 5.;
const BAR: f32 = 3.;
const QUIET: f32 = 2.;

pub struct Look {
    /// Which waveform each row shows, and whether it is muted.
    pub rows: Vec<(usize, bool)>,
    /// The part that is kept, in pixels from the left.
    pub kept: (f32, f32),
    pub position: f32,
}

pub fn paint(area: Bounds<Pixels>, waves: &[Vec<u8>], look: &Look, window: &mut Window) {
    let width = f32::from(area.size.width);
    let height = f32::from(area.size.height) / look.rows.len().max(1) as f32;
    let silent = [(usize::MAX, false)];
    let rows = if look.rows.is_empty() {
        &silent[..]
    } else {
        &look.rows
    };
    for (row, &(wave, muted)) in rows.iter().enumerate() {
        let wave = waves.get(wave).map_or(&[][..], Vec::as_slice);
        // Quiet voices are as easy to find as gunfire. Near silence stays flat.
        let peak = loudest(wave, 0., 1.).max(0.2);
        for bar in 0..(width / PITCH) as usize {
            let x = bar as f32 * PITCH;
            let loud = loudest(wave, x / width, (x + PITCH) / width) / peak;
            let tall = (loud * height * 0.92).max(QUIET).round();
            let color = if muted {
                theme::wave_muted()
            } else if (look.kept.0..=look.kept.1).contains(&(x + BAR / 2.)) {
                theme::wave_kept()
            } else {
                theme::wave_cut()
            };
            let y = row as f32 * height + ((height - tall) / 2.).round();
            let place = area.origin + point(px(x), px(y));
            window.paint_quad(fill(Bounds::new(place, size(px(BAR), px(tall))), color));
        }
    }
    // A dark edge keeps the line apart from the bars.
    let line = |extra: f32| {
        let left = (look.position - 1. - extra).round();
        let place = area.origin + point(px(left), px(0.));
        Bounds::new(place, size(px(2. + 2. * extra), area.size.height))
    };
    window.paint_quad(fill(line(2.), theme::window()));
    window.paint_quad(fill(line(0.), theme::text()));
}

/// The loudest value between two places in a waveform, from 0 to 1.
fn loudest(wave: &[u8], from: f32, to: f32) -> f32 {
    let at = |place: f32| ((place * wave.len() as f32) as usize).min(wave.len());
    let (from, to) = (at(from), at(to));
    let part = &wave[from..to.max(from + 1).min(wave.len()).max(from)];
    f32::from(part.iter().copied().max().unwrap_or(0)) / 255.
}

#[cfg(test)]
mod tests {
    use super::loudest;

    #[test]
    fn finds_the_loudest_value() {
        let wave = [0, 51, 255, 0];
        assert_eq!(loudest(&wave, 0., 0.5), 0.2);
        assert_eq!(loudest(&wave, 0.5, 0.75), 1.);
        assert_eq!(loudest(&wave, 0.6, 0.61), 1., "never skips a value");
        assert_eq!(loudest(&wave, 1., 1.1), 0.);
        assert_eq!(loudest(&[], 0., 1.), 0.);
    }
}
