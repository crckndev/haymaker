//! The last minutes of a game, in short files that are thrown away again.
//!
//! Every file starts with a picture that needs no other, so any of them can be cut and played on
//! its own, also after a crash. Each holds pictures and sound the way they arrived.

use crate::record::lock;
use gpu::{Error, Result};
use link::TrackKind;
use serde::{Deserialize, Serialize};
use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use windows::Win32::Storage::FileSystem::FILE_FLAG_NO_BUFFERING;

/// Files are written in pieces of this size, past Windows' own cache, so that recording does not
/// push the game's files out of it.
const BLOCK: usize = 1 << 20;
const PAGE: usize = 4096;
/// How much may wait for a slow drive before pictures are left out.
const WAITING: usize = 8;
/// Length of a file, in seconds.
const LONG: u64 = 8;
const MAGIC: u32 = 0x3147_4553;
const HEAD: usize = 24;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackDesc {
    pub kind: TrackKind,
    pub name: String,
    pub volume: f32,
}

/// What a series of files holds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StreamInfo {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub hevc: bool,
    pub tracks: Vec<TrackDesc>,
    /// When picture 0 was taken, in 100 ns units of the performance counter.
    pub start: i64,
}

/// Memory whose address and size suit writing past the cache.
struct Block {
    data: *mut u8,
    used: usize,
}

unsafe impl Send for Block {}

impl Block {
    const LAYOUT: Layout = match Layout::from_size_align(BLOCK, PAGE) {
        Ok(layout) => layout,
        Err(_) => panic!("a block has a valid size"),
    };

    fn new() -> Self {
        let data = unsafe { alloc(Self::LAYOUT) };
        if data.is_null() {
            handle_alloc_error(Self::LAYOUT);
        }
        Self { data, used: 0 }
    }

    /// Takes as much as fits and returns the rest.
    fn fill<'a>(&mut self, bytes: &'a [u8]) -> &'a [u8] {
        let (now, rest) = bytes.split_at(bytes.len().min(BLOCK - self.used));
        unsafe { std::ptr::copy_nonoverlapping(now.as_ptr(), self.data.add(self.used), now.len()) };
        self.used += now.len();
        rest
    }

    /// The content, with zeros up to the next whole page.
    fn pages(&mut self) -> &[u8] {
        let end = self.used.next_multiple_of(PAGE);
        unsafe {
            std::ptr::write_bytes(self.data.add(self.used), 0, end - self.used);
            std::slice::from_raw_parts(self.data, end)
        }
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        unsafe { dealloc(self.data, Self::LAYOUT) };
    }
}

enum Job {
    Open(PathBuf),
    Write(Block),
    Close,
    Delete(PathBuf),
    /// Moves a file from memory to the drive.
    Save(PathBuf),
    /// Answers once everything before it is on the drive.
    Sync(SyncSender<()>),
}

/// Opens a file that is written past Windows' own cache, if the drive can do that.
fn create(path: &Path) -> Option<File> {
    let mut options = File::options();
    options.write(true).create(true).truncate(true);
    options
        .clone()
        .custom_flags(FILE_FLAG_NO_BUFFERING.0)
        .open(path)
        .or_else(|_| options.open(path))
        .ok()
}

/// Files that are complete on the drive, for those that only go there when they are needed.
type Saved = Arc<Mutex<HashSet<PathBuf>>>;

/// Keeps files in memory, on a thread of its own, and moves them to the drive when asked.
fn keep_all(jobs: Receiver<Job>, empty: SyncSender<Block>, folder: &Path, saved: &Saved) {
    let mut held: HashMap<PathBuf, Vec<Block>> = HashMap::new();
    let mut open = PathBuf::new();
    let give_back = |blocks: Vec<Block>| {
        for mut block in blocks {
            block.used = 0;
            let _ = empty.try_send(block);
        }
    };
    for job in jobs {
        match job {
            Job::Open(path) => {
                held.insert(path.clone(), Vec::new());
                open = path;
            }
            Job::Write(block) => {
                if let Some(blocks) = held.get_mut(&open) {
                    blocks.push(block);
                }
            }
            Job::Close => {}
            Job::Delete(path) => {
                held.remove(&path).map(give_back);
                if lock(saved).remove(&path) {
                    drop(std::fs::remove_file(path));
                }
            }
            Job::Save(path) => {
                let Some(mut blocks) = held.remove(&path) else {
                    continue;
                };
                let written = create(&path).is_some_and(|mut file| {
                    blocks.iter_mut().all(|b| file.write_all(b.pages()).is_ok())
                });
                give_back(blocks);
                // Also when it did not work: waiting longer would not help.
                let _ = written;
                lock(saved).insert(path);
            }
            Job::Sync(answer) => drop(answer.send(())),
        }
    }
    let _ = std::fs::remove_dir(folder);
    let _ = folder.parent().map(std::fs::remove_dir);
}

