//! Reads the pictures of a file the way they are stored, without decoding them.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// Where a picture is in the file, and when it belongs on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub place: u64,
    pub size: u32,
    /// In the units of the track.
    pub duration: u32,
    /// When it is shown, from the start of the video.
    pub time: i64,
    /// How much later than it is decoded it is shown.
    pub shift: u32,
    /// Needs no other picture.
    pub key: bool,
}

/// The video track of a file.
pub struct Source {
    file: File,
    /// The file's own description of its pictures, as one whole atom.
    pub entry: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub units: u32,
    pub samples: Vec<Sample>,
}

fn broken() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn number(data: &[u8], at: usize) -> io::Result<u32> {
    let bytes = data.get(at..at + 4).ok_or_else(broken)?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Atoms right inside of another one, by name.
fn atoms(data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut rest = data;
    std::iter::from_fn(move || {
        let size = number(rest, 0).ok()? as usize;
        let whole = rest.get(..size).filter(|_| size >= 8)?;
        rest = &rest[size..];
        Some((&whole[4..8], &whole[8..]))
    })
}

fn find<'a>(data: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    path.iter().try_fold(data, |data, name| {
        atoms(data)
            .find(|atom| atom.0 == name.as_slice())
            .map(|atom| atom.1)
    })
}

/// The index of a file. It can be anywhere.
fn index(file: &mut File) -> io::Result<Vec<u8>> {
    let total = file.metadata()?.len();
    let mut at = 0;
    while at + 8 <= total {
        file.seek(SeekFrom::Start(at))?;
        let mut head = [0u8; 16];
        let known = file.read(&mut head)?;
        let mut size = u64::from(number(&head, 0)?);
        if size == 1 && known == 16 {
            size = u64::from(number(&head, 8)?) << 32 | u64::from(number(&head, 12)?);
        }
        if size == 0 {
            size = total - at;
        }
        if size < 8 || at + size > total {
            return Err(broken());
        }
        if &head[4..8] == b"moov" {
            if size > 1 << 28 {
                return Err(broken());
            }
            let mut data = vec![0; size as usize - 8];
            file.seek(SeekFrom::Start(at + 8))?;
            file.read_exact(&mut data)?;
            return Ok(data);
        }
        at += size;
    }
    Err(broken())
}

impl Source {
    pub fn video(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let data = index(&mut file)?;
        let is_video = |track: &&[u8]| {
            find(track, &[b"mdia", b"hdlr"]).and_then(|h| h.get(8..12)) == Some(b"vide")
        };
        let track = atoms(&data)
            .filter(|a| a.0 == b"trak")
            .map(|a| a.1)
            .find(is_video)
            .ok_or_else(broken)?;
        let head = find(track, &[b"mdia", b"mdhd"]).ok_or_else(broken)?;
        // Newer files count in 64 bits.
        let units = number(head, if head.first() == Some(&1) { 20 } else { 12 })?.max(1);
        let table = find(track, &[b"mdia", b"minf", b"stbl"]).ok_or_else(broken)?;
        let part = |name: &[u8; 4]| find(table, &[name]);
        let described = part(b"stsd").ok_or_else(broken)?;
        // More than one description would mean that the pictures change their format on the way.
        if number(described, 4)? != 1 {
            return Err(broken());
        }
        let size = number(described, 8)? as usize;
        let entry = described.get(8..8 + size).ok_or_else(broken)?.to_vec();
        let side = |at: usize| {
            entry
                .get(at..at + 2)
                .map(|b| u32::from(b[0]) << 8 | u32::from(b[1]))
                .ok_or_else(broken)
        };
        let (width, height) = (side(32)?, side(34)?);
        let shown_from =
            find(track, &[b"edts", b"elst"]).map_or(Ok(0), |edits| first_edit(edits))?;
        let samples = samples(table, shown_from)?;
        Ok(Self {
            file,
            entry,
            width,
            height,
            units,
            samples,
        })
    }

    pub fn read(&mut self, index: usize) -> io::Result<Vec<u8>> {
        let sample = self.samples.get(index).ok_or_else(broken)?;
        let mut data = vec![0; sample.size as usize];
        self.file.seek(SeekFrom::Start(sample.place))?;
        self.file.read_exact(&mut data)?;
        Ok(data)
    }

