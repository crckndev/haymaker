//! Follows what happens in a game and makes clips of it, without anyone pressing a key.

use super::{Desk, Made, News, Origin, YELLOW, unix_time};
use crate::note::Look;
use crate::record::lock;
use crate::segments::Store;
use capture::clock_now;
use detect::cs2::{self, Address, Server};
use detect::{Happening, Highlight, MatchInfo, Replay, Rules, SECOND, highlights, places};
use link::{ClipInfo, Event, Kind};
use std::collections::{HashMap, HashSet};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, GetDiskFreeSpaceExW};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, IDLE_PRIORITY_CLASS};
use windows::core::HSTRING;

/// How long after a round something can still happen in it.
const AFTERWARDS: i64 = 9 * SECOND;
/// How often the folder with replays is looked at.
const LOOK: Duration = Duration::from_secs(5);
/// How long to wait for the last replay once the game is closed.
const LAST: Duration = Duration::from_secs(90);
/// How far the clock of a Siege replay may be off.
const REACH: i64 = 75;

/// Something new about the game.
pub(super) enum Heard {
    Cs2(Vec<cs2::News>),
    Loud(i64),
    Replay(PathBuf, Option<Box<Replay>>),
}

/// A match with its own place in the library.
struct Current {
    id: String,
    started: i64,
    info: MatchInfo,
    rounds: bool,
    deathmatch: bool,
}

/// Footage that must not be thrown away yet.
struct Hold {
    store: Arc<Mutex<Store>>,
    pin: u32,
}

impl Hold {
    /// Keeps everything from a moment on.
    fn new(store: Arc<Mutex<Store>>, from: i64) -> Self {
        let pin = {
            let mut files = lock(&store);
            let from = files.picture_at(from);
            files.pin(from, u64::MAX)
        };
        Self { store, pin }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        lock(&self.store).unpin(self.pin);
    }
}

/// Files that the game writes about its matches.
struct Replays {
    siege: bool,
    folder: PathBuf,
    since: SystemTime,
    read: HashSet<PathBuf>,
    /// How large files were at the last look.
    sizes: HashMap<PathBuf, u64>,
    /// Files that could not be read, and how large they were. They may not have been finished.
    failed: HashMap<PathBuf, u64>,
    reading: bool,
    looked: Instant,
    /// There were replays not long ago, so there will be some again.
    expected: bool,
    ended: Option<Instant>,
    /// How many bytes of footage may wait for replays.
    room: u64,
}

#[derive(Default)]
pub(super) struct Auto {
    server: Option<Server>,
    replays: Option<Replays>,
    /// Counter-Strike 2 has reported something.
    pub heard: bool,
    /// Whether a match is running. `None` if nobody knows.
    pub in_match: Option<bool>,
    current: Option<Current>,
    count: u32,
    /// What has happened and is not decided yet.
    open: Vec<Happening>,
    holds: Vec<Hold>,
    /// Since when the round is over.
    over: Option<i64>,
    /// Clips whose last seconds are still being played, and the round they are from.
    due: Vec<(Highlight, Hold, Option<u32>)>,
    /// What the last note said that came before its clip.
    told: String,
    origin: Option<Origin>,
}

impl Auto {
    pub fn origin(&self) -> Option<&Origin> {
        self.origin.as_ref()
    }

    /// The match or, outside of one, the time since the game was started.
    pub fn session(&self, origin: &Origin) -> (String, i64) {
        self.current.as_ref().map_or_else(
            || (origin.id.clone(), origin.started),
            |c| (c.id.clone(), c.started),
        )
    }

    /// Writes down what is known about the match.
    pub fn describe(&self, info: &mut ClipInfo) {
        let Some(current) = &self.current else {
            return;
        };
        describe(&current.info, info);
        if info.detail.is_none() && info.kind != Kind::Whole {
            info.detail = current.info.round.map(|n| format!("round {n}"));
        }
    }

    /// Whether the game is closed and nothing is awaited any more.
    pub fn is_done(&self) -> bool {
        self.replays.is_none()
    }
}

fn describe(known: &MatchInfo, info: &mut ClipInfo) {
    info.map = known.map.clone().or(info.map.take());
    info.score = known.score.or(info.score);
    info.outcome = known.outcome.or(info.outcome);
}

/// A time by the clock of the PC on the performance counter.
fn on_counter(unix: f64) -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0., |t| t.as_secs_f64());
    clock_now() + ((unix - now) * SECOND as f64) as i64
}

