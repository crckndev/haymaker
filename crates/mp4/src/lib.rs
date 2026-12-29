//! Writes MP4 files with one video and any number of named sound tracks, and puts the index of
//! a finished file at its front.

mod source;

pub use source::{Sample, Source};

use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Time units of a video track. Divides evenly by every common number of pictures a second.
pub const VIDEO_UNITS: u32 = 90_000;

pub enum Media {
    /// The decoder settings are the content of an `avcC` or `hvcC` box.
    Avc {
        width: u32,
        height: u32,
        settings: Vec<u8>,
    },
    Hevc {
        width: u32,
        height: u32,
        settings: Vec<u8>,
    },
    /// Pictures from another file, with its own description of them. `units` is how many time
    /// units a second has.
    Copied {
        width: u32,
        height: u32,
        units: u32,
        entry: Vec<u8>,
    },
    /// `priming` is how many samples the encoder put before the real sound.
    Aac {
        rate: u32,
        channels: u16,
        settings: Vec<u8>,
        bitrate: u32,
        priming: u32,
    },
}

pub struct TrackInfo {
    pub media: Media,
    /// Shown by players and editors that let people choose a track.
    pub name: String,
    /// Off means that players skip this track unless it is chosen.
    pub on: bool,
}

struct Track {
    info: TrackInfo,
    sizes: Vec<u32>,
    /// Durations as runs of (count, duration).
    times: Vec<(u32, u32)>,
    keys: Vec<u32>,
    /// How much later than it is decoded each picture is shown.
    shifts: Vec<u32>,
    /// Chunks as (offset, samples).
    chunks: Vec<(u64, u32)>,
    length: u64,
}

impl Track {
    fn units(&self) -> u32 {
        match self.info.media {
            Media::Aac { rate, .. } => rate,
            Media::Copied { units, .. } => units,
            _ => VIDEO_UNITS,
        }
    }

    fn priming(&self) -> u32 {
        match self.info.media {
            Media::Aac { priming, .. } => priming,
            _ => self.shifts.first().copied().unwrap_or(0),
        }
    }

    /// Length of what is meant to be played, in thousandths of a second.
    fn shown(&self) -> u64 {
        self.length.saturating_sub(u64::from(self.priming())) * 1000 / u64::from(self.units())
    }
}

pub struct Writer {
    file: BufWriter<File>,
    tracks: Vec<Track>,
    /// Where the space for the index starts, and how much there is.
    space: (u64, u64),
    media_start: u64,
    at: u64,
    last: usize,
}

fn atom(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 8);
    out.extend((content.len() as u32 + 8).to_be_bytes());
    out.extend(name);
    out.extend(content);
    out
}

/// An atom that starts with a version and flags.
fn full(name: &[u8; 4], flags: u32, content: &[u8]) -> Vec<u8> {
    let mut inner = flags.to_be_bytes().to_vec();
    inner.extend(content);
    atom(name, &inner)
}

/// Joins numbers and pieces into bytes.
macro_rules! join {
    ($($part:expr),* $(,)?) => {{
        let mut out: Vec<u8> = Vec::new();
        $(out.extend_from_slice(&$part);)*
        out
    }};
}

fn be(value: u32) -> [u8; 4] {
    value.to_be_bytes()
}

fn short(value: u16) -> [u8; 2] {
    value.to_be_bytes()
}

const MATRIX: [u32; 9] = [0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000];

fn matrix() -> Vec<u8> {
    MATRIX.iter().flat_map(|v| v.to_be_bytes()).collect()
}

impl Writer {
    /// `samples` is roughly how many samples there will be over all tracks. Their index then
    /// fits at the front of the file.
    pub fn create(path: &Path, tracks: Vec<TrackInfo>, samples: usize) -> io::Result<Self> {
        let mut file = BufWriter::with_capacity(1 << 20, File::create(path)?);
        let kind = atom(b"ftyp", &join!(*b"isom", be(0x200), *b"isomiso2avc1mp41"));
        file.write_all(&kind)?;
        let space = tracks.len() * 1200 + samples * 9 + 4096;
        file.write_all(&atom(b"free", &vec![0; space]))?;
        let media_start = (kind.len() + space + 8) as u64;
        // The real size is filled in at the end. 64 bits, for recordings of whole matches.
        file.write_all(&join!(be(1), *b"mdat", [0; 8]))?;
        let track = |info| Track {
            info,
            sizes: Vec::new(),
            times: Vec::new(),
            keys: Vec::new(),
            shifts: Vec::new(),
            chunks: Vec::new(),
            length: 0,
        };
        Ok(Self {
            file,
            tracks: tracks.into_iter().map(track).collect(),
            space: (kind.len() as u64, space as u64 + 8),
            media_start,
            at: media_start + 16,
            last: usize::MAX,
        })
    }