    /// The parameter sets from the description, for decoders that start in the middle. `None`
    /// for anything but H.264 with lengths of four bytes.
    pub fn parameter_sets(&self) -> Option<Vec<u8>> {
        if self.entry.get(4..8)? != b"avc1" {
            return None;
        }
        // The fixed part of a description of pictures is 86 bytes long.
        let settings = find(self.entry.get(86..)?, &[b"avcC"])?;
        if settings.get(4)? & 3 != 3 {
            return None;
        }
        let mut out = Vec::new();
        let mut at = 5;
        for mask in [31, 255] {
            let count = settings.get(at)? & mask;
            at += 1;
            for _ in 0..count {
                let length =
                    usize::from(*settings.get(at)?) << 8 | usize::from(*settings.get(at + 1)?);
                out.extend((length as u32).to_be_bytes());
                out.extend(settings.get(at + 2..at + 2 + length)?);
                at += 2 + length;
            }
        }
        Some(out)
    }
}

/// Where in the track the video begins. Empty edits before it only delay everything.
fn first_edit(edits: &[u8]) -> io::Result<i64> {
    let long = edits.first() == Some(&1);
    let count = number(edits, 4)? as usize;
    for n in 0..count.min(16) {
        let start = if long {
            let at = 8 + n * 20 + 8;
            (i64::from(number(edits, at)? as i32) << 32) | i64::from(number(edits, at + 4)?)
        } else {
            i64::from(number(edits, 8 + n * 12 + 4)? as i32)
        };
        if start >= 0 {
            return Ok(start);
        }
    }
    Ok(0)
}

fn samples(table: &[u8], shown_from: i64) -> io::Result<Vec<Sample>> {
    let part = |name: &[u8; 4]| find(table, &[name]);
    let sizes = part(b"stsz").ok_or_else(broken)?;
    let (same, count) = (number(sizes, 4)?, number(sizes, 8)? as usize);
    if count > 50_000_000 {
        return Err(broken());
    }
    let mut samples = Vec::with_capacity(count);
    for n in 0..count {
        let size = if same != 0 {
            same
        } else {
            number(sizes, 12 + n * 4)?
        };
        samples.push(Sample {
            size,
            ..Default::default()
        });
    }
    // Which of them stand alone. Without a list, all do.
    match part(b"stss") {
        Some(keys) => {
            for n in 0..number(keys, 4)? as usize {
                let index = number(keys, 8 + n * 4)? as usize;
                samples
                    .get_mut(index.wrapping_sub(1))
                    .ok_or_else(broken)?
                    .key = true;
            }
        }
        None => samples.iter_mut().for_each(|s| s.key = true),
    }
    if let Some(shifts) = part(b"ctts") {
        let mut index = 0;
        for n in 0..number(shifts, 4)? as usize {
            let (many, shift) = (
                number(shifts, 8 + n * 8)? as usize,
                number(shifts, 12 + n * 8)?,
            );
            for sample in samples.iter_mut().skip(index).take(many) {
                // Negative ones are left out. They only occur in files made for streaming.
                sample.shift = if shift > i32::MAX as u32 { 0 } else { shift };
            }
            index += many;
        }
    }
    let times = part(b"stts").ok_or_else(broken)?;
    let (mut index, mut clock) = (0, 0i64);
    for n in 0..number(times, 4)? as usize {
        let (many, duration) = (
            number(times, 8 + n * 8)? as usize,
            number(times, 12 + n * 8)?,
        );
        for sample in samples.iter_mut().skip(index).take(many) {
            sample.duration = duration;
            sample.time = clock + i64::from(sample.shift) - shown_from;
            clock += i64::from(duration);
        }
        index += many;
    }
    // Pictures lie in chunks, whose places are listed.
    let (chunks, wide) = match (part(b"stco"), part(b"co64")) {
        (Some(chunks), _) => (chunks, 4),
        (None, Some(chunks)) => (chunks, 8),
        _ => return Err(broken()),
    };
    let chunk_count = number(chunks, 4)? as usize;
    let runs = part(b"stsc").ok_or_else(broken)?;
    let run_count = number(runs, 4)? as usize;
    let mut index = 0;
    for run in 0..run_count {
        let first = number(runs, 8 + run * 12)? as usize;
        let many = number(runs, 12 + run * 12)? as usize;
        let next = if run + 1 < run_count {
            number(runs, 20 + run * 12)? as usize
        } else {
            chunk_count + 1
        };
        for chunk in first..next {
            let at = 8 + chunk.checked_sub(1).ok_or_else(broken)? * wide;
            let mut place = u64::from(number(chunks, at)?);
            if wide == 8 {
                place = place << 32 | u64::from(number(chunks, at + 4)?);
            }
            for sample in samples.iter_mut().skip(index).take(many) {
                sample.place = place;
                place += u64::from(sample.size);
            }
            index += many;
        }
    }
    if index < count {
        Err(broken())
    } else {
        Ok(samples)
    }
}
