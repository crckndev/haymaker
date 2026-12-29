use crate::{Clip, Game, Marker, Match, Outcome, Result, Track, TrackKind};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};

const SCHEMA: &str = "
CREATE TABLE play (
    id       INTEGER PRIMARY KEY,
    game     TEXT NOT NULL,
    map      TEXT,
    outcome  TEXT CHECK (outcome IN ('won', 'lost', 'draw')),
    own      INTEGER,
    other    INTEGER,
    started  INTEGER NOT NULL
) STRICT;
CREATE TABLE clip (
    id        INTEGER PRIMARY KEY,
    play      INTEGER NOT NULL REFERENCES play ON DELETE CASCADE,
    title     TEXT NOT NULL,
    detail    TEXT,
    weapon    TEXT,
    file      TEXT NOT NULL,
    length_ms INTEGER NOT NULL,
    width     INTEGER NOT NULL,
    height    INTEGER NOT NULL,
    favorite  INTEGER NOT NULL DEFAULT 0,
    trim_from INTEGER,
    trim_to   INTEGER,
    trashed   INTEGER
) STRICT;
CREATE INDEX clip_play ON clip (play);
CREATE TABLE marker (
    clip  INTEGER NOT NULL REFERENCES clip ON DELETE CASCADE,
    at_ms INTEGER NOT NULL,
    label TEXT NOT NULL
) STRICT;
CREATE INDEX marker_clip ON marker (clip);
CREATE TABLE track (
    clip   INTEGER NOT NULL REFERENCES clip ON DELETE CASCADE,
    stream INTEGER NOT NULL,
    kind   TEXT NOT NULL,
    name   TEXT NOT NULL,
    muted  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (clip, stream)
) STRICT;
PRAGMA user_version = 1;
";

pub struct NewMatch<'a> {
    pub game: Game,
    pub map: Option<&'a str>,
    pub outcome: Option<Outcome>,
    pub score: Option<(u32, u32)>,
    pub started: i64,
}

pub struct NewClip<'a> {
    pub title: &'a str,
    pub detail: Option<&'a str>,
    pub weapon: Option<&'a str>,
    /// Relative to the library's folder, so the folder can be moved.
    pub file: &'a Path,
    pub length_ms: u32,
    pub size: (u32, u32),
    pub markers: &'a [Marker],
    pub tracks: &'a [Track],
}

pub struct Library {
    db: Connection,
    folder: PathBuf,
}

impl Library {
    /// Opens the library in a folder, and creates it when there is none.
    pub fn open(folder: &Path) -> Result<Self> {
        Self::prepare(Connection::open(folder.join("library.db"))?, folder)
    }