    /// Adds a picture or a block of sound. Durations are in `VIDEO_UNITS` or sound samples.
    pub fn sample(
        &mut self,
        track: usize,
        data: &[u8],
        duration: u32,
        key: bool,
    ) -> io::Result<()> {
        self.file.write_all(data)?;
        let same = self.last == track;
        self.last = track;
        let track = &mut self.tracks[track];
        track.sizes.push(data.len() as u32);
        if key {
            track.keys.push(track.sizes.len() as u32);
        }
        match track.times.last_mut() {
            Some(run) if run.1 == duration => run.0 += 1,
            _ => track.times.push((1, duration)),
        }
        match track.chunks.last_mut() {
            Some(chunk) if same && chunk.1 < 60 => chunk.1 += 1,
            _ => track.chunks.push((self.at, 1)),
        }
        track.length += u64::from(duration);
        self.at += data.len() as u64;
        Ok(())
    }

    /// The same for a picture that is shown later than it is decoded.
    pub fn shifted_sample(
        &mut self,
        track: usize,
        data: &[u8],
        duration: u32,
        key: bool,
        shift: u32,
    ) -> io::Result<()> {
        self.sample(track, data, duration, key)?;
        self.tracks[track].shifts.push(shift);
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<u64> {
        let index = self.index();
        self.file.seek(SeekFrom::Start(self.media_start + 8))?;
        self.file
            .write_all(&(self.at - self.media_start).to_be_bytes())?;
        let left = self.space.1.checked_sub(index.len() as u64);
        let mut end = self.at;
        match left {
            Some(left) if left == 0 || left >= 8 => {
                self.file.seek(SeekFrom::Start(self.space.0))?;
                self.file.write_all(&index)?;
                if left >= 8 {
                    self.file.write_all(&join!(be(left as u32), *b"free"))?;
                }
            }
            // More samples than expected. Players find the index at the end as well.
            _ => {
                self.file.seek(SeekFrom::Start(self.at))?;
                self.file.write_all(&index)?;
                end += index.len() as u64;
            }
        }
        self.file.flush()?;
        Ok(end)
    }

    fn index(&self) -> Vec<u8> {
        let length = self.tracks.iter().map(Track::shown).max().unwrap_or(0) as u32;
        let mut content = full(
            b"mvhd",
            0,
            &join!(
                [0; 8],
                be(1000),
                be(length),
                be(0x1_0000),
                short(0x100),
                [0; 10],
                matrix(),
                [0; 24],
                be(self.tracks.len() as u32 + 1)
            ),
        );
        for (index, track) in self.tracks.iter().enumerate() {
            content.extend(track.describe(index as u32 + 1));
        }
        atom(b"moov", &content)
    }
}

impl Track {
    fn describe(&self, id: u32) -> Vec<u8> {
        let (video, width, height) = match self.info.media {
            Media::Avc { width, height, .. }
            | Media::Hevc { width, height, .. }
            | Media::Copied { width, height, .. } => (true, width, height),
            Media::Aac { .. } => (false, 0, 0),
        };
        let flags = if self.info.on { 3 } else { 2 };
        // Sound tracks are alternatives of each other: a player plays one of them.
        let group = u16::from(!video);
        let volume = if video { 0 } else { 0x100 };
        let head = full(
            b"tkhd",
            flags,
            &join!(
                [0; 8],
                be(id),
                [0; 4],
                be(self.shown() as u32),
                [0; 8],
                short(0),
                short(group),
                short(volume),
                [0; 2],
                matrix(),
                be(width << 16),
                be(height << 16)
            ),
        );
        let edits = full(
            b"elst",
            0,
            &join!(
                be(1),
                be(self.shown() as u32),
                be(self.priming()),
                be(0x1_0000)
            ),
        );
        let handler = if video { b"vide" } else { b"soun" };
        let media = join!(
            // The language code is "und", for undetermined.
            full(
                b"mdhd",
                0,
                &join!(
                    [0; 8],
                    be(self.units()),
                    be(self.length as u32),
                    short(0x55c4),
                    [0; 2]
                )
            ),
            full(
                b"hdlr",
                0,
                &join!(
                    [0; 4],
                    *handler,
                    [0; 12],
                    self.info.name.as_bytes().to_vec(),
                    [0]
                )
            ),
            atom(
                b"minf",
                &join!(
                    if video {
                        full(b"vmhd", 1, &[0; 8])
                    } else {
                        full(b"smhd", 0, &[0; 4])
                    },
                    atom(
                        b"dinf",
                        &full(b"dref", 0, &join!(be(1), full(b"url ", 1, &[])))
                    ),
                    atom(b"stbl", &self.table()),
                )
            ),
        );
        let mut content = join!(head, atom(b"edts", &edits), atom(b"mdia", &media));
        if !self.info.name.is_empty() {
            content.extend(atom(b"udta", &atom(b"name", self.info.name.as_bytes())));
        }
        atom(b"trak", &content)
    }

