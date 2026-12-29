//! Reads the replays of Fortnite. They are written while a match runs, and are complete once it
//! is over. The format is not documented. What is known about it comes from the
//! FortniteReplayDecompressor project, see NOTICES.

use crate::{MatchInfo, Replay, What, places};
use link::Outcome;
use std::collections::HashMap;
use std::path::Path;
use windows::Win32::Security::Cryptography::*;

const MAGIC: u32 = 0x1ca2_e27f;
const EVENT: u32 = 3;
/// How long someone can be down before they are out, in seconds.
const DOWN: f64 = 120.;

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

    fn number(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn text(&mut self) -> Option<String> {
        let length = self.number()? as i32;
        let text = if length >= 0 {
            String::from_utf8_lossy(self.take(length as usize)?).into_owned()
        } else {
            let bytes = self.take(length.unsigned_abs() as usize * 2)?;
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b))
                .collect();
            String::from_utf16_lossy(&units)
        };
        Some(text.trim_end_matches('\0').trim_end().to_owned())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Elimination {
    pub time: f64,
    /// Ids of accounts, or a word for players that the game controls.
    pub target: String,
    pub by: String,
    pub gun: u8,
    pub knocked: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Match {
    /// Local time or UTC, in seconds since 1970.
    begun: f64,
    length: f64,
    pub eliminations: Vec<Elimination>,
    /// Eliminations of the own player.
    pub own: Option<u32>,
    /// The place of the own team and when it was clear, and how many players there were.
    pub place: Option<(u32, u32, f64)>,
}

pub(crate) fn read_all(file: &[u8]) -> Option<Match> {
    let mut bytes = Bytes(file);
    if bytes.number()? != MAGIC {
        return None;
    }
    let version = bytes.number()?;
    if version >= 7 {
        let count = bytes.number()?;
        bytes.take(count as usize * 20)?;
    }
    let mut found = Match {
        length: f64::from(bytes.number()?) / 1000.,
        ..Match::default()
    };
    bytes.take(8)?;
    let _name = bytes.text()?;
    // While the match runs, the key is still missing.
    let live = bytes.number()? != 0;
    if version >= 3 {
        let ticks = u64::from_le_bytes(bytes.take(8)?.try_into().ok()?) & 0x3fff_ffff_ffff_ffff;
        // Counted from the year 1.
        found.begun = ticks as f64 / 1e7 - 62_135_596_800.;
    }
    if version >= 2 {
        bytes.take(4)?;
    }
    let mut key = None;
    if version >= 6 {
        let locked = bytes.number()? != 0;
        let length = bytes.number()?;
        let found = bytes.take(length as usize)?;
        key = locked.then_some(found);
    }
    if live {
        return None;
    }
    while let (Some(kind), Some(size)) = (bytes.number(), bytes.number()) {
        let Some(part) = bytes.take(size as usize) else {
            break;
        };
        if kind == EVENT {
            let _ = event(Bytes(part), key, &mut found);
        }
    }
    Some(found)
}

fn event(mut bytes: Bytes, key: Option<&[u8]>, found: &mut Match) -> Option<()> {
    let _id = bytes.text()?;
    let group = bytes.text()?;
    let about = bytes.text()?;
    let time = f64::from(bytes.number()?) / 1000.;
    bytes.number()?;
    let size = bytes.number()?;
    let raw = bytes.take(size as usize)?;
    let wanted = group == "playerElim" || about.starts_with("AthenaMatch");
    let plain = match key {
        _ if !wanted => return None,
        Some(key) => decrypt(key, raw)?,
        None => raw.to_vec(),
    };
    let mut plain = Bytes(&plain);
    match about.as_str() {
        _ if group == "playerElim" => found.eliminations.push(elimination(plain.0, time)?),
        "AthenaMatchStats" => {
            // Something unknown, the accuracy and the assists.
            plain.take(12)?;
            found.own = plain.number();
        }
        "AthenaMatchTeamStats" => {
            plain.take(4)?;
            found.place = Some((plain.number()?, plain.number()?, time));
        }
        _ => {}
    }
    Some(())
}

/// Who did it to whom is at the end. What comes before changes with every season, so the start
/// is found by trying where everything fits.
fn elimination(data: &[u8], time: f64) -> Option<Elimination> {
    let player = |bytes: &mut Bytes| {
        Some(match bytes.byte()? {
            0x03 => "bot".to_owned(),
            0x10 => {
                let name = bytes.text()?;
                format!("bot {name}")
            }
            0x11 => {
                let length = bytes.byte()?;
                if length != 16 {
                    return None;
                }
                bytes.take(16)?.iter().map(|b| format!("{b:02x}")).collect()
            }
            _ => return None,
        })
    };
    let read = |start: usize| {
        let mut bytes = Bytes(&data[start..]);
        let (target, by) = (player(&mut bytes)?, player(&mut bytes)?);
        let gun = bytes.byte()?;
        let knocked = bytes.number().filter(|k| *k <= 1)? == 1;
        bytes.0.is_empty().then_some(Elimination {
            time,
            target,
            by,
            gun,
            knocked,
        })
    };
    (0..data.len()).find_map(read)
}

/// AES with a key of 256 bits, one block at a time.
fn decrypt(key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0u8; data.len()];
    let mut length = 0;
    unsafe {
        let mut algorithm = BCRYPT_ALG_HANDLE::default();
        let opened = BCryptOpenAlgorithmProvider(
            &mut algorithm,
            BCRYPT_AES_ALGORITHM,
            None,
            BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
        );
        if opened.is_err() {
            return None;
        }
        let name: Vec<u8> = windows::core::HSTRING::from("ChainingModeECB")
            .iter()
            .chain(&[0])
            .flat_map(|c| c.to_le_bytes())
            .collect();
        let mut opened = BCRYPT_KEY_HANDLE::default();
        let worked = BCryptSetProperty(algorithm.into(), BCRYPT_CHAINING_MODE, &name, 0).is_ok()
            && BCryptGenerateSymmetricKey(algorithm, &mut opened, None, key, 0).is_ok()
            && BCryptDecrypt(
                opened,
                Some(data),
                None,
                None,
                Some(&mut out),
                &mut length,
                BCRYPT_BLOCK_PADDING,
            )
            .is_ok();
        if !opened.is_invalid() {
            let _ = BCryptDestroyKey(opened);
        }
        let _ = BCryptCloseAlgorithmProvider(algorithm, 0);
        if !worked {
            return None;
        }
    }
    out.truncate(length as usize);
    Some(out)
}

