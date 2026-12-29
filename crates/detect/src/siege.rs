//! Reads the match replays of Rainbow Six Siege. The game writes one file per round into the
//! folder "MatchReplay". The format is not documented. What is known about it comes from the
//! r6-dissect project, see NOTICES.

use crate::{MatchInfo, Replay, What, places};
use ruzstd::decoding::StreamingDecoder;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

/// Versions of the game in which something about the files changed.
const Y8S1: u64 = 7_408_213;
const Y9S1: u64 = 8_111_697;
const Y9S1_3: u64 = 8_211_379;
const Y9S4: u64 = 8_673_114;

const FRAME: &[u8] = &[0x28, 0xb5, 0x2f, 0xfd];
/// What stands in front of the values that are read.
const TIMER: &[u8] = &[0x1f, 0x07, 0xef, 0xc9];
const CLOCK: &[u8] = &[0x18, 0x37, 0x46, 0x6c];
const FEED: &[u8] = &[0x59, 0x34, 0xe5, 0x8b, 0x04];
const FEED_OLD: &[u8] = &[0x00, 0x00, 0x00, 0x22, 0xe3, 0x09, 0x00, 0x79];
const KILL: &[u8] = &[0x22, 0xd9, 0x13, 0x3c, 0xba];
/// More than any entry needs.
const ENTRY: usize = 4096;
/// The longest time that players have to prepare, in seconds.
const PREPARING: f64 = 60.;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Player {
    pub id: String,
    pub name: String,
    pub team: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Head {
    values: HashMap<String, String>,
    pub players: Vec<Player>,
}

impl Head {
    fn number(&self, key: &str) -> u64 {
        self.values
            .get(key)
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    }
}

/// One line of the list of kills in the corner of the screen.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Kill {
    /// Seconds since the round began, without the time to prepare.
    pub time: f64,
    /// Empty when nobody was it.
    pub by: String,
    pub target: String,
    pub headshot: bool,
}

/// Reads the bytes of a file from front to back.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (now, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(now)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    /// A number with its size in front.
    fn number(&mut self) -> Option<u32> {
        self.byte()?;
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn text(&mut self) -> Option<String> {
        let length = self.byte()?;
        Some(String::from_utf8_lossy(self.take(usize::from(length))?).into_owned())
    }

    /// Goes to right after the next place with these bytes.
    fn seek(&mut self, wanted: &[u8]) -> Option<()> {
        let at = self.0.windows(wanted.len()).position(|w| w == wanted)?;
        self.take(at + wanted.len()).map(drop)
    }
}

/// Reads the list of names and values at the start.
fn read_head(bytes: &mut Bytes) -> Option<Head> {
    if bytes.take(7)? != b"dissect" {
        return None;
    }
    let (mut zeros, mut runs) = (0, 0);
    while runs < 2 {
        if bytes.byte()? == 0 {
            zeros += 1;
            if zeros == 7 {
                (zeros, runs) = (0, runs + 1);
            }
        } else {
            zeros = 0;
        }
    }
    let mut text = || {
        let length = bytes.byte()?;
        if bytes.take(7)?.iter().any(|b| *b != 0) {
            return None;
        }
        Some(String::from_utf8_lossy(bytes.take(usize::from(length))?).into_owned())
    };
    let mut head = Head::default();
    let mut player: Option<Player> = None;
    while !head.values.contains_key("teamscore1") {
        let (key, value) = (text()?, text()?);
        if key == "playerid" || key == "playlistcategory" || key == "id" {
            head.players.extend(player.take());
        }
        match (key.as_str(), &mut player) {
            ("playerid", _) => {
                player = Some(Player {
                    id: value,
                    ..Player::default()
                });
            }
            ("playername", Some(player)) => player.name = value,
            ("team", Some(player)) => player.team = value.parse().unwrap_or(0),
            _ => drop(head.values.insert(key, value)),
        }
    }
    Some(head)
}