    fn table(&self) -> Vec<u8> {
        let mut table = full(b"stsd", 0, &join!(be(1), self.entry()));
        let times = self
            .times
            .iter()
            .flat_map(|(count, time)| join!(be(*count), be(*time)));
        table.extend(full(
            b"stts",
            0,
            &join!(be(self.times.len() as u32), times.collect::<Vec<_>>()),
        ));
        if self.keys.len() < self.sizes.len() {
            let keys = self.keys.iter().flat_map(|k| k.to_be_bytes());
            table.extend(full(
                b"stss",
                0,
                &join!(be(self.keys.len() as u32), keys.collect::<Vec<_>>()),
            ));
        }
        if self.shifts.iter().any(|shift| *shift != 0) {
            let shifts = self
                .shifts
                .iter()
                .flat_map(|shift| join!(be(1), be(*shift)));
            table.extend(full(
                b"ctts",
                0,
                &join!(be(self.shifts.len() as u32), shifts.collect::<Vec<_>>()),
            ));
        }
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for (index, (_, samples)) in self.chunks.iter().enumerate() {
            if runs.last().is_none_or(|run| run.1 != *samples) {
                runs.push((index as u32 + 1, *samples));
            }
        }
        let listed = runs
            .iter()
            .flat_map(|(first, samples)| join!(be(*first), be(*samples), be(1)));
        table.extend(full(
            b"stsc",
            0,
            &join!(be(runs.len() as u32), listed.collect::<Vec<_>>()),
        ));
        let sizes = self.sizes.iter().flat_map(|s| s.to_be_bytes());
        table.extend(full(
            b"stsz",
            0,
            &join!(
                be(0),
                be(self.sizes.len() as u32),
                sizes.collect::<Vec<_>>()
            ),
        ));
        let count = be(self.chunks.len() as u32);
        if self
            .chunks
            .last()
            .is_some_and(|chunk| chunk.0 > u64::from(u32::MAX))
        {
            let places = self.chunks.iter().flat_map(|c| c.0.to_be_bytes());
            table.extend(full(b"co64", 0, &join!(count, places.collect::<Vec<_>>())));
        } else {
            let places = self.chunks.iter().flat_map(|c| (c.0 as u32).to_be_bytes());
            table.extend(full(b"stco", 0, &join!(count, places.collect::<Vec<_>>())));
        }
        table
    }