fn free_space(folder: &Path) -> u64 {
    let mut free = 0;
    let _ = unsafe {
        GetDiskFreeSpaceExW(
            &HSTRING::from(folder.as_os_str()),
            Some(&mut free),
            None,
            None,
        )
    };
    free
}

impl Desk {
    /// Starts to listen when a game starts.
    pub(super) fn begin_auto(&mut self) {
        self.auto = Auto::default();
        let Some(playing) = &self.playing else {
            return;
        };
        self.auto.origin = Some(playing.origin.clone());
        let program = crate::games::path_of(playing.game.process);
        let wanted = &self.settings.auto_clips;
        match playing.origin.key.as_str() {
            // Also without clips, the map and the score are good to know.
            "cs2" => {
                let file = self.arguments.cs2_file.clone();
                let file = file.or_else(|| cs2::file_beside(program.as_deref()?));
                let Some(address) = file.and_then(|file| Address::read(&file)) else {
                    return;
                };
                let post = self.post.clone();
                let give = move |news| post.send(News::Auto(Heard::Cs2(news)));
                self.auto.server = Server::start(&address, clock_now, give).ok();
            }
            "siege" if wanted.on && wanted.siege.on => {
                let beside = program.and_then(|p| Some(p.parent()?.join("MatchReplay")));
                self.watch(beside, true);
            }
            "fortnite" if wanted.on && wanted.fortnite.on => {
                self.watch(places::fortnite_replays(), false);
            }
            _ => {}
        }
    }

    fn watch(&mut self, folder: Option<PathBuf>, siege: bool) {
        let Some(folder) = self.arguments.replays.clone().or(folder) else {
            return;
        };
        let now = SystemTime::now();
        let month = Duration::from_secs(30 * 86_400);
        let expected = places::files(&folder, if siege { "rec" } else { "replay" })
            .first()
            .is_some_and(|f| now.duration_since(f.1).is_ok_and(|age| age < month));
        self.auto.replays = Some(Replays {
            siege,
            folder,
            since: now - Duration::from_secs(5),
            read: HashSet::new(),
            sizes: HashMap::new(),
            failed: HashMap::new(),
            reading: false,
            looked: Instant::now(),
            expected,
            ended: None,
            room: (free_space(&self.library) / 3).min(40 << 30),
        });
    }

    /// Which moments the user wants. `None` when automatic clips are off for this game.
    fn rules(&self) -> Option<Rules> {
        let all = &self.settings.auto_clips;
        if !all.on {
            return None;
        }
        let current = self.auto.current.as_ref();
        match self.auto.origin.as_ref()?.key.as_str() {
            "cs2" => {
                let deathmatch = current.is_some_and(|c| c.deathmatch);
                (all.cs2.on && (all.cs2.deathmatch || !deathmatch))
                    .then(|| Rules::cs2(all, current.is_none_or(|c| c.rounds)))
            }
            "siege" => all.siege.on.then(|| Rules::siege(all)),
            "fortnite" => all.fortnite.on.then(|| Rules::fortnite(all)),
            _ => all.loud_moments.then(|| Rules::other(all)),
        }
    }

    pub(super) fn wants_loud(&self) -> bool {
        let all = &self.settings.auto_clips;
        let other =
            |p: &super::Playing| !matches!(p.origin.key.as_str(), "cs2" | "siege" | "fortnite");
        let game = self
            .playing
            .as_ref()
            .filter(|playing| !playing.is_desktop());
        all.on && all.loud_moments && game.is_some_and(other)
    }

    pub(super) fn hear_auto(&mut self, heard: Heard) {
        match heard {
            Heard::Cs2(news) => {
                self.auto.heard = true;
                news.into_iter().for_each(|n| self.hear_cs2(n));
            }
            Heard::Loud(time) => {
                let what = detect::What::Loud;
                self.happened(Happening { time, what });
            }
            Heard::Replay(file, replay) => {
                if let Some(replays) = &mut self.auto.replays {
                    replays.reading = false;
                    if replay.is_some() {
                        replays.read.insert(file);
                    } else {
                        let size = replays.sizes.get(&file).copied().unwrap_or(0);
                        replays.failed.insert(file, size);
                    }
                }
                if let Some(replay) = replay {
                    self.hear_replay(&replay);
                }
            }
        }
    }