/// Finds the id of the own account in the game's log.
fn id_in(log: &str) -> Option<String> {
    let id = |text: &str| {
        let id: String = text.chars().take(32).collect();
        (id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())).then(|| id.to_lowercase())
    };
    let after = |mark: &str| {
        log.match_indices(mark)
            .find_map(|(at, _)| id(&log[at + mark.len()..]))
    };
    after("-epicuserid=")
        .or_else(|| after("UserId="))
        .or_else(|| after("[MCP:"))
}

/// The own player: the one from the log, or the only one with as many eliminations.
fn own_id(found: &Match, log: Option<&str>) -> Option<String> {
    let all = &found.eliminations;
    let known = log
        .and_then(id_in)
        .filter(|id| all.iter().any(|e| e.by == *id || e.target == *id));
    known.or_else(|| {
        let count = found.own.filter(|n| *n > 0)? as usize;
        let mut done: HashMap<&str, usize> = HashMap::new();
        for (at, e) in all.iter().enumerate().filter(|(_, e)| !e.knocked) {
            // It counts for the one who brought them down, not for the one who finished it.
            let down = all[..at]
                .iter()
                .rfind(|k| k.knocked && k.target == e.target && e.time - k.time < DOWN);
            let by = down.map_or(&e.by, |k| &k.by);
            if !by.starts_with("bot") && *by != e.target {
                *done.entry(by).or_default() += 1;
            }
        }
        let mut fitting = done.iter().filter(|d| *d.1 == count);
        let only = fitting.next()?;
        fitting.next().is_none().then(|| (*only.0).to_owned())
    })
}

