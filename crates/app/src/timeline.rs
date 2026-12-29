//! Draws waveforms.

use gpui::*;

/// Distance between bars, and how wide each is.
const PITCH: f32 = 5.;
const BAR: f32 = 3.;
const QUIET: f32 = 2.;

/// Draws one waveform. Bars outside of `kept`, in pixels from the left, are darker.
pub fn paint(
    area: Bounds<Pixels>,
    wave: &[u8],
    color: Hsla,
    kept: (f32, f32),
    window: &mut Window,
) {
    let (width, height) = (f32::from(area.size.width), f32::from(area.size.height));
    // Quiet voices are as easy to find as gunfire. Near silence stays flat.
    let peak = loudest(wave, 0., 1.).max(0.2);
    for bar in 0..(width / PITCH) as usize {
        let x = bar as f32 * PITCH;
        let loud = loudest(wave, x / width, (x + PITCH) / width) / peak;
        let tall = (loud * height * 0.94).max(QUIET).round();
        let inside = (kept.0..=kept.1).contains(&(x + BAR / 2.));
        let color = if inside { color } else { color.opacity(0.28) };
        let place = area.origin + point(px(x), px(((height - tall) / 2.).round()));
        window.paint_quad(fill(Bounds::new(place, size(px(BAR), px(tall))), color));
    }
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