/// Writes blocks on a thread of its own, so a drive that has to wake up holds up nothing else.
fn write_all(jobs: Receiver<Job>, empty: SyncSender<Block>, folder: &Path) {
    let mut file: Option<File> = None;
    for job in jobs {
        match job {
            Job::Open(path) => file = create(&path),
            Job::Write(mut block) => {
                if let Some(open) = &mut file
                    && open.write_all(block.pages()).is_err()
                {
                    // The drive is full or gone. The next file tries again.
                    file = None;
                }
                block.used = 0;
                let _ = empty.try_send(block);
            }
            Job::Close => file = None,
            Job::Delete(path) => drop(std::fs::remove_file(path)),
            Job::Save(_) => {}
            Job::Sync(answer) => drop(answer.send(())),
        }
    }
    drop(file);
    // Only empty folders go away: this one, and the one of the game if it was the last.
    let _ = std::fs::remove_dir(folder);
    let _ = folder.parent().map(std::fs::remove_dir);
}

#[derive(Clone, Debug)]
pub struct Segment {
    pub path: PathBuf,
    /// First picture, and the one after the last.
    pub from: u64,
    pub to: u64,
    pub bytes: u64,
}

/// Collects pictures and sound, and keeps the last minutes of them.
pub struct Store {
    folder: PathBuf,
    pub info: StreamInfo,
    /// Finished files, oldest first, and the one that is being written.
    segments: VecDeque<Segment>,
    open: Option<Segment>,
    block: Block,
    /// `None` once everything is over.
    jobs: Option<SyncSender<Job>>,
    empty: Receiver<Block>,
    writer: Option<JoinHandle<()>>,
    count: u32,
    /// Pictures to keep.
    kept: u64,
    /// Parts that must stay although they are older: first picture, and the one after the last.
    pins: Vec<(u32, u64, u64)>,
    next_pin: u32,
    /// Starts a new file with the next picture that can stand alone.
    cut_soon: bool,
    /// The drive did not keep up. Nothing is taken until the next picture that stands alone.
    skipping: bool,
    /// Files stay in memory until someone needs them. What is on the drive, and what was asked
    /// to go there.
    saved: Option<Saved>,
    asked: HashSet<PathBuf>,
    pub lost: u64,
    pub newest: u64,
}

impl Store {
    /// With `in_memory`, the drive is left alone until something is saved.
    pub fn new(
        folder: PathBuf,
        info: StreamInfo,
        kept_seconds: u32,
        in_memory: bool,
    ) -> Result<Self> {
        std::fs::create_dir_all(&folder)
            .map_err(|_| Error::Unsupported("the folder for the last minutes"))?;
        let (jobs, work) = sync_channel(WAITING * 4);
        let (give, empty) = sync_channel(WAITING);
        let place = folder.clone();
        let saved: Option<Saved> = in_memory.then(Arc::default);
        let own = saved.clone();
        let writer = std::thread::Builder::new()
            .name("drive".into())
            .stack_size(96 * 1024)
            .spawn(move || match own {
                Some(saved) => keep_all(work, give, &place, &saved),
                None => write_all(work, give, &place),
            })
            .map_err(|_| Error::Unsupported("another thread"))?;
        Ok(Self {
            folder,
            kept: u64::from(kept_seconds) * u64::from(info.fps),
            info,
            segments: VecDeque::new(),
            open: None,
            block: Block::new(),
            jobs: Some(jobs),
            empty,
            writer: Some(writer),
            count: 0,
            pins: Vec::new(),
            next_pin: 0,
            cut_soon: false,
            skipping: true,
            saved,
            asked: HashSet::new(),
            lost: 0,
            newest: 0,
        })
    }

    /// Gives the drive something to do. `false` when it has too much to do already.
    fn job(&self, job: Job) -> bool {
        self.jobs
            .as_ref()
            .is_some_and(|jobs| jobs.try_send(job).is_ok())
    }

    pub fn video(&mut self, data: &[u8], frame: u64, key: bool) {
        self.newest = frame + 1;
        if key {
            let long = self
                .open
                .as_ref()
                .is_some_and(|s| frame - s.from >= LONG * u64::from(self.info.fps));
            if long || self.cut_soon || self.skipping || self.open.is_none() {
                self.start_file(frame);
            }
        }
        if self.skipping {
            self.lost += 1;
            return;
        }
        if let Some(open) = &mut self.open {
            open.to = frame + 1;
        }
        self.record(1, 0, key, 0, frame as i64, data);
    }