    fn prepare(db: Connection, folder: &Path) -> Result<Self> {
        db.pragma_update(None, "foreign_keys", true)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version == 0 {
            db.execute_batch(&format!("BEGIN; {SCHEMA} COMMIT;"))?;
        }
        Ok(Self {
            db,
            folder: folder.to_owned(),
        })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Everything that is not in the trash, newest match first.
    pub fn matches(&self) -> Result<Vec<Match>> {
        let mut plays = self.db.prepare(
            "SELECT id, game, map, outcome, own, other, started FROM play
             WHERE EXISTS (SELECT 1 FROM clip WHERE play = play.id AND trashed IS NULL)
             ORDER BY started DESC, id DESC",
        )?;
        let rows = plays.query_map([], |row| {
            let outcome: Option<String> = row.get(3)?;
            let score: (Option<u32>, Option<u32>) = (row.get(4)?, row.get(5)?);
            Ok(Match {
                id: row.get(0)?,
                game: Game::from_key(&row.get::<_, String>(1)?),
                map: row.get(2)?,
                outcome: outcome.as_deref().and_then(outcome_from),
                score: score.0.zip(score.1),
                started: row.get(6)?,
                clips: Vec::new(),
            })
        })?;
        let mut matches = rows.collect::<Result<Vec<_>>>()?;
        for found in &mut matches {
            found.clips = self.clips(found.id)?;
        }
        Ok(matches)
    }

    fn clips(&self, play: i64) -> Result<Vec<Clip>> {
        let mut query = self.db.prepare_cached(
            "SELECT id, title, detail, weapon, file, length_ms, width, height, favorite, trim_from, trim_to
             FROM clip WHERE play = ? AND trashed IS NULL ORDER BY id",
        )?;
        let rows = query.query_map([play], |row| {
            let trim: (Option<u32>, Option<u32>) = (row.get(9)?, row.get(10)?);
            Ok(Clip {
                id: row.get(0)?,
                title: row.get(1)?,
                detail: row.get(2)?,
                weapon: row.get(3)?,
                file: self.folder.join(row.get::<_, String>(4)?),
                length_ms: row.get(5)?,
                size: (row.get(6)?, row.get(7)?),
                favorite: row.get(8)?,
                trim: trim.0.zip(trim.1),
                markers: Vec::new(),
                tracks: Vec::new(),
            })
        })?;
        let mut clips = rows.collect::<Result<Vec<_>>>()?;
        for clip in &mut clips {
            let mut query = self
                .db
                .prepare_cached("SELECT at_ms, label FROM marker WHERE clip = ? ORDER BY at_ms")?;
            let markers = query.query_map([clip.id], |row| {
                Ok(Marker {
                    at_ms: row.get(0)?,
                    label: row.get(1)?,
                })
            })?;
            clip.markers = markers.collect::<Result<_>>()?;
            let mut query = self.db.prepare_cached(
                "SELECT kind, name, stream, muted FROM track WHERE clip = ? ORDER BY stream",
            )?;
            let tracks = query.query_map([clip.id], |row| {
                Ok(Track {
                    kind: track_from(&row.get::<_, String>(0)?),
                    name: row.get(1)?,
                    stream: row.get(2)?,
                    muted: row.get(3)?,
                })
            })?;
            clip.tracks = tracks.collect::<Result<_>>()?;
        }
        Ok(clips)
    }

    pub fn add_match(&mut self, new: &NewMatch) -> Result<i64> {
        self.db.execute(
            "INSERT INTO play (game, map, outcome, own, other, started) VALUES (?, ?, ?, ?, ?, ?)",
            params![
                new.game.key(),
                new.map,
                new.outcome.map(outcome_key),
                new.score.map(|s| s.0),
                new.score.map(|s| s.1),
                new.started
            ],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn add_clip(&mut self, play: i64, new: &NewClip) -> Result<i64> {
        let transaction = self.db.transaction()?;
        transaction.execute(
            "INSERT INTO clip (play, title, detail, weapon, file, length_ms, width, height)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                play,
                new.title,
                new.detail,
                new.weapon,
                new.file.to_string_lossy(),
                new.length_ms,
                new.size.0,
                new.size.1
            ],
        )?;
        let id = transaction.last_insert_rowid();
        for marker in new.markers {
            let row = params![id, marker.at_ms, marker.label];
            transaction.execute(
                "INSERT INTO marker (clip, at_ms, label) VALUES (?, ?, ?)",
                row,
            )?;
        }
        for track in new.tracks {
            transaction.execute(
                "INSERT INTO track (clip, stream, kind, name, muted) VALUES (?, ?, ?, ?, ?)",
                params![
                    id,
                    track.stream,
                    track_key(track.kind),
                    track.name,
                    track.muted
                ],
            )?;
        }
        transaction.commit()?;
        Ok(id)
    }

    pub fn set_favorite(&self, clip: i64, favorite: bool) -> Result<()> {
        self.db.execute(
            "UPDATE clip SET favorite = ? WHERE id = ?",
            params![favorite, clip],
        )?;
        Ok(())
    }

    /// Remembers the part to keep. The file itself is not touched.
    pub fn set_trim(&self, clip: i64, trim: Option<(u32, u32)>) -> Result<()> {
        let (from, to) = trim.unzip();
        self.db.execute(
            "UPDATE clip SET trim_from = ?, trim_to = ? WHERE id = ?",
            params![from, to, clip],
        )?;
        Ok(())
    }

    pub fn set_muted(&self, clip: i64, stream: u32, muted: bool) -> Result<()> {
        let row = params![muted, clip, stream];
        self.db.execute(
            "UPDATE track SET muted = ? WHERE clip = ? AND stream = ?",
            row,
        )?;
        Ok(())
    }

    /// Moves a clip to the trash. Its file stays until the trash is emptied.
    pub fn trash(&self, clip: i64, now: i64) -> Result<()> {
        self.db.execute(
            "UPDATE clip SET trashed = ? WHERE id = ?",
            params![now, clip],
        )?;
        Ok(())
    }

    pub fn restore(&self, clip: i64) -> Result<()> {
        self.db
            .execute("UPDATE clip SET trashed = NULL WHERE id = ?", [clip])?;
        Ok(())
    }

    /// The oldest clip that has been in the trash since before `before`, with its file.
    pub fn oldest_trash(&self, before: i64) -> Result<Option<(i64, PathBuf)>> {
        self.db
            .query_row(
                "SELECT id, file FROM clip WHERE trashed < ? ORDER BY trashed LIMIT 1",
                [before],
                |row| Ok((row.get(0)?, self.folder.join(row.get::<_, String>(1)?))),
            )
            .optional()
    }

    /// Forgets a clip for good, once its file is gone.
    pub fn forget(&self, clip: i64) -> Result<()> {
        self.db.execute("DELETE FROM clip WHERE id = ?", [clip])?;
        Ok(())
    }
}

fn outcome_key(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Won => "won",
        Outcome::Lost => "lost",
        Outcome::Draw => "draw",
    }
}

fn outcome_from(key: &str) -> Option<Outcome> {
    [Outcome::Won, Outcome::Lost, Outcome::Draw]
        .into_iter()
        .find(|&o| outcome_key(o) == key)
}

fn track_key(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Mix => "mix",
        TrackKind::Game => "game",
        TrackKind::Voice => "voice",
        TrackKind::Mic => "mic",
    }
}