/// Seconds that have passed, from a timer that counts down and starts again with every phase.
#[derive(Default)]
struct Clock {
    /// What it showed last, and what it showed when this phase began.
    shown: Option<f64>,
    begun: f64,
    /// Time that had passed when this phase began.
    before: f64,
    preparing: bool,
}

impl Clock {
    fn show(&mut self, now: f64) {
        match self.shown {
            // At the end of a round it falls to zero.
            Some(last) if now == 0. && last > 1.5 => return,
            Some(last) if (last - now).abs() <= 1.5 || (0. ..3.).contains(&(last - now)) => {}
            None if now == 0. => return,
            before => {
                self.before = if self.preparing || before.is_none() {
                    0.
                } else {
                    self.passed()
                };
                self.preparing = before.is_none() && now <= PREPARING;
                self.begun = now;
            }
        }
        self.shown = Some(now);
    }

    /// Below zero while the players prepare.
    fn passed(&self) -> f64 {
        let shown = self.shown.unwrap_or(0.);
        if self.preparing {
            -shown
        } else {
            self.before + self.begun - shown
        }
    }
}

/// Collects what is needed from the unpacked data.
#[derive(Default)]
pub(crate) struct Scan {
    version: u64,
    /// Whole seconds, as on the screen.
    seconds: Clock,
    /// The same in thousandths, which not all files have.
    exact: Clock,
    second: u32,
    pub kills: Vec<Kill>,
    pub timer: Vec<(u32, f64)>,
}

impl Scan {
    pub fn new(version: u64) -> Self {
        Self {
            version,
            ..Self::default()
        }
    }

    fn passed(&self) -> f64 {
        if self.exact.shown.is_some() {
            self.exact.passed()
        } else {
            self.seconds.passed()
        }
    }

    /// Looks through data up to `end`. What comes after belongs to entries that began before.
    pub fn look(&mut self, data: &[u8], end: usize) {
        for at in 0..end.min(data.len()) {
            let here = &data[at..];
            let after = |start: &[u8]| {
                let end = here.len().min(start.len() + ENTRY);
                Bytes(&here[start.len()..end])
            };
            match here[0] {
                0x1f if here.starts_with(TIMER) => {
                    if let Some(now) = after(TIMER).number().filter(|n| *n < 1000) {
                        self.second = now;
                        self.seconds.show(f64::from(now));
                        let passed = self.passed();
                        if self.timer.last().is_none_or(|t| t.0 != now) {
                            self.timer.push((now, passed));
                        }
                    }
                }
                0x18 if here.starts_with(CLOCK) => {
                    let mut value = after(CLOCK);
                    let long = value.0.first() == Some(&4);
                    let now = value.number().filter(|_| long);
                    // Other things have such a value, too. The right one agrees with the seconds.
                    if let Some(now) = now.map(|n| f64::from(n) / 1000.)
                        && self.seconds.shown.is_some()
                        && (now - f64::from(self.second)).abs() <= 1.5
                    {
                        self.exact.show(now);
                    }
                }
                0x59 if here.starts_with(FEED) => {
                    let _ = self.feed(after(FEED));
                }
                _ => {}
            }
        }
    }

    fn feed(&mut self, mut entry: Bytes) -> Option<()> {
        if self.version >= Y9S1_3 {
            entry.take(38)?;
        } else if self.version >= Y9S1 {
            entry.take(9)?;
            if entry.byte()? != 4 {
                return None;
            }
            entry.take(24)?;
        } else {
            entry.take(1)?;
            entry.seek(FEED_OLD)?;
        }
        if entry.byte()? != 0 || entry.take(5)? != KILL {
            return None;
        }
        let by = entry.text()?;
        entry.take(15)?;
        let target = entry.text()?;
        let headshot = !by.is_empty() && {
            entry.take(56)?;
            entry.byte()? == 1
        };
        // The game repeats entries. Nobody dies twice in a round.
        if !target.is_empty() && self.kills.iter().all(|k| k.target != target) {
            self.kills.push(Kill {
                time: self.passed(),
                by,
                target,
                headshot,
            });
        }
        Some(())
    }
}