    fn hear_cs2(&mut self, news: cs2::News) {
        match news {
            cs2::News::Begins { rounds, deathmatch } => {
                self.decide();
                // While it is still clear which match the recording is from.
                self.split_recording();
                self.close_match();
                self.auto.count += 1;
                let Some(origin) = &self.auto.origin else {
                    return;
                };
                self.auto.current = Some(Current {
                    id: format!("{}-{}", origin.id, self.auto.count),
                    started: unix_time(),
                    info: MatchInfo::default(),
                    rounds,
                    deathmatch,
                });
                self.auto.in_match = Some(true);
            }
            cs2::News::Match(info) => {
                let Some(current) = &mut self.auto.current else {
                    return;
                };
                let ended = info.outcome.is_some() && current.info.outcome != info.outcome;
                current.info = info;
                if ended {
                    self.tell_outcome();
                }
            }
            cs2::News::Happened(happening) => self.happened(happening),
            cs2::News::RoundOver => self.auto.over = Some(clock_now()),
            cs2::News::RoundBegins => self.decide(),
            cs2::News::Quiet => {}
            cs2::News::Left => {
                self.decide();
                self.split_recording();
                self.close_match();
                self.auto.in_match = Some(false);
            }
        }
    }

    /// Takes in something that has just happened.
    fn happened(&mut self, happening: Happening) {
        let word = highlights(
            std::slice::from_ref(&happening),
            &Rules {
                kills: 1,
                deaths: true,
                knocks: true,
                mvp: true,
                wins: true,
                ..Rules::other(&self.settings.auto_clips)
            },
        );
        let word = word.into_iter().next().map(|h| h.title);
        if let Some((playing, word)) = self.playing.as_mut().zip(word) {
            playing.mark(happening.time, word);
        }
        let Some(rules) = self.rules() else {
            return;
        };
        if let Some((store, _)) = self.running()
            && !self
                .auto
                .holds
                .iter()
                .any(|h| Arc::ptr_eq(&h.store, &store))
        {
            let hold = Hold::new(store, happening.time - rules.before);
            self.auto.holds.push(hold);
        }
        self.auto.open.push(happening);
        // Whoever wants it sees right away that there will be a clip.
        if !self.settings.overlay.quiet_in_rounds
            && rules.rounds
            && let Some(clip) = highlights(&self.auto.open, &rules).pop()
            && clip.title != self.auto.told
        {
            self.auto.told.clone_from(&clip.title);
            self.show(&Look {
                symbol: "\u{e73e}",
                title: clip.title,
                text: "Saved when the round is over".into(),
                color: YELLOW,
            });
        }
    }

    /// Runs once a second.
    pub(super) fn auto_tick(&mut self) {
        let now = clock_now();
        let last = self.auto.open.iter().map(|h| h.time).max();
        if let Some((last, rules)) = last.zip(self.rules()) {
            let ready = if rules.rounds {
                self.auto.over.is_some_and(|over| now > over + AFTERWARDS)
            } else {
                now > last + rules.join + SECOND / 2
            };
            if ready {
                self.decide();
            }
        }
        self.make_due(now);
        self.look_for_replays();
    }

    /// Nothing more can happen in this round, so it is clear which clips there are.
    fn decide(&mut self) {
        self.auto.over = None;
        // Games with replays tell everything at once, and their footage waits for that.
        if self.auto.replays.is_some() {
            return;
        }
        let open = std::mem::take(&mut self.auto.open);
        let holds = std::mem::take(&mut self.auto.holds);
        let round = self.auto.current.as_ref().and_then(|c| c.info.round);
        if let Some(rules) = self.rules().filter(|_| !open.is_empty()) {
            for clip in highlights(&open, &rules) {
                if let Some(store) = store_with(holds.iter().map(|h| &h.store), &clip) {
                    let hold = Hold::new(store, clip.from);
                    self.auto.due.push((clip, hold, round));
                }
            }
        }
        // Only now, so that nothing between is thrown away.
        drop(holds);
        self.make_due(clock_now());
    }

    fn make_due(&mut self, now: i64) {
        let (ready, later) = std::mem::take(&mut self.auto.due)
            .into_iter()
            .partition::<Vec<_>, _>(|(clip, ..)| now > clip.to + SECOND / 5);
        self.auto.due = later;
        let told = std::mem::take(&mut self.auto.told);
        let mut titles = Vec::new();
        for (clip, hold, round) in ready {
            if self.make(&clip, &hold.store, round, &[]) {
                titles.push(clip.title);
            }
        }
        if titles.is_empty() {
            self.auto.told = told;
        } else if told.is_empty() {
            self.tell_clips(&titles);
        }
    }