/// Reads a match. `None` if this is not a finished replay that can be understood.
pub fn read(path: &Path) -> Option<Replay> {
    let log = places::fortnite_log().and_then(|file| std::fs::read(file).ok());
    let log = log.map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let written = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    let found = read_all(&std::fs::read(path).ok()?)?;
    let me = own_id(&found, log.as_deref());
    Some(Replay {
        id: path.file_stem()?.to_string_lossy().into_owned(),
        info: MatchInfo {
            outcome: found.place.filter(|p| p.0 == 1).map(|_| Outcome::Won),
            place: found.place.map(|p| (p.0, p.1)),
            ..MatchInfo::default()
        },
        zero: places::nearest(found.begun, places::unix(written) - found.length + 5.),
        happened: happened(&found, me.as_deref()),
        timer: Vec::new(),
        length: found.length,
    })
}

fn happened(found: &Match, me: Option<&str>) -> Vec<(f64, What)> {
    let mut all: Vec<(f64, What)> = Vec::new();
    let Some(me) = me else {
        return won(found, all);
    };
    // Those that are down, by the own hand: who, since when, and where in the list.
    let mut down: Vec<(&str, f64, usize)> = Vec::new();
    for e in &found.eliminations {
        if e.by == me && e.target != me {
            let weapon = gun(e.gun).map(str::to_owned);
            if e.knocked {
                down.push((&e.target, e.time, all.len()));
                all.push((e.time, What::Knock { weapon }));
                continue;
            }
            let before = down
                .iter()
                .position(|d| d.0 == e.target && e.time - d.1 < DOWN)
                .map(|n| down.remove(n));
            // The moment that counts is the one with the shot, not the one half a minute later
            // when time has run out.
            if let Some((_, time, place)) = before {
                let weapon = match &all[place].1 {
                    What::Knock { weapon } => weapon.clone(),
                    _ => weapon,
                };
                let headshot = false;
                all[place] = (time, What::Kill { headshot, weapon });
            } else {
                let headshot = false;
                all.push((e.time, What::Kill { headshot, weapon }));
            }
        } else if e.target == me && !e.knocked {
            all.push((e.time, What::Death));
        }
    }
    won(found, all)
}

fn won(found: &Match, mut all: Vec<(f64, What)>) -> Vec<(f64, What)> {
    if let Some((1, _, time)) = found.place {
        // It is over with the last elimination, and written down a little later.
        let last = found.eliminations.last().map_or(time, |e| e.time);
        all.push((if time - last < 30. { last } else { time }, What::Victory));
    }
    all
}