/// Unpacks all pieces after each other and looks through them.
fn unpack(mut packed: &[u8], mut each: impl FnMut(&[u8], usize)) {
    let mut held: Vec<u8> = Vec::new();
    while let Some(at) = packed.windows(4).position(|w| w == FRAME) {
        packed = &packed[at..];
        let mut rest = packed;
        let mut piece = [0u8; 64 * 1024];
        let mut worked = false;
        if let Ok(mut decoder) = StreamingDecoder::new(&mut rest) {
            while let Ok(count) = decoder.read(&mut piece) {
                if count == 0 {
                    worked = true;
                    break;
                }
                held.extend_from_slice(&piece[..count]);
                if held.len() > 4 << 20 {
                    let end = held.len() - ENTRY;
                    each(&held, end);
                    held.drain(..end);
                }
            }
        }
        packed = if worked && rest.len() < packed.len() {
            rest
        } else {
            &packed[4..]
        };
    }
    each(&held, held.len());
}

pub(crate) fn read_all(file: &[u8]) -> Option<(Head, Scan)> {
    let (head, scan);
    if file.starts_with(b"dissect") {
        let mut bytes = Bytes(file);
        head = read_head(&mut bytes)?;
        let mut new = Scan::new(head.number("code"));
        unpack(bytes.0, |data, end| new.look(data, end));
        scan = new;
    } else {
        // Older files are packed as a whole.
        let mut found: Option<(Head, Scan)> = None;
        unpack(file, |data, end| {
            if found.is_none()
                && let Some(head) = read_head(&mut Bytes(data))
            {
                let scan = Scan::new(head.number("code"));
                found = Some((head, scan));
            }
            if let Some((_, scan)) = &mut found {
                scan.look(data, end);
            }
        });
        (head, scan) = found?;
    }
    (scan.version >= Y8S1).then_some((head, scan))
}

/// Reads one round. `None` if this is not a replay that can be understood.
pub fn read(path: &Path) -> Option<Replay> {
    let written = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    let (head, scan) = read_all(&std::fs::read(path).ok()?)?;
    let begun = places::when(head.values.get("datetime")?, written)?;
    let own = head.values.get("recordingplayerid");
    let me = head.players.iter().find(|p| Some(&p.id) == own);
    let team = me.map(|p| p.team.min(1));
    let team_of = |name: &str| head.players.iter().find(|p| p.name == name).map(|p| p.team);
    let mut happened = Vec::new();
    for kill in scan.kills.iter().filter(|_| me.is_some()) {
        let me = me.map_or("", |p| p.name.as_str());
        if kill.target == me {
            happened.push((kill.time, What::Death));
        } else if kill.by == me && team_of(&kill.target) != team {
            let what = What::Kill {
                headshot: kill.headshot,
                weapon: None,
            };
            happened.push((kill.time, what));
        }
    }
    let score = |team: usize| head.number(&format!("teamscore{team}")) as u32;
    let first = scan.timer.first().map_or(-45., |t| t.1);
    Some(Replay {
        id: head
            .values
            .get("id")
            .cloned()
            .filter(|id| !id.is_empty())
            .or_else(|| Some(path.parent()?.file_name()?.to_string_lossy().into_owned()))?,
        info: MatchInfo {
            map: map(head.number("worldid")).map(str::to_owned),
            // In older files, this is the score before the round.
            score: team
                .filter(|_| scan.version >= Y9S4)
                .map(|t| (score(t), score(1 - t))),
            outcome: None,
            round: Some(head.number("roundnumber") as u32 + 1),
            place: None,
        },
        zero: begun - first,
        happened,
        length: scan.timer.last().map_or(0., |t| t.1),
        timer: scan.timer,
    })
}