    fn tell_clips(&mut self, titles: &[String]) {
        let name = self.auto.origin.as_ref().map_or("", |o| o.name.as_str());
        let look = match titles {
            [] => return,
            [title] => Look {
                symbol: "\u{e73e}",
                title: title.clone(),
                text: format!("Saved from {name}"),
                color: YELLOW,
            },
            all => Look {
                symbol: "\u{e73e}",
                title: format!("{} clips saved", all.len()),
                text: all.join(", "),
                color: YELLOW,
            },
        };
        self.show(&look);
    }

    /// Saves a clip. `false` if there is nothing to save, or if someone has saved it already.
    fn make(
        &mut self,
        clip: &Highlight,
        store: &Arc<Mutex<Store>>,
        round: Option<u32>,
        timer: &[(u32, i64)],
    ) -> bool {
        let (from, to, fps) = {
            let files = lock(store);
            let fps = u64::from(files.info.fps.max(1));
            let from = files.picture_at(clip.from).max(files.oldest());
            (from, files.picture_at(clip.to).min(files.newest), fps)
        };
        if to <= from + fps * 2 || self.improve(clip) {
            return false;
        }
        let mut info = ClipInfo {
            kind: Kind::Auto,
            title: clip.title.clone(),
            weapon: clip.weapon.clone(),
            detail: round.map(|n| format!("round {n}")),
            ..Default::default()
        };
        let place = self.auto.current.as_ref().and_then(|c| c.info.place);
        if let Some((place, all)) = place.filter(|_| clip.marks.iter().any(|m| m.1 == "Victory")) {
            info.detail = Some(format!("{} of {all}", ordinal(place)));
        }
        // The last kill is the best picture.
        let best = clip.marks.iter().rfind(|m| m.1 != "Death").map(|m| m.0);
        let poster = best.map_or(0, |time| (time - clip.from) / 10_000);
        self.keep(
            store.clone(),
            (from, to),
            info,
            clip.marks.clone(),
            poster.max(0) as u32,
            timer.to_vec(),
        );
        true
    }

    /// Someone who presses the key for the same moment should not find it twice.
    fn improve(&mut self, clip: &Highlight) -> bool {
        let Some((first, last)) = clip.marks.first().zip(clip.marks.last()) else {
            return false;
        };
        let covers =
            |m: &&Made| m.by_hand && m.from <= first.0 - SECOND && m.to >= last.0 + SECOND / 2;
        let Some(id) = self.made.iter().rfind(covers).map(|m| m.id) else {
            return false;
        };
        let (title, weapon) = (clip.title.clone(), clip.weapon.clone());
        self.change(&[id], move |info| {
            info.title.clone_from(&title);
            info.weapon.clone_from(&weapon);
        });
        true
    }

    /// The match is over, and what comes next does not belong to it.
    fn close_match(&mut self) {
        self.tell_outcome();
        self.auto.current = None;
    }

    /// Clips get to know how their match ended.
    fn tell_outcome(&mut self) {
        let Some(current) = &self.auto.current else {
            return;
        };
        let info = current.info.clone();
        let clips: Vec<u64> = self
            .made
            .iter()
            .filter(|m| m.session == current.id)
            .map(|m| m.id)
            .collect();
        self.change(&clips, |clip| describe(&info, clip));
    }

    /// Changes what is known about clips, whether they are files already or not.
    fn change(&mut self, clips: &[u64], act: impl Fn(&mut ClipInfo)) {
        for waiting in self.waiting.iter_mut().filter(|w| clips.contains(&w.id)) {
            act(&mut waiting.order.info);
        }
        let done: Vec<PathBuf> = self
            .made
            .iter()
            .filter(|m| m.done && clips.contains(&m.id))
            .map(|m| self.library.join(&m.file))
            .collect();
        for video in done {
            let Some(before) = ClipInfo::load(&video) else {
                continue;
            };
            let mut info = before.clone();
            act(&mut info);
            if info != before && info.save(&video).is_ok() {
                self.broadcast(&Event::Saved(Box::new(info)));
            }
        }
    }

