//! Reads the timer at the top of the screen from a recording. Replays tell when something
//! happened by that timer, so this is how their moments are found in the pictures.

use gpu::{Error, Gpu, Result};
use media::{MS, PictureChain, VideoReader};
use std::path::Path;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;

/// One look every so many milliseconds. Not a whole number of seconds, so that looks fall on
/// different parts of a second.
const STEP: i64 = 2100;
/// Looks that have to agree.
const ENOUGH: usize = 6;

/// What the timer shows in a video and when, in milliseconds.
pub fn read(gpu: &Gpu, video: &Path) -> Result<Vec<(i64, u32)>> {
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| Error::Unsupported("reading text in pictures"))?;
    let mut reader = VideoReader::open(gpu, video)?;
    let size = (reader.width, reader.height);
    let mut pictures = PictureChain::new(gpu, size, size)?;
    let mut seen = Vec::new();
    for look in 0.. {
        let time = look * STEP;
        // The end is noticed by going past it.
        if reader.seek(time * MS).is_err() {
            break;
        }
        let mut found = None;
        while let Some(decoded) = reader.read()? {
            if decoded.time >= time * MS {
                found = Some(decoded);
                break;
            }
        }
        let Some(decoded) = found else {
            break;
        };
        let picture = pictures.read(&decoded)?;
        if let Some(shown) = timer_in(&engine, &picture) {
            seen.push((decoded.time / MS, shown));
        }
    }
    Ok(seen)
}

/// Looks for a timer in the middle of the top.
fn timer_in(engine: &OcrEngine, picture: &image::RgbaImage) -> Option<u32> {
    let (width, height) = picture.dimensions();
    // Wide pictures have more at the sides, so the height says how large things are.
    let (w, h) = ((height * 36 / 100).min(width), height * 11 / 100);
    let left = (width - w) / 2;
    // Text is found best when its letters are around 40 pixels high.
    let scale = (1080. * 2. / height as f32).clamp(1., 4.);
    let (wide, high) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
    let mut gray = vec![0u8; (wide * high) as usize];
    for (y, line) in gray.chunks_exact_mut(wide as usize).enumerate() {
        for (x, value) in line.iter_mut().enumerate() {
            let at = |v: usize| (v as f32 / scale) as u32;
            let p = picture
                .get_pixel(left + at(x).min(w - 1), at(y).min(h - 1))
                .0;
            // The darkest color counts, so only what is white is bright.
            *value = p[0].min(p[1]).min(p[2]);
        }
    }
    let plain = read_text(engine, &gray, (wide, high)).and_then(|text| timer_of(&text));
    plain.or_else(|| {
        // Once more without anything but the letters.
        for value in &mut gray {
            *value = if *value > 175 { 0 } else { 255 };
        }
        read_text(engine, &gray, (wide, high)).and_then(|text| timer_of(&text))
    })
}

fn read_text(engine: &OcrEngine, gray: &[u8], (width, height): (u32, u32)) -> Option<String> {
    let read = || -> windows::core::Result<String> {
        let bitmap = SoftwareBitmap::Create(BitmapPixelFormat::Gray8, width as i32, height as i32)?;
        bitmap.CopyFromBuffer(&CryptographicBuffer::CreateFromByteArray(gray)?)?;
        let mut text = String::new();
        for line in engine.RecognizeAsync(&bitmap)?.join()?.Lines()? {
            text.push_str(&line.Text()?.to_string_lossy());
            text.push('\n');
        }
        Ok(text)
    };
    read().ok()
}

/// Finds "2:38" in a text and turns it into seconds.
fn timer_of(text: &str) -> Option<u32> {
    let mut letters: Vec<char> = text
        .chars()
        .map(|c| match c {
            'O' | 'o' | 'Q' | 'D' => '0',
            'l' | 'I' | '|' => '1',
            '.' | ';' | ',' | '：' => ':',
            c => c,
        })
        .collect();
    // The two halves are sometimes read as words of their own.
    while let Some(at) = letters
        .windows(2)
        .position(|w| w == [' ', ':'] || w == [':', ' '])
    {
        letters.remove(if letters[at] == ' ' { at } else { at + 1 });
    }
    let digit = |at: usize| letters.get(at).and_then(|c| c.to_digit(10));
    (0..letters.len()).find_map(|at| {
        if letters[at] != ':' || at == 0 {
            return None;
        }
        let (minutes, tens, ones) = (digit(at - 1)?, digit(at + 1)?, digit(at + 2)?);
        // Longer numbers are something else.
        let alone = digit(at + 3).is_none() && (at < 2 || digit(at - 2).is_none_or(|d| d == 0));
        (alone && tens < 6 && minutes < 10).then_some(minutes * 60 + tens * 10 + ones)
    })
}