    pub fn sound(&mut self, track: u8, time: i64, samples: &[i16]) {
        if self.skipping || samples.is_empty() {
            return;
        }
        // Silence is only noted.
        if samples.iter().all(|s| *s == 0) {
            return self.record(3, track, false, samples.len() as u32 / 2, time, &[]);
        }
        let bytes = unsafe {
            std::slice::from_raw_parts(samples.as_ptr().cast::<u8>(), size_of_val(samples))
        };
        self.record(2, track, false, samples.len() as u32 / 2, time, bytes);
    }

    fn record(&mut self, kind: u8, track: u8, key: bool, samples: u32, time: i64, data: &[u8]) {
        let mut head = [0u8; HEAD];
        head[..4].copy_from_slice(&MAGIC.to_le_bytes());
        head[4..8].copy_from_slice(&[kind, track, u8::from(key), 0]);
        head[8..12].copy_from_slice(&(data.len() as u32).to_le_bytes());
        head[12..16].copy_from_slice(&samples.to_le_bytes());
        head[16..].copy_from_slice(&time.to_le_bytes());
        self.put(&head);
        self.put(data);
    }

    fn put(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() && !self.skipping {
            bytes = self.block.fill(bytes);
            if self.block.used == BLOCK {
                self.pass_on();
            }
        }
    }

    /// Gives the current block to the drive and goes on with an empty one.
    fn pass_on(&mut self) {
        let next = self.empty.try_recv().unwrap_or_else(|_| Block::new());
        let full = std::mem::replace(&mut self.block, next);
        if let Some(open) = &mut self.open {
            open.bytes += full.used as u64;
        }
        if !self.job(Job::Write(full)) {
            self.skipping = true;
        }
    }

    fn close_file(&mut self) {
        if self.block.used > 0 {
            self.pass_on();
        }
        if let Some(open) = self.open.take() {
            self.job(Job::Close);
            // Without an end, a recording would fill the memory.
            if self
                .pins
                .iter()
                .any(|pin| pin.2 == u64::MAX && open.to > pin.1)
            {
                self.save(&open.path);
            }
            self.segments.push_back(open);
        }
    }

    /// Has a file moved from memory to the drive. `true` once it is there.
    fn save(&mut self, path: &Path) -> bool {
        let Some(saved) = &self.saved else {
            return true;
        };
        if lock(saved).contains(path) {
            return true;
        }
        if !self.asked.contains(path) && self.job(Job::Save(path.to_owned())) {
            self.asked.insert(path.to_owned());
        }
        false
    }

    fn start_file(&mut self, frame: u64) {
        self.close_file();
        self.forget_old();
        (self.cut_soon, self.skipping) = (false, false);
        self.block.used = 0;
        let path = self.folder.join(format!("{:06}.part", self.count));
        self.count += 1;
        if !self.job(Job::Open(path.clone())) {
            self.skipping = true;
            return;
        }
        self.open = Some(Segment {
            path,
            from: frame,
            to: frame,
            bytes: 0,
        });
        // A page with a description, so that a single file is enough to make sense of it.
        let text = serde_json::to_vec(&self.info).unwrap_or_default();
        let mut page = Vec::with_capacity(PAGE);
        page.extend(MAGIC.to_le_bytes());
        page.extend((text.len() as u32).to_le_bytes());
        page.extend(&text[..text.len().min(PAGE - 8)]);
        page.resize(PAGE, 0);
        self.put(&page);
    }

    /// Deletes files that are older than what is kept, unless someone still needs them.
    fn forget_old(&mut self) {
        let oldest = self.newest.saturating_sub(self.kept);
        let needed = |s: &Segment| {
            s.to > oldest || self.pins.iter().any(|pin| s.from < pin.2 && s.to > pin.1)
        };
        let (keep, gone): (VecDeque<_>, VecDeque<_>) = self.segments.drain(..).partition(needed);
        self.segments = keep;
        for segment in gone {
            self.asked.remove(&segment.path);
            self.job(Job::Delete(segment.path));
        }
    }

    /// The oldest picture from which everything up to now is there.
    pub fn oldest(&self) -> u64 {
        let mut from = self.open.as_ref().map_or(self.newest, |s| s.from);
        for segment in self.segments.iter().rev() {
            if segment.to != from {
                break;
            }
            from = segment.from;
        }
        from
    }