    /// The game was closed. Replays may still come.
    pub(super) fn end_auto(&mut self) {
        self.decide();
        // What is still being played ends here.
        self.make_due(i64::MAX);
        self.auto.server = None;
        let waits = match &mut self.auto.replays {
            Some(replays) => {
                replays.ended = Some(Instant::now());
                !self.auto.holds.is_empty() || replays.reading
            }
            None => false,
        };
        if !waits {
            self.close_match();
            self.auto = Auto::default();
        }
    }

    // ------------------------------------------------------------ replays

    fn look_for_replays(&mut self) {
        let running = self.running().map(|r| r.0);
        let Some(replays) = &mut self.auto.replays else {
            return;
        };
        if replays.looked.elapsed() < LOOK {
            return;
        }
        replays.looked = Instant::now();
        let end = if replays.siege { "rec" } else { "replay" };
        let mut found = places::files(&replays.folder, end);
        found.retain(|(file, written)| *written >= replays.since && !replays.read.contains(file));
        // Everything is kept until it is clear what of it is needed. In Fortnite, the file is
        // there from the start of a match, and in Siege only after a round.
        if let Some(store) = running
            && !self
                .auto
                .holds
                .iter()
                .any(|h| Arc::ptr_eq(&h.store, &store))
            && (replays.siege || !found.is_empty())
        {
            self.auto
                .holds
                .push(Hold::new(store, clock_now() - 40 * SECOND));
        }
        let room = if replays.expected || !found.is_empty() {
            replays.expected |= !found.is_empty();
            replays.room
        } else {
            // Perhaps replays are off in the game.
            replays.room.min(3 << 30)
        };
        for hold in &self.auto.holds {
            lock(&hold.store).limit(hold.pin, room);
        }
        // One that did not grow since the last look and is not open in the game any more.
        found.reverse();
        let finished = found.iter().map(|f| &f.0).find(|file| {
            let size = std::fs::metadata(file).map_or(0, |m| m.len());
            let before = replays.sizes.insert((*file).clone(), size);
            before == Some(size)
                && size > 0
                && replays.failed.get(*file) != Some(&size)
                && is_closed(file)
        });
        if let Some(file) = finished.filter(|_| !replays.reading) {
            replays.reading = true;
            let (file, siege, post) = (file.clone(), replays.siege, self.post.clone());
            let _ = std::thread::Builder::new()
                .stack_size(256 * 1024)
                .spawn(move || {
                    let replay = read_apart(&file, siege).map(Box::new);
                    post.send(News::Auto(Heard::Replay(file, replay)));
                });
        }
        let late = |replays: &Replays| replays.ended.is_some_and(|t| t.elapsed() > LAST);
        if !replays.reading && (late(replays) || replays.ended.is_some() && found.is_empty()) {
            self.close_match();
            self.auto = Auto::default();
        }
    }

    fn hear_replay(&mut self, replay: &Replay) {
        let Some(origin) = self.auto.origin.clone() else {
            return;
        };
        let siege = self.auto.replays.as_ref().is_some_and(|r| r.siege);
        let short: String = replay
            .id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let id = format!("{}-{}", origin.id, &short[short.len().saturating_sub(24)..]);
        if self.auto.current.as_ref().is_none_or(|c| c.id != id) {
            self.close_match();
            self.auto.current = Some(Current {
                id: id.clone(),
                started: replay.zero as i64,
                info: MatchInfo::default(),
                rounds: siege,
                deathmatch: false,
            });
        }
        if let Some(current) = &mut self.auto.current {
            current.info = replay.info.clone();
            // Nobody knows which round was the last, but the match cannot be over before this.
            if let Some((own, other)) = replay.info.score.filter(|s| s.0.max(s.1) >= 3) {
                current.info.outcome = match own.cmp(&other) {
                    std::cmp::Ordering::Greater => Some(link::Outcome::Won),
                    std::cmp::Ordering::Less => Some(link::Outcome::Lost),
                    std::cmp::Ordering::Equal => None,
                };
            }
        }
        let zero = on_counter(replay.zero);
        let at = |seconds: f64| zero + (seconds * SECOND as f64) as i64;
        let happened: Vec<Happening> = replay
            .happened
            .iter()
            .map(|(time, what)| Happening {
                time: at(*time),
                what: what.clone(),
            })
            .collect();
        let begun = at(replay.timer.first().map_or(0., |t| t.1));
        self.adopt(&id, (begun, at(replay.length)), siege);
        let timer: Vec<(u32, i64)> = replay.timer.iter().map(|t| (t.0, at(t.1))).collect();
        let mut titles = Vec::new();
        if let Some(rules) = self.rules() {
            for clip in highlights(&happened, &rules) {
                let store = store_with(self.auto.holds.iter().map(|h| &h.store), &clip);
                if store.is_some_and(|store| self.make(&clip, &store, replay.info.round, &timer)) {
                    titles.push(clip.title);
                }
            }
        }
        self.tell_clips(&titles);
        // What was played before the end of this is not needed any longer.
        let end = at(replay.length);
        for hold in &mut self.auto.holds {
            let mut files = lock(&hold.store);
            let from = files.picture_at(end);
            let new = files.pin(from, u64::MAX);
            files.unpin(std::mem::replace(&mut hold.pin, new));
        }
        // If the game is closed, the next look finds out whether there is more.
    }