/// By how many milliseconds things come later in the video than thought. `seen` is what the
/// video shows and when, and `shown` when the timer should have changed to a number.
pub fn align(seen: &[(i64, u32)], shown: &[(u32, i64)]) -> Option<i64> {
    // A number stays for a second, so each look says where the start was up to a second.
    let mut offs: Vec<(i64, usize)> = Vec::new();
    for (index, (time, number)) in seen.iter().enumerate() {
        let places = shown.iter().filter(|s| s.0 == *number);
        offs.extend(places.map(|s| (time - s.1, index)));
    }
    offs.sort_unstable();
    let agree = |from: usize| {
        let mut looks: Vec<usize> = offs[from..]
            .iter()
            .take_while(|o| o.0 <= offs[from].0 + 1100)
            .map(|o| o.1)
            .collect();
        looks.sort_unstable();
        looks.dedup();
        looks.len()
    };
    let (best, count) = (0..offs.len())
        .map(|from| (from, agree(from)))
        .max_by_key(|found| (found.1, std::cmp::Reverse(found.0)))?;
    let first = offs[best].0;
    let last = offs[best..]
        .iter()
        .take_while(|o| o.0 <= first + 1100)
        .last()?
        .0;
    // Another place that fits nearly as well makes this one a guess.
    let other = (0..offs.len())
        .filter(|from| (offs[*from].0 - first).abs() > 2200)
        .map(agree)
        .max()
        .unwrap_or(0);
    if count < ENOUGH || other * 2 > count {
        return None;
    }
    // Every look is at most a second after the change it shows.
    Some((first + last - 1000) / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_timer_in_a_text() {
        assert_eq!(timer_of("2:38"), Some(158));
        assert_eq!(timer_of("3\n2 : 38\n1"), Some(158));
        assert_eq!(timer_of("O:4l"), Some(41));
        assert_eq!(timer_of("1.07"), Some(67));
        assert_eq!(timer_of("ATTACK 0:59 3"), Some(59));
        for other in ["", "3 1", "12:45", "2:383", "2:7", "0:75", ":30"] {
            assert_eq!(timer_of(other), None, "{other}");
        }
    }

    /// A round: 45 seconds to prepare, and then three minutes.
    fn round() -> Vec<(u32, i64)> {
        let prepare = (0..45).map(|n| (45 - n as u32, n * 1000));
        let play = (0..180).map(|n| (180 - n as u32, 45_000 + n * 1000));
        prepare.chain(play).collect()
    }

    fn look(from: i64, late: i64, count: i64) -> Vec<(i64, u32)> {
        let shown = round();
        (0..count)
            .map(|n| from + n * STEP)
            .filter_map(|time| {
                let now = shown.iter().rfind(|s| s.1 <= time - late)?;
                Some((time, now.0))
            })
            .collect()
    }

    #[test]
    fn finds_where_it_belongs() {
        for late in [-7300, 0, 4210, 33_000] {
            let found = align(&look(60_000, late, 30), &round()).unwrap();
            assert!((found - late).abs() < 120, "{found} instead of {late}");
        }
        // Some of it was read wrong.
        let mut seen = look(60_000, 5000, 30);
        for (n, look) in seen.iter_mut().enumerate().filter(|(n, _)| n % 4 == 0) {
            look.1 = (n as u32 * 37) % 180;
        }
        let found = align(&seen, &round()).unwrap();
        assert!((found - 5000).abs() < 120);
    }

    #[test]
    fn does_not_guess() {
        assert_eq!(align(&[], &round()), None);
        assert_eq!(align(&look(60_000, 0, 4), &round()), None, "too few");
        // Times that have nothing to do with a round.
        let other: Vec<_> = (0..30).map(|n| (n * STEP, (n as u32 * 53) % 180)).collect();
        assert_eq!(align(&other, &round()), None);
    }

    /// Reads a video whose timer is known, from ffmpeg. Only runs where the file is.
    #[test]
    #[ignore = "needs a video"]
    fn reads_a_video() {
        let gpu = {
            use windows::Win32::Foundation::POINT;
            use windows::Win32::Graphics::Gdi::*;
            use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let main = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
            Gpu::for_monitor(main).unwrap()
        };
        let begun = std::time::Instant::now();
        let file = std::env::var("TIMER_VIDEO").unwrap();
        let seen = read(&gpu, Path::new(&file)).unwrap();
        println!("{:?} for {} looks: {seen:?}", begun.elapsed(), seen.len());
        // The video starts with 2:50.
        let shown: Vec<_> = (0..170).map(|n| (170 - n as u32, n * 1000)).collect();
        println!("off by {:?} ms", align(&seen, &shown));
    }
}