/// Maps that were rebuilt have another number each time.
fn map(id: u64) -> Option<&'static str> {
    Some(match id {
        837_214_085 | 407_193_663_917 => "Clubhouse",
        1_378_191_338 | 413_845_419_788 => "Kafe Dostoyevsky",
        1_460_220_617 => "Kanal",
        1_767_965_020 => "Yacht",
        2_609_218_856 => "Presidential Plane",
        2_609_221_242 | 379_218_689_149 | 418_126_004_176 => "Consulate",
        2_697_268_122 => "Bartlett University",
        42_090_092_951 | 436_375_283_234 => "Coastline",
        53_627_213_396 | 423_767_322_185 => "Tower",
        88_107_330_328 | 409_325_881_472 => "Villa",
        126_196_841_359 | 398_899_676_157 => "Fortress",
        127_951_053_400 => "Hereford Base",
        199_824_623_654 => "Theme Park",
        231_702_797_556 => "Oregon",
        237_873_412_352 => "House",
        259_816_839_773 | 407_558_616_688 => "Chalet",
        276_279_025_182 => "Skyscraper",
        305_979_357_167 | 407_987_100_456 => "Border",
        329_867_321_446 => "Favela",
        355_496_559_878 | 413_779_563_590 => "Bank",
        362_605_108_559 => "Outback",
        365_284_490_964 => "Emerald Plains",
        270_063_334_510 | 405_306_299_908 => "Stadium",
        378_595_635_123 | 418_119_057_546 => "Nighthaven Labs",
        388_073_319_671 | 417_890_697_769 => "Lair",
        419_965_653_950 => "Calypso Casino",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruzstd::encoding::{CompressionLevel, compress_to_vec};

    fn pair(out: &mut Vec<u8>, key: &str, value: &str) {
        for text in [key, value] {
            out.push(text.len() as u8);
            out.extend([0; 7]);
            out.extend(text.bytes());
        }
    }

    fn timer(out: &mut Vec<u8>, second: u32, exact: Option<u32>) {
        out.extend(TIMER);
        out.push(4);
        out.extend(second.to_le_bytes());
        if let Some(exact) = exact {
            out.extend(CLOCK);
            out.push(4);
            out.extend(exact.to_le_bytes());
        }
    }

    fn kill(out: &mut Vec<u8>, by: &str, target: &str, headshot: bool) {
        out.extend(FEED);
        out.extend([7; 38]);
        out.push(0);
        out.extend(KILL);
        out.push(by.len() as u8);
        out.extend(by.bytes());
        out.extend([9; 15]);
        out.push(target.len() as u8);
        out.extend(target.bytes());
        out.extend([9; 56]);
        out.push(u8::from(headshot));
    }

    /// A round with invented players.
    fn round() -> Vec<u8> {
        let mut file = b"dissect".to_vec();
        file.extend([1, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0]);
        for (key, value) in [
            ("version", "Y11S3"),
            ("code", "9950954"),
            ("datetime", "2026-10-18-19-55-48"),
            ("worldid", "407193663917"),
            ("recordingplayerid", "11"),
            ("roundnumber", "3"),
        ] {
            pair(&mut file, key, value);
        }
        for (id, name, team) in [
            ("11", "Alpha", "1"),
            ("12", "Beta", "1"),
            ("21", "Gamma", "0"),
        ] {
            pair(&mut file, "playerid", id);
            pair(&mut file, "playername", name);
            pair(&mut file, "team", team);
        }
        for (key, value) in [("id", "match-1"), ("teamscore0", "1"), ("teamscore1", "3")] {
            pair(&mut file, key, value);
        }
        let mut data = Vec::new();
        for second in (1..=45).rev().chain((170..=180).rev()) {
            timer(&mut data, second, Some(second * 1000 - 750));
        }
        kill(&mut data, "Alpha", "Gamma", true);
        // The same once more, and something with the same first bytes that is none.
        kill(&mut data, "Alpha", "Gamma", true);
        data.extend(FEED);
        kill(&mut data, "Alpha", "Beta", false);
        let second = data.split_off(data.len() / 2);
        // Unpacked, entries can lie across two pieces.
        for part in [data, second] {
            file.extend(compress_to_vec(&part[..], CompressionLevel::Fastest));
            file.extend([3, 1, 4]);
        }
        file
    }

    #[test]
    fn reads_an_invented_round() {
        let folder = std::env::temp_dir().join(format!("siege-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("round.rec");
        std::fs::write(&path, round()).unwrap();
        let replay = read(&path).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(replay.id, "match-1");
        assert_eq!(replay.info.map.as_deref(), Some("Clubhouse"));
        assert_eq!(replay.info.score, Some((3, 1)));
        assert_eq!(replay.info.round, Some(4));
        // Only the opponent counts, and only once.
        assert_eq!(replay.happened.len(), 1);
        let (time, what) = &replay.happened[0];
        assert!((time - 10.).abs() < 0.01, "{time}");
        assert!(matches!(what, What::Kill { headshot: true, .. }));
        assert_eq!(replay.timer[0], (45, -45.));
        assert_eq!(replay.timer[45].0, 180);
    }

    #[test]
    fn the_clock_goes_on_after_every_phase() {
        let mut clock = Clock::default();
        let mut passed = |shown: f64| {
            clock.show(shown);
            clock.passed()
        };
        assert_eq!(passed(0.), 0.);
        assert_eq!(passed(45.), -45.);
        assert_eq!(passed(44.), -44.);
        assert_eq!(passed(180.), 0.);
        for shown in (100..180).rev() {
            assert_eq!(passed(f64::from(shown)), 180. - f64::from(shown));
        }
        // The bomb is planted, and there are 45 seconds left.
        assert_eq!(passed(45.), 80.);
        assert_eq!(passed(44.), 81.);
        // The round is over.
        assert_eq!(passed(0.), 81.);
    }

    #[test]
    fn other_files_are_no_replays() {
        assert!(read_all(b"").is_none());
        assert!(read_all(b"dissect").is_none());
        assert!(read_all(&[7; 5000]).is_none());
        assert!(read_all(&compress_to_vec(&[1u8; 900][..], CompressionLevel::Fastest)).is_none());
    }

    /// Compares real replays with what r6-dissect reads from them. Only runs where the files are.
    #[test]
    #[ignore = "needs replays"]
    fn agrees_with_r6_dissect() {
        let folder = std::env::var("SIEGE_REPLAYS").unwrap();
        let mut wrong = 0;
        for (path, _) in places::files(Path::new(&folder), "rec") {
            let begun = std::time::Instant::now();
            let (head, scan) = read_all(&std::fs::read(&path).unwrap()).unwrap();
            let took = begun.elapsed();
            let text = std::fs::read_to_string(path.with_extension("rec.json")).unwrap();
            let json: serde_json::Value = serde_json::from_str(&text).unwrap();
            let known: Vec<(f64, bool, bool)> = json["matchFeedback"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|u| u["type"]["name"] == "Kill")
                .map(|u| {
                    let seconds = u["elapsedSeconds"].as_f64().unwrap_or(-1.);
                    let me = u["username"].as_str().unwrap_or_default();
                    let own = head.players.iter().any(|p| {
                        p.name == me && Some(&p.id) == head.values.get("recordingplayerid")
                    });
                    (seconds, u["headshot"].as_bool().unwrap_or(false), own)
                })
                .collect();
            let kills: Vec<_> = scan.kills.iter().filter(|k| !k.by.is_empty()).collect();
            let same = kills.len() == known.len()
                && kills
                    .iter()
                    .zip(&known)
                    .all(|(a, b)| (a.time - b.0).abs() < 1.6 && a.headshot == b.1);
            wrong += usize::from(!same);
            let replay = read(&path).unwrap();
            println!(
                "{} {same} {took:.1?}: {} kills, {} own, {} times, map {:?}, score {:?}, {:?}",
                path.file_name().unwrap().display(),
                kills.len(),
                replay.happened.len(),
                scan.timer.len(),
                replay.info.map,
                replay.info.score,
                scan.exact.shown,
            );
            if !same {
                let ours: Vec<_> = kills.iter().map(|k| (k.time, k.headshot)).collect();
                println!("  here  {ours:?}\n  there {known:?}");
            }
        }
        assert_eq!(wrong, 0);
    }
}