    /// The picture that was taken at a time on the performance counter.
    pub fn picture_at(&self, time: i64) -> u64 {
        let since = i128::from((time - self.info.start).max(0));
        (since * i128::from(self.info.fps) / 10_000_000) as u64
    }

    /// Gives up the oldest pictures of a part when it has become larger than this.
    pub fn limit(&mut self, id: u32, bytes: u64) {
        let Some(pin) = self.pins.iter_mut().find(|pin| pin.0 == id) else {
            return;
        };
        let mut sum = self.open.as_ref().map_or(0, |s| s.bytes);
        for segment in self.segments.iter().rev() {
            sum += segment.bytes;
            if sum > bytes {
                pin.1 = pin.1.max(segment.to);
                break;
            }
        }
        self.forget_old();
    }

    /// Keeps a part until `unpin`. `to` may lie in the future.
    pub fn pin(&mut self, from: u64, to: u64) -> u32 {
        self.next_pin += 1;
        self.pins.push((self.next_pin, from, to));
        self.next_pin
    }

    pub fn unpin(&mut self, id: u32) {
        self.pins.retain(|pin| pin.0 != id);
        self.forget_old();
    }

    /// The finished files that hold a part, or `None` while the last of it is being written.
    pub fn files(&mut self, from: u64, to: u64) -> Option<Vec<PathBuf>> {
        if self.open.as_ref().is_some_and(|open| open.from < to) {
            self.cut_soon = true;
            return None;
        }
        let inside = self.segments.iter().filter(|s| s.from < to && s.to > from);
        let files: Vec<PathBuf> = inside.map(|s| s.path.clone()).collect();
        // All of them are asked for before anyone waits.
        let there = files.iter().filter(|file| self.save(file)).count();
        (there == files.len()).then_some(files)
    }

    /// Finishes the last file and waits until everything is on the drive.
    pub fn finish(&mut self) {
        self.close_file();
        self.skipping = true;
        let (answer, done) = sync_channel(1);
        if self
            .jobs
            .as_ref()
            .is_some_and(|jobs| jobs.send(Job::Sync(answer)).is_ok())
        {
            let _ = done.recv();
        }
    }
}