    fn entry(&self) -> Vec<u8> {
        let picture = |name: &[u8; 4], width: u32, height: u32, settings: Vec<u8>| {
            // BT.709, limited range.
            let colors = atom(b"colr", &join!(*b"nclx", short(1), short(1), short(1), [0]));
            atom(
                name,
                &join!(
                    [0; 6],
                    short(1),
                    [0; 16],
                    short(width as u16),
                    short(height as u16),
                    be(0x48_0000),
                    be(0x48_0000),
                    [0; 4],
                    short(1),
                    [0; 32],
                    short(24),
                    [255; 2],
                    settings,
                    colors
                ),
            )
        };
        match &self.info.media {
            Media::Avc {
                width,
                height,
                settings,
            } => picture(b"avc1", *width, *height, atom(b"avcC", settings)),
            Media::Hevc {
                width,
                height,
                settings,
            } => picture(b"hvc1", *width, *height, atom(b"hvcC", settings)),
            Media::Copied { entry, .. } => entry.clone(),
            Media::Aac {
                rate,
                channels,
                settings,
                bitrate,
                ..
            } => {
                let part = |tag: u8, content: Vec<u8>| {
                    join!([tag, 0x80, 0x80, 0x80, content.len() as u8], content)
                };
                let decoder = part(
                    4,
                    join!(
                        [0x40, 0x15, 0, 0, 0],
                        be(*bitrate),
                        be(*bitrate),
                        part(5, settings.clone())
                    ),
                );
                let stream = part(3, join!(short(0), [0], decoder, part(6, vec![2])));
                atom(
                    b"mp4a",
                    &join!(
                        [0; 6],
                        short(1),
                        [0; 8],
                        short(*channels),
                        short(16),
                        [0; 4],
                        be(rate << 16),
                        full(b"esds", 0, &stream)
                    ),
                )
            }
        }
    }
}

/// The settings box content for H.264, made from the encoder's two parameter sets.
pub fn avc_settings(sps: &[u8], pps: &[u8]) -> Vec<u8> {
    join!(
        [1, sps[1], sps[2], sps[3], 0xff, 0xe1],
        short(sps.len() as u16),
        sps.to_vec(),
        [1],
        short(pps.len() as u16),
        pps.to_vec()
    )
}

/// The settings box content for H.265, made from the encoder's three parameter sets.
pub fn hevc_settings(vps: &[u8], sps: &[u8], pps: &[u8]) -> Vec<u8> {
    // Level and profile follow the two bytes of the unit's head and one of its own, with the
    // bytes left out that only keep start codes from appearing by accident.
    let mut plain = Vec::with_capacity(sps.len());
    for (index, &byte) in sps.iter().enumerate() {
        if byte != 3 || index < 2 || sps[index - 1] != 0 || sps[index - 2] != 0 {
            plain.push(byte);
        }
    }
    let profile = plain.get(3..15).unwrap_or(&[0; 12]);
    let mut out = join!(
        [1],
        profile,
        [0xf0, 0, 0xfc, 0xfd, 0xf8, 0xf8, 0, 0, 0x0f, 3]
    );
    for (kind, unit) in [(32u8, vps), (33, sps), (34, pps)] {
        out.extend(join!(
            [0x80 | kind],
            short(1),
            short(unit.len() as u16),
            unit
        ));
    }
    out
}

/// Splits a stream with start codes into its units, without the start codes.
pub fn units(stream: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = stream;
    std::iter::from_fn(move || {
        loop {
            let start = find(rest)? + 3;
            let unit = &rest[start..];
            let end = find(unit).unwrap_or(unit.len());
            rest = &unit[end..];
            // A longer start code leaves a zero at the end of the unit before it.
            let unit = &unit[..end];
            let zeros = unit.iter().rev().take_while(|b| **b == 0).count();
            if unit.len() > zeros {
                return Some(&unit[..unit.len() - zeros]);
            }
        }
    })
}

fn find(data: &[u8]) -> Option<usize> {
    let mut at = 0;
    while at + 3 <= data.len() {
        match data[at + 2] {
            0 => at += 1,
            1 if data[at] == 0 && data[at + 1] == 0 => return Some(at),
            _ => at += 3,
        }
    }
    None
}

/// Moves the index of a finished file to its front, so that it can be played while it is still
/// being downloaded.
pub fn index_first(path: &Path) -> io::Result<()> {
    let mut file = File::open(path)?;
    let total = file.metadata()?.len();
    // Top level atoms as (name, start, size).
    let mut atoms: Vec<([u8; 4], u64, u64)> = Vec::new();
    let mut at = 0;
    while at + 8 <= total {
        file.seek(SeekFrom::Start(at))?;
        let mut head = [0; 16];
        let known = file.read(&mut head)?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        if size == 1 && known == 16 {
            size = u64::from_be_bytes([
                head[8], head[9], head[10], head[11], head[12], head[13], head[14], head[15],
            ]);
        }
        if size == 0 {
            size = total - at;
        }
        if size < 8 || at + size > total {
            return Err(io::ErrorKind::InvalidData.into());
        }
        atoms.push(([head[4], head[5], head[6], head[7]], at, size));
        at += size;
    }
    let place = |name: &[u8; 4]| atoms.iter().position(|a| &a.0 == name);
    let (Some(index), Some(media)) = (place(b"moov"), place(b"mdat")) else {
        return Err(io::ErrorKind::InvalidData.into());
    };
    if index < media {
        return Ok(());
    }
    let (_, start, size) = atoms[index];
    let mut moov = vec![0; size as usize];
    file.seek(SeekFrom::Start(start))?;
    file.read_exact(&mut moov)?;
    // Everything from the media on moves back by the size of the index.
    if !move_places(&mut moov[8..], atoms[media].1, size) {
        return Ok(());
    }
    let new = path.with_extension("tmp");
    let mut out = File::create(&new)?;
    let mut copy = |from: u64, to: u64, out: &mut File| -> io::Result<()> {
        file.seek(SeekFrom::Start(from))?;
        io::copy(&mut (&mut file).take(to - from), out).map(|_| ())
    };
    copy(0, atoms[media].1, &mut out)?;
    out.write_all(&moov)?;
    copy(atoms[media].1, start, &mut out)?;
    copy(start + size, total, &mut out)?;
    drop(out);
    drop(file);
    std::fs::rename(new, path)
}

/// Adds to every place in the file that the index points to, from `after` on. `false` when a
/// place no longer fits its 32 bits.
fn move_places(content: &mut [u8], after: u64, by: u64) -> bool {
    let mut at = 0;
    while at + 8 <= content.len() {
        let size = u32::from_be_bytes([
            content[at],
            content[at + 1],
            content[at + 2],
            content[at + 3],
        ]) as usize;
        if size < 8 || at + size > content.len() {
            return true;
        }
        let name = [
            content[at + 4],
            content[at + 5],
            content[at + 6],
            content[at + 7],
        ];
        let inner = &mut content[at + 8..at + size];
        match &name {
            b"trak" | b"mdia" | b"minf" | b"stbl" => {
                if !move_places(inner, after, by) {
                    return false;
                }
            }
            b"stco" if inner.len() >= 8 => {
                for place in inner[8..].as_chunks_mut::<4>().0 {
                    let old = u64::from(u32::from_be_bytes(*place));
                    let Ok(new) = u32::try_from(old + if old >= after { by } else { 0 }) else {
                        return false;
                    };
                    *place = new.to_be_bytes();
                }
            }
            b"co64" if inner.len() >= 8 => {
                for place in inner[8..].as_chunks_mut::<8>().0 {
                    let old = u64::from_be_bytes(*place);
                    *place = (old + if old >= after { by } else { 0 }).to_be_bytes();
                }
            }
            _ => {}
        }
        at += size;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracks() -> Vec<TrackInfo> {
        let sps = [0x67, 0x64, 0, 0x28, 0xac];
        let video = Media::Avc {
            width: 1920,
            height: 1080,
            settings: avc_settings(&sps, &[0x68, 0xee]),
        };
        let sound = Media::Aac {
            rate: 48_000,
            channels: 2,
            settings: vec![0x11, 0x90],
            bitrate: 192_000,
            priming: 1024,
        };
        vec![
            TrackInfo {
                media: video,
                name: "Video".into(),
                on: true,
            },
            TrackInfo {
                media: sound,
                name: "Game".into(),
                on: true,
            },
        ]
    }

    fn write(path: &Path, expected: usize) -> Vec<u8> {
        let mut writer = Writer::create(path, tracks(), expected).unwrap();
        for n in 0..120u32 {
            writer.sample(0, &[n as u8; 50], 1500, n % 60 == 0).unwrap();
            if n % 2 == 0 {
                writer.sample(1, &[200; 9], 1024, true).unwrap();
            }
        }
        let size = writer.finish().unwrap();
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(size, bytes.len() as u64);
        bytes
    }

    fn find_atom(bytes: &[u8], name: &[u8; 4]) -> usize {
        bytes.windows(4).position(|w| w == name).unwrap()
    }

    /// The first entry of the first chunk table.
    fn first_place(bytes: &[u8]) -> usize {
        let at = find_atom(bytes, b"stco") + 12;
        u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
    }

    #[test]
    fn writes_the_index_first() {
        let path = std::env::temp_dir().join(format!("mp4-front-{}.mp4", std::process::id()));
        let bytes = write(&path, 200);
        std::fs::remove_file(&path).unwrap();
        assert!(find_atom(&bytes, b"moov") < find_atom(&bytes, b"mdat"));
        let place = first_place(&bytes);
        assert_eq!(bytes[place..place + 50], [0; 50]);
        assert_eq!(bytes[place + 50], 200, "sound follows the first picture");
    }

    #[test]
    fn moves_the_index_to_the_front() {
        let path = std::env::temp_dir().join(format!("mp4-back-{}.mp4", std::process::id()));
        // Too little space on purpose: the index lands at the end.
        let mut writer = Writer::create(&path, tracks(), 0).unwrap();
        for n in 0..3000u32 {
            writer
                .sample(0, &[1 + (n % 9) as u8; 20], 1500, n % 60 == 0)
                .unwrap();
        }
        writer.finish().unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(find_atom(&before, b"moov") > find_atom(&before, b"mdat"));
        index_first(&path).unwrap();
        let after = std::fs::read(&path).unwrap();
        assert_eq!(before.len(), after.len());
        assert!(find_atom(&after, b"moov") < find_atom(&after, b"mdat"));
        let (old, new) = (first_place(&before), first_place(&after));
        assert_eq!(before[old..old + 60], after[new..new + 60]);
        index_first(&path).unwrap();
        assert_eq!(after, std::fs::read(&path).unwrap(), "nothing left to do");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn reads_back_what_it_wrote() {
        let path = std::env::temp_dir().join(format!("mp4-read-{}.mp4", std::process::id()));
        write(&path, 200);
        let mut source = Source::video(&path).unwrap();
        assert_eq!(
            (source.width, source.height, source.units),
            (1920, 1080, VIDEO_UNITS)
        );
        assert_eq!(source.samples.len(), 120);
        let keys: Vec<usize> = (0..120).filter(|&n| source.samples[n].key).collect();
        assert_eq!(keys, [0, 60]);
        assert_eq!(source.samples[61].time, 61 * 1500);
        for n in [0, 1, 59, 119] {
            assert_eq!(source.read(n).unwrap(), [n as u8; 50]);
        }
        let sets = source.parameter_sets().unwrap();
        assert_eq!(
            sets,
            [
                &[0, 0, 0, 5, 0x67, 0x64, 0, 0x28, 0xac][..],
                &[0, 0, 0, 2, 0x68, 0xee]
            ]
            .concat()
        );
        // Pictures that are shown in another order than they are decoded.
        let media = Media::Copied {
            width: 1920,
            height: 1080,
            units: 30,
            entry: source.entry.clone(),
        };
        let track = TrackInfo {
            media,
            name: "Video".into(),
            on: true,
        };
        let mut writer = Writer::create(&path, vec![track], 10).unwrap();
        for (n, shift) in [2, 4, 1, 2].into_iter().enumerate() {
            writer
                .shifted_sample(0, &[n as u8; 9], 1, n == 0, shift)
                .unwrap();
        }
        writer.finish().unwrap();
        let copied = Source::video(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(copied.entry, source.entry);
        assert_eq!(
            copied.samples.iter().map(|s| s.time).collect::<Vec<_>>(),
            [0, 3, 1, 3]
        );
    }

    #[test]
    fn splits_a_stream_into_units() {
        let stream = [
            0, 0, 0, 1, 0x67, 5, 6, 0, 0, 1, 0x68, 7, 0, 0, 0, 1, 0x65, 0, 0, 3, 1,
        ];
        let found: Vec<&[u8]> = units(&stream).collect();
        assert_eq!(found, [&[0x67, 5, 6][..], &[0x68, 7], &[0x65, 0, 0, 3, 1]]);
        assert_eq!(units(&[1, 2, 3]).count(), 0);
    }
}