fn track_from(key: &str) -> TrackKind {
    let kinds = [TrackKind::Mix, TrackKind::Voice, TrackKind::Mic];
    kinds
        .into_iter()
        .find(|&k| track_key(k) == key)
        .unwrap_or(TrackKind::Game)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter;

    fn sample() -> Library {
        let mut library =
            Library::prepare(Connection::open_in_memory().unwrap(), Path::new("clips")).unwrap();
        let mirage = NewMatch {
            game: Game::CounterStrike2,
            map: Some("Mirage"),
            outcome: Some(Outcome::Won),
            score: Some((13, 9)),
            started: 2000,
        };
        let other = NewMatch {
            game: Game::RainbowSixSiege,
            map: Some("Clubhouse"),
            outcome: Some(Outcome::Lost),
            score: Some((3, 4)),
            started: 1000,
        };
        let play = library.add_match(&mirage).unwrap();
        let track = |stream, kind, name: &str| Track {
            kind,
            name: name.into(),
            stream,
            muted: false,
        };
        let clip = |title, weapon, markers| NewClip {
            title,
            detail: Some("round 14"),
            weapon: Some(weapon),
            file: Path::new("a.mp4"),
            length_ms: 42_000,
            size: (1920, 1080),
            markers,
            tracks: &[],
        };
        let kills = [
            Marker {
                at_ms: 9000,
                label: "Headshot".into(),
            },
            Marker {
                at_ms: 4000,
                label: "Kill".into(),
            },
        ];
        let tracks = [
            track(1, TrackKind::Game, "Game"),
            track(2, TrackKind::Voice, "Discord"),
        ];
        library
            .add_clip(
                play,
                &NewClip {
                    tracks: &tracks,
                    ..clip("Ace", "AK-47", &kills)
                },
            )
            .unwrap();
        library
            .add_clip(play, &clip("Knife kill", "Knife", &[]))
            .unwrap();
        let play = library.add_match(&other).unwrap();
        library
            .add_clip(play, &clip("Double kill", "R4-C", &[]))
            .unwrap();
        library
    }

    fn titles(matches: &[Match]) -> Vec<&str> {
        matches
            .iter()
            .flat_map(|m| &m.clips)
            .map(|c| c.title.as_str())
            .collect()
    }

    #[test]
    fn keeps_matches_clips_markers_and_tracks() {
        let matches = sample().matches().unwrap();
        assert_eq!(titles(&matches), ["Ace", "Knife kill", "Double kill"]);
        assert_eq!(matches[0].heading(), "Mirage");
        assert_eq!(matches[0].result().as_deref(), Some("Won 13–9"));
        let ace = &matches[0].clips[0];
        assert_eq!(ace.file, Path::new("clips").join("a.mp4"));
        assert_eq!(
            ace.markers.iter().map(|m| m.at_ms).collect::<Vec<_>>(),
            [4000, 9000]
        );
        assert_eq!(ace.tracks[1].name, "Discord");
        assert_eq!(ace.kept_ms(), 42_000);
    }

    #[test]
    fn finds_clips_by_any_of_their_words() {
        let matches = sample().matches().unwrap();
        let find = |text| titles(&filter(&matches, text)).join(",");
        assert_eq!(find("ace mirage"), "Ace");
        assert_eq!(find("siege"), "Double kill");
        assert_eq!(find("CS2 knife"), "Knife kill");
        assert_eq!(find("ak47"), "Ace");
        assert_eq!(find("headshot"), "Ace");
        assert_eq!(find("won"), "Ace,Knife kill");
        assert_eq!(find("surface"), "");
        assert_eq!(find("  "), "Ace,Knife kill,Double kill");
    }

    #[test]
    fn remembers_changes() {
        let library = sample();
        let id = library.matches().unwrap()[0].clips[0].id;
        library.set_favorite(id, true).unwrap();
        library.set_trim(id, Some((1000, 5000))).unwrap();
        library.set_muted(id, 2, true).unwrap();
        let clip = library.matches().unwrap()[0].clips[0].clone();
        assert!(clip.favorite && clip.tracks[1].muted && !clip.tracks[0].muted);
        assert_eq!(clip.kept_ms(), 4000);
    }

    #[test]
    fn trash_hides_and_restores() {
        let library = sample();
        let id = library.matches().unwrap()[1].clips[0].id;
        library.trash(id, 500).unwrap();
        assert_eq!(
            library.matches().unwrap().len(),
            1,
            "a match without clips is not listed"
        );
        assert_eq!(library.oldest_trash(400).unwrap(), None);
        assert_eq!(library.oldest_trash(600).unwrap().unwrap().0, id);
        library.restore(id).unwrap();
        assert_eq!(library.matches().unwrap().len(), 2);
    }
}
