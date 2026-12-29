//! Gives a program its icon and the details that Windows shows about it. Used by build scripts.

use std::path::PathBuf;

const ICON: u16 = 3;
const ICONS: u16 = 14;
const VERSION: u16 = 16;
const SIZES: [u32; 7] = [16, 20, 24, 32, 48, 64, 256];

/// Adds everything to the program that is being built. `about` is what the Task Manager shows.
pub fn embed(about: &str) {
    println!("cargo:rerun-if-changed=build.rs");
    let folder = PathBuf::from(std::env::var_os("OUT_DIR").expect("a build script"));
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let file = folder.join("details.res");
    std::fs::write(&file, resources(about, &version)).expect("the build folder can be written");
    println!("cargo:rustc-link-arg-bins={}", file.display());
}

fn resources(about: &str, version: &str) -> Vec<u8> {
    // Every such file starts with an empty entry.
    let mut out = entry(0, 0, &[]);
    let mut list: Vec<u8> = [0u16, 1, SIZES.len() as u16]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    for (index, size) in SIZES.into_iter().enumerate() {
        let id = index as u16 + 1;
        let image = image(size);
        // A side of 256 is written as 0.
        list.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        list.extend((image.len() as u32).to_le_bytes());
        list.extend(id.to_le_bytes());
        out.extend(entry(ICON, id, &image));
    }
    out.extend(entry(ICONS, 1, &list));
    out.extend(entry(VERSION, 1, &details(about, version)));
    out
}

fn entry(kind: u16, name: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 36);
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for number in [0xffff, kind, 0xffff, name] {
        out.extend(number.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes());
    // Can be moved and thrown away, and American English, as the texts are.
    let (flags, language) = if kind == 0 {
        (0, 0)
    } else {
        (0x1030u16, 0x409u16)
    };
    out.extend(flags.to_le_bytes());
    out.extend(language.to_le_bytes());
    out.extend([0; 8]);
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
    out
}

/// A dark tile with a ring and a dot, as blue, green, red and opacity.
fn pixel(x: f32, y: f32, soft: f32) -> [u8; 4] {
    let inside = |distance: f32| (0.5 - distance / soft).clamp(0., 1.);
    let round = (x * x + y * y).sqrt();
    // The distance to a square with round corners.
    let corner = 0.24;
    let (a, b) = (
        (x.abs() - (0.48 - corner)).max(0.),
        (y.abs() - (0.48 - corner)).max(0.),
    );
    let tile = inside((a * a + b * b).sqrt() - corner);
    let ring = inside((round - 0.265).abs() - 0.045);
    let dot = inside(round - 0.125);
    let mix = |from: f32, to: f32, part: f32| from + (to - from) * part;
    let color = |dark: f32, dotted: f32| {
        let with_ring = mix(dark, 244., ring);
        mix(with_ring, dotted, dot) as u8
    };
    [
        color(26., 87.),
        color(23., 82.),
        color(22., 255.),
        (tile * 255.) as u8,
    ]
}

/// One size of the icon, in the form of a bitmap without a head of its own.
fn image(size: u32) -> Vec<u8> {
    let mut out = Vec::new();
    // Twice the height, because a mask follows the picture.
    for number in [
        40,
        size,
        size * 2,
        1 | 32 << 16,
        0,
        size * size * 4,
        0,
        0,
        0,
        0,
    ] {
        out.extend(number.to_le_bytes());
    }
    let step = 1. / size as f32;
    for y in (0..size).rev() {
        for x in 0..size {
            let place = |n: u32| (n as f32 + 0.5) * step - 0.5;
            out.extend(pixel(place(x), place(y), step));
        }
    }
    let line = size.div_ceil(32) * 4;
    out.resize(out.len() + (line * size) as usize, 0);
    out
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(|c| c.to_le_bytes())
        .collect()
}

/// A block of the details: its length, the length of its value, a name, a value and more blocks.
fn block(name: &str, value: &[u8], text: bool, inside: &[Vec<u8>]) -> Vec<u8> {
    let length = if text { value.len() / 2 } else { value.len() };
    let mut out = vec![0; 2];
    out.extend((length as u16).to_le_bytes());
    out.extend(u16::from(text || value.is_empty()).to_le_bytes());
    out.extend(wide(name));
    out.resize(out.len().next_multiple_of(4), 0);
    out.extend(value);
    for part in inside {
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(part);
    }
    let whole = out.len() as u16;
    out[..2].copy_from_slice(&whole.to_le_bytes());
    out
}

fn details(about: &str, version: &str) -> Vec<u8> {
    let mut parts = version
        .split(['.', '-'])
        .map(|part| part.parse::<u32>().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    let (high, low) = (next() << 16 | next(), next() << 16);
    let fixed: Vec<u8> = [
        0xfeef_04bd,
        0x0001_0000,
        high,
        low,
        high,
        low,
        0x3f,
        0,
        0x0004_0004,
        1,
        0,
        0,
        0,
    ]
    .iter()
    .flat_map(|n: &u32| n.to_le_bytes())
    .collect();
    let texts = [
        ("FileDescription", about),
        ("ProductName", about),
        ("FileVersion", version),
        ("ProductVersion", version),
        ("LegalCopyright", "GPL-3.0"),
    ]
    .map(|(name, text)| block(name, &wide(text), true, &[]));
    let table = block("040904b0", &[], true, &texts);
    let strings = block("StringFileInfo", &[], true, &[table]);
    let language = block("Translation", &[0x09, 0x04, 0xb0, 0x04], false, &[]);
    let languages = block("VarFileInfo", &[], true, &[language]);
    block("VS_VERSION_INFO", &fixed, false, &[strings, languages])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_starts_on_a_whole_number() {
        let all = resources("Recorder", "1.2.3");
        let number = |at: usize| u32::from_le_bytes(all[at..at + 4].try_into().unwrap()) as usize;
        let (mut at, mut count) = (0, 0);
        while at < all.len() {
            assert_eq!(number(at + 4), 32);
            at = (at + 32 + number(at)).next_multiple_of(4);
            count += 1;
        }
        assert_eq!((at, count), (all.len(), SIZES.len() + 3));
    }

    #[test]
    fn the_icon_has_a_dot_and_clear_corners() {
        assert_eq!(pixel(0., 0., 0.01), [87, 82, 255, 255]);
        assert_eq!(pixel(-0.49, -0.49, 0.01)[3], 0);
        assert_eq!(pixel(0.265, 0., 0.01), [244, 244, 244, 255]);
    }
}