impl Drop for Store {
    /// Nobody needs these minutes any more.
    fn drop(&mut self) {
        self.close_file();
        if let Some(jobs) = self.jobs.take() {
            for segment in self.segments.drain(..) {
                let _ = jobs.send(Job::Delete(segment.path));
            }
        }
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

/// One entry of a file.
pub enum Record {
    /// A picture as the encoder wrote it, with its place in the series.
    Video {
        data: Vec<u8>,
        frame: u64,
        key: bool,
    },
    /// Sound with the time of its first sample.
    Sound {
        track: usize,
        time: i64,
        samples: Vec<i16>,
    },
}

pub struct Reader {
    file: BufReader<File>,
    pub info: StreamInfo,
}

impl Reader {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let mut file = BufReader::with_capacity(1 << 18, File::open(path)?);
        let mut page = [0u8; PAGE];
        file.read_exact(&mut page)?;
        let number =
            |at: usize| u32::from_le_bytes([page[at], page[at + 1], page[at + 2], page[at + 3]]);
        let length = number(4) as usize;
        if number(0) != MAGIC || length > PAGE - 8 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let info = serde_json::from_slice(&page[8..8 + length])?;
        Ok(Self { file, info })
    }

    /// The next entry, or `None` at the end or where the program was stopped while writing.
    pub fn next(&mut self) -> Option<Record> {
        let mut head = [0u8; HEAD];
        self.file.read_exact(&mut head).ok()?;
        let number =
            |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        if number(0) != MAGIC {
            return None;
        }
        let (length, count) = (number(8) as usize, number(12) as usize);
        if length > 1 << 27 || count > 1 << 24 {
            return None;
        }
        let time = i64::from_le_bytes(head[16..].try_into().ok()?);
        let mut data = vec![0; length];
        self.file.read_exact(&mut data).ok()?;
        let track = usize::from(head[5]);
        match head[4] {
            1 => Some(Record::Video {
                data,
                frame: time as u64,
                key: head[6] != 0,
            }),
            2 => {
                let samples = data
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| i16::from_le_bytes(*b))
                    .collect();
                Some(Record::Sound {
                    track,
                    time,
                    samples,
                })
            }
            3 => Some(Record::Sound {
                track,
                time,
                samples: vec![0; count * 2],
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str, kept: u32) -> Store {
        store_in(name, kept, false)
    }

    fn store_in(name: &str, kept: u32, in_memory: bool) -> Store {
        let folder = std::env::temp_dir().join(format!("segments-{name}-{}", std::process::id()));
        let info = StreamInfo {
            width: 64,
            height: 36,
            fps: 10,
            tracks: vec![TrackDesc::default()],
            ..Default::default()
        };
        Store::new(folder, info, kept, in_memory).unwrap()
    }

    /// Pictures of a hundred kilobytes, one that stands alone every second, and some sound.
    fn feed(store: &mut Store, frames: std::ops::Range<u64>) {
        for frame in frames {
            store.video(&vec![frame as u8; 100_000], frame, frame % 10 == 0);
            store.sound(0, frame as i64 * 1_000_000, &[frame as i16; 960]);
            store.sound(0, frame as i64 * 1_000_000 + 500_000, &[0; 960]);
            // The drive gets the time that it has in reality.
            if frame % 20 == 0 {
                let (answer, done) = sync_channel(1);
                store
                    .jobs
                    .as_ref()
                    .unwrap()
                    .send(Job::Sync(answer))
                    .unwrap();
                done.recv().unwrap();
            }
        }
    }

    fn wait(store: &Store) {
        let (answer, done) = sync_channel(1);
        store
            .jobs
            .as_ref()
            .unwrap()
            .send(Job::Sync(answer))
            .unwrap();
        done.recv().unwrap();
    }

    #[test]
    fn leaves_the_drive_alone_until_something_is_saved() {
        let mut store = store_in("memory", 60, true);
        let on_drive = |store: &Store| std::fs::read_dir(&store.folder).unwrap().count();
        feed(&mut store, 0..205);
        assert_eq!(on_drive(&store), 0);
        assert!(store.files(150, 200).is_none());
        feed(&mut store, 205..211);
        // The first time, it only starts.
        assert!(store.files(150, 200).is_none());
        wait(&store);
        let files = store.files(150, 200).unwrap();
        assert_eq!((files.len(), on_drive(&store)), (2, 2));
        let mut reader = Reader::open(&files[0]).unwrap();
        let mut pictures = 0;
        while let Some(record) = reader.next() {
            pictures += u32::from(matches!(record, Record::Video { .. }));
        }
        assert!(pictures >= 50, "{pictures}");
        // A recording without an end goes to the drive piece by piece.
        let pin = store.pin(200, u64::MAX);
        feed(&mut store, 211..500);
        wait(&store);
        assert!(on_drive(&store) >= 3);
        store.unpin(pin);
        feed(&mut store, 500..1200);
        wait(&store);
        assert_eq!(on_drive(&store), 0, "nothing stays behind");
        let folder = store.folder.clone();
        drop(store);
        assert!(!folder.exists());
    }

    #[test]
    fn gives_back_what_was_recorded() {
        let mut store = store("back", 600);
        feed(&mut store, 0..205);
        assert_eq!(store.oldest(), 0);
        assert!(
            store.files(150, 205).is_none(),
            "the end is still being written"
        );
        feed(&mut store, 205..211);
        let files = store.files(150, 205).unwrap();
        assert_eq!(files.len(), 2);
        store.finish();
        let mut expected = 80;
        let mut sounds = 0;
        for file in &files {
            let mut reader = Reader::open(file).unwrap();
            assert_eq!(reader.info, store.info);
            while let Some(record) = reader.next() {
                match record {
                    Record::Video { data, frame, key } => {
                        assert_eq!((frame, key), (expected, expected % 10 == 0));
                        assert!(data.len() == 100_000 && data.iter().all(|b| *b == frame as u8));
                        expected += 1;
                    }
                    Record::Sound { samples, .. } => {
                        assert_eq!(samples.len(), 960);
                        sounds += 1;
                    }
                }
            }
        }
        assert_eq!((expected, sounds), (210, 260));
        assert_eq!(store.lost, 0);
        let folder = store.folder.clone();
        drop(store);
        assert!(!folder.exists(), "nothing stays behind");
    }

    #[test]
    fn forgets_old_parts_unless_they_are_needed() {
        let mut store = store("old", 10);
        feed(&mut store, 0..100);
        let pin = store.pin(5, 40);
        feed(&mut store, 100..600);
        store.finish();
        let there = |store: &Store| std::fs::read_dir(&store.folder).unwrap().count();
        assert_eq!(store.segments.front().unwrap().from, 0, "someone needs it");
        assert!(there(&store) <= 5, "{} files", there(&store));
        assert!(
            store.oldest() >= 400,
            "what is pinned does not reach until now"
        );
        store.unpin(pin);
        store.finish();
        assert!(store.segments.front().unwrap().from >= 400);
        assert_eq!(there(&store), store.segments.len());
    }
}