fn gun(kind: u8) -> Option<&'static str> {
    Some(match kind {
        2 => "Pistol",
        3 => "Shotgun",
        4 => "Rifle",
        5 => "SMG",
        6 | 7 => "Sniper",
        8 => "Pickaxe",
        10 => "Grenade",
        12 => "Grenade Launcher",
        13 => "Rocket Launcher",
        14 => "Minigun",
        15 => "Bow",
        16 => "Trap",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: [u8; 16] = [0xab; 16];
    const OTHER: [u8; 16] = [0x12; 16];

    fn text(out: &mut Vec<u8>, text: &str) {
        out.extend((text.len() as u32 + 1).to_le_bytes());
        out.extend(text.bytes());
        out.push(0);
    }

    fn event(group: &str, about: &str, ms: u32, data: &[u8]) -> Vec<u8> {
        let mut inside = Vec::new();
        text(&mut inside, "id");
        text(&mut inside, group);
        text(&mut inside, about);
        inside.extend(ms.to_le_bytes());
        inside.extend(ms.to_le_bytes());
        inside.extend((data.len() as u32).to_le_bytes());
        inside.extend(data);
        let mut out = EVENT.to_le_bytes().to_vec();
        out.extend((inside.len() as u32).to_le_bytes());
        out.extend(inside);
        out
    }

    fn eliminated(ms: u32, target: &[u8; 16], by: &[u8; 16], knocked: bool) -> Vec<u8> {
        let mut data = vec![9, 0, 0, 0, 1];
        data.extend([0x11; 90]);
        for player in [target, by] {
            data.extend([0x11, 16]);
            data.extend(player);
        }
        data.push(3);
        data.extend(u32::from(knocked).to_le_bytes());
        event("playerElim", "versioned", ms, &data)
    }

    /// A match with invented players.
    fn replay(live: bool) -> Vec<u8> {
        let mut out = MAGIC.to_le_bytes().to_vec();
        out.extend(6u32.to_le_bytes());
        out.extend(600_000u32.to_le_bytes());
        out.extend([0; 8]);
        text(&mut out, "Unsaved Replay");
        out.extend(u32::from(live).to_le_bytes());
        out.extend(((62_135_596_800u64 + 1_792_353_348) * 10_000_000).to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(eliminated(100_000, &OTHER, &ME, true));
        out.extend(eliminated(130_000, &OTHER, &ME, false));
        out.extend(eliminated(200_000, &[7; 16], &OTHER, false));
        let own: Vec<u8> = [0u32, 0, 2, 1]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        out.extend(event("AthenaMatchStats", "AthenaMatchStats", 210_000, &own));
        let place: Vec<u8> = [0u32, 1, 98].iter().flat_map(|n| n.to_le_bytes()).collect();
        out.extend(event(
            "AthenaMatchTeamStats",
            "AthenaMatchTeamStats",
            210_000,
            &place,
        ));
        out
    }

    #[test]
    fn reads_an_invented_match() {
        let found = read_all(&replay(false)).unwrap();
        assert_eq!((found.length, found.own), (600., Some(1)));
        assert_eq!(found.eliminations.len(), 3);
        assert_eq!(found.eliminations[0].by, "ab".repeat(16));
        assert_eq!(found.begun, 1_792_353_348.);
        let me = "ab".repeat(16);
        let all = happened(&found, Some(&me));
        // Down and out half a minute later is one thing, at the time of the shot.
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].0, 100.);
        assert!(matches!(&all[0].1, What::Kill { weapon: Some(w), .. } if w == "Shotgun"));
        assert_eq!(all[1], (200., What::Victory));
        assert!(read_all(&replay(true)).is_none(), "still being written");
        assert!(read_all(b"something else").is_none());
    }

    #[test]
    fn finds_the_own_player() {
        let mut found = read_all(&replay(false)).unwrap();
        let me = "ab".repeat(16);
        let log = format!("LogInit: Command Line: -epicapp=Fortnite -epicuserid={me} -x");
        assert_eq!(own_id(&found, Some(&log)), Some(me.clone()));
        // Two players have one elimination each, so without the log it is not clear.
        assert_eq!(own_id(&found, None), None);
        found.eliminations.pop();
        assert_eq!(own_id(&found, None), Some(me));
        found.own = Some(4);
        assert_eq!(own_id(&found, None), None);
    }

    /// Lists what is in real replays. Only runs where the files are.
    #[test]
    #[ignore = "needs replays"]
    fn reads_real_matches() {
        let folder = std::env::var("FORTNITE_REPLAYS").unwrap();
        for (path, _) in places::files(Path::new(&folder), "replay") {
            let begun = std::time::Instant::now();
            let found = read_all(&std::fs::read(&path).unwrap()).unwrap();
            let took = begun.elapsed();
            let me = own_id(&found, None);
            let mut guns = std::collections::BTreeMap::new();
            for e in &found.eliminations {
                *guns.entry(e.gun).or_insert(0) += 1;
            }
            println!(
                "{} {took:.1?}: {:.0} s, {} eliminations, {} knocks, own {:?}, me {}, place {:?}\n  guns {guns:?}\n  {:?}",
                path.file_name().unwrap().display(),
                found.length,
                found.eliminations.iter().filter(|e| !e.knocked).count(),
                found.eliminations.iter().filter(|e| e.knocked).count(),
                found.own,
                me.is_some(),
                found.place,
                happened(&found, me.as_deref()),
            );
            assert!(!found.eliminations.is_empty());
        }
    }
}