    /// Clips that were saved by hand during a match belong to it.
    fn adopt(&mut self, id: &str, (from, to): (i64, i64), siege: bool) {
        let Some(current) = &self.auto.current else {
            return;
        };
        let slack = if siege { 30 * SECOND } else { 5 * SECOND };
        for made in &mut self.made {
            let inside = made.from >= from - slack && made.to <= to + slack;
            if !inside || made.done || made.session == id {
                continue;
            }
            if let Some(waiting) = self.waiting.iter_mut().find(|w| w.id == made.id) {
                id.clone_into(&mut made.session);
                let info = &mut waiting.order.info;
                id.clone_into(&mut info.session);
                info.session_started = current.started;
                describe(&current.info, info);
            }
        }
    }

    /// Whole matches get a file each.
    fn split_recording(&mut self) {
        let recording = self.playing.as_ref().and_then(|p| p.recording.as_ref());
        if self.settings.recording.whole_matches
            && let Some(since) = recording.map(|r| r.3)
        {
            // Something this short was only the menu.
            if since.elapsed() < Duration::from_secs(60) {
                self.forget_recording();
            } else {
                self.stop_recording();
            }
        }
    }
}

/// The files with the most important moment of a clip.
fn store_with<'a>(
    mut all: impl Iterator<Item = &'a Arc<Mutex<Store>>>,
    clip: &Highlight,
) -> Option<Arc<Mutex<Store>>> {
    let time = clip.marks.last().map_or(clip.from, |m| m.0);
    all.find(|store| {
        let files = lock(store);
        time >= files.info.start
            && files.picture_at(time) <= files.newest + u64::from(files.info.fps)
    })
    .cloned()
}

fn is_closed(file: &Path) -> bool {
    std::fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(file)
        .is_ok()
}

/// Has a child process read a replay, because unpacking one takes a lot of memory.
fn read_apart(file: &Path, siege: bool) -> Option<Replay> {
    let done = Command::new(std::env::current_exe().ok()?)
        .args(["--read", if siege { "siege" } else { "fortnite" }])
        .arg(file)
        .creation_flags(IDLE_PRIORITY_CLASS.0 | CREATE_NO_WINDOW.0)
        .output()
        .ok()?;
    serde_json::from_slice(&done.stdout).ok()
}

/// Reads a replay for another process, which gets it as text.
pub fn read_replay(kind: &str, file: &Path) -> Option<String> {
    let replay = match kind {
        "siege" => detect::siege::read(file),
        _ => detect::fortnite::read(file),
    }?;
    serde_json::to_string(&replay).ok()
}

/// Pictures before and after a clip that are needed to find its exact place.
pub(super) fn reach(fps: u32) -> u64 {
    REACH as u64 * u64::from(fps)
}

fn ordinal(n: u32) -> String {
    let end = match (n % 10, n % 100) {
        (1, r) if r != 11 => "st",
        (2, r) if r != 12 => "nd",
        (3, r) if r != 13 => "rd",
        _ => "th",
    };
    format!("{n}{end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_places() {
        let all = [1, 2, 3, 4, 11, 12, 13, 21, 22, 101, 111].map(ordinal);
        let wanted = [
            "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "101st", "111th",
        ];
        assert_eq!(all, wanted);
    }

    #[test]
    fn puts_times_on_the_counter() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let off = on_counter(now.as_secs_f64() - 10.) - (clock_now() - 10 * SECOND);
        assert!(off.abs() < SECOND / 10);
    }
}
