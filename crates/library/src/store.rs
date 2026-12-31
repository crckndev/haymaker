use crate::{
    Album, Clip, Edit, Export, Game, Kind, Marker, Match, Outcome, Result, Track, TrackKind,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// What each version added. A library of any age is brought up to date step by step.
const VERSIONS: [&str; 2] = [FIRST, SECOND];

const FIRST: &str = "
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

const SECOND: &str = "
ALTER TABLE play ADD COLUMN session TEXT;
CREATE UNIQUE INDEX play_session ON play (session);
ALTER TABLE clip ADD COLUMN kind TEXT NOT NULL DEFAULT 'saved';
ALTER TABLE clip ADD COLUMN created INTEGER NOT NULL DEFAULT 0;
ALTER TABLE clip ADD COLUMN fps INTEGER NOT NULL DEFAULT 60;
ALTER TABLE clip ADD COLUMN bytes INTEGER NOT NULL DEFAULT 0;
ALTER TABLE clip ADD COLUMN views INTEGER NOT NULL DEFAULT 0;
UPDATE clip SET created = (SELECT started FROM play WHERE play.id = clip.play);
UPDATE clip SET kind = 'auto' WHERE title NOT LIKE 'Saved with%';
ALTER TABLE track ADD COLUMN volume REAL NOT NULL DEFAULT 1;
CREATE TABLE tag (
    clip INTEGER NOT NULL REFERENCES clip ON DELETE CASCADE,
    name TEXT NOT NULL COLLATE NOCASE,
    PRIMARY KEY (clip, name)
) STRICT;
CREATE TABLE album (
    id      INTEGER PRIMARY KEY,
    name    TEXT NOT NULL,
    created INTEGER NOT NULL
) STRICT;
CREATE TABLE album_clip (
    album INTEGER NOT NULL REFERENCES album ON DELETE CASCADE,
    clip  INTEGER NOT NULL REFERENCES clip ON DELETE CASCADE,
    place INTEGER NOT NULL,
    PRIMARY KEY (album, clip)
) STRICT;
CREATE TABLE edit (
    id        INTEGER PRIMARY KEY,
    name      TEXT NOT NULL,
    created   INTEGER NOT NULL,
    changed   INTEGER NOT NULL,
    length_ms INTEGER NOT NULL,
    width     INTEGER NOT NULL,
    height    INTEGER NOT NULL,
    body      TEXT NOT NULL
) STRICT;
CREATE TABLE export (
    id        INTEGER PRIMARY KEY,
    name      TEXT NOT NULL,
    file      TEXT NOT NULL,
    created   INTEGER NOT NULL,
    length_ms INTEGER NOT NULL,
    bytes     INTEGER NOT NULL
) STRICT;
PRAGMA user_version = 2;
";

pub struct NewMatch<'a> {
    pub game: Game,
    pub map: Option<&'a str>,
    pub outcome: Option<Outcome>,
    pub score: Option<(u32, u32)>,
    pub started: i64,
    /// Clips with the same session belong to the same match.
    pub session: Option<&'a str>,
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
    pub kind: Kind,
    pub created: i64,
    pub fps: u32,
    pub bytes: u64,
}

/// A clip in the trash, and since when.
#[derive(Clone, Debug, PartialEq)]
pub struct Trashed {
    pub clip: Clip,
    pub since: i64,
}

pub struct Library {
    db: Connection,
    folder: PathBuf,
    /// Changes when another program writes into the library.
    version: i64,
}

impl Library {
    /// Opens the library in a folder, and creates it when there is none.
    pub fn open(folder: &Path) -> Result<Self> {
        Self::prepare(Connection::open(folder.join("library.db"))?, folder)
    }

    fn prepare(db: Connection, folder: &Path) -> Result<Self> {
        db.pragma_update(None, "foreign_keys", true)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        // Safe together with the line above, and spares waiting for the drive with every change.
        db.pragma_update(None, "synchronous", "NORMAL")?;
        let version: u32 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        for step in VERSIONS.iter().skip(version as usize) {
            db.execute_batch(&format!("BEGIN; {step} COMMIT;"))?;
        }
        let mut library = Self {
            db,
            folder: folder.to_owned(),
            version: 0,
        };
        library.has_changed();
        Ok(library)
    }

    /// After a move from another folder. Edits and exports name files by their whole path.
    pub fn moved_from(&mut self, old: &Path) -> Result<()> {
        let folder = self.folder.clone();
        let new_place = move |text: &str| {
            let inside = Path::new(text).strip_prefix(old).ok()?;
            Some(folder.join(inside).to_string_lossy().into_owned())
        };
        let transaction = self.db.transaction()?;
        for (table, column) in [("edit", "body"), ("export", "file")] {
            let mut rows: Vec<(i64, String)> = Vec::new();
            {
                let mut query =
                    transaction.prepare(&format!("SELECT id, {column} FROM {table}"))?;
                let found = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
                for row in found {
                    rows.push(row?);
                }
            }
            for (id, text) in rows {
                let changed = if table == "export" {
                    new_place(&text)
                } else {
                    serde_json::from_str(&text).ok().map(|mut body| {
                        change_texts(&mut body, &new_place);
                        body.to_string()
                    })
                };
                if let Some(changed) = changed {
                    transaction.execute(
                        &format!("UPDATE {table} SET {column} = ? WHERE id = ?"),
                        params![changed, id],
                    )?;
                }
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// Whether another program has changed something since this was asked the last time.
    pub fn has_changed(&mut self) -> bool {
        let read = |row: &rusqlite::Row| row.get(0);
        let now = self.db.query_row("PRAGMA data_version", [], read);
        let now = now.unwrap_or(self.version);
        std::mem::replace(&mut self.version, now) != now
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Everything that is not in the trash, newest match first.
    pub fn matches(&self) -> Result<Vec<Match>> {
        let mut clips: HashMap<i64, Vec<Clip>> = HashMap::new();
        for (play, clip, _) in self.clips("trashed IS NULL")? {
            clips.entry(play).or_default().push(clip);
        }
        let mut plays = self.db.prepare_cached(
            "SELECT id, game, map, outcome, own, other, started FROM play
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
        matches.retain_mut(|found| match clips.remove(&found.id) {
            Some(own) => {
                found.clips = own;
                true
            }
            None => false,
        });
        Ok(matches)
    }

    /// What is in the trash, newest first.
    pub fn trashed(&self) -> Result<Vec<Trashed>> {
        let mut all: Vec<Trashed> = self
            .clips("trashed IS NOT NULL")?
            .into_iter()
            .map(|(_, clip, since)| Trashed {
                clip,
                since: since.unwrap_or(0),
            })
            .collect();
        all.sort_by_key(|trashed| std::cmp::Reverse(trashed.since));
        Ok(all)
    }

    /// Clips with the match they belong to and since when they are in the trash.
    fn clips(&self, which: &str) -> Result<Vec<(i64, Clip, Option<i64>)>> {
        let mut query = self.db.prepare_cached(&format!(
            "SELECT id, title, detail, weapon, file, length_ms, width, height, favorite, trim_from,
             trim_to, kind, created, fps, bytes, views, play, trashed
             FROM clip WHERE {which} ORDER BY play, id"
        ))?;
        let rows = query.query_map([], |row| {
            let trim: (Option<u32>, Option<u32>) = (row.get(9)?, row.get(10)?);
            let clip = Clip {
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
                kind: Kind::from_key(&row.get::<_, String>(11)?),
                created: row.get(12)?,
                fps: row.get(13)?,
                bytes: row.get::<_, i64>(14)? as u64,
                views: row.get(15)?,
                tags: Vec::new(),
            };
            Ok((row.get(16)?, clip, row.get(17)?))
        })?;
        let mut clips = rows.collect::<Result<Vec<_>>>()?;
        let places: HashMap<i64, usize> =
            clips.iter().enumerate().map(|(n, c)| (c.1.id, n)).collect();

        let mut query = self
            .db
            .prepare_cached("SELECT clip, at_ms, label FROM marker ORDER BY clip, at_ms")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            if let Some(&n) = places.get(&row.get(0)?) {
                clips[n].1.markers.push(Marker {
                    at_ms: row.get(1)?,
                    label: row.get(2)?,
                });
            }
        }
        let mut query = self.db.prepare_cached(
            "SELECT clip, kind, name, stream, muted, volume FROM track ORDER BY clip, stream",
        )?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            if let Some(&n) = places.get(&row.get(0)?) {
                clips[n].1.tracks.push(Track {
                    kind: track_from(&row.get::<_, String>(1)?),
                    name: row.get(2)?,
                    stream: row.get(3)?,
                    muted: row.get(4)?,
                    volume: row.get(5)?,
                });
            }
        }
        let mut query = self
            .db
            .prepare_cached("SELECT clip, name FROM tag ORDER BY clip, name")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            if let Some(&n) = places.get(&row.get(0)?) {
                clips[n].1.tags.push(row.get(1)?);
            }
        }
        Ok(clips)
    }

    pub fn add_match(&mut self, new: &NewMatch) -> Result<i64> {
        self.db.execute(
            "INSERT INTO play (game, map, outcome, own, other, started, session)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![
                new.game.key(),
                new.map,
                new.outcome.map(outcome_key),
                new.score.map(|s| s.0),
                new.score.map(|s| s.1),
                new.started,
                new.session,
            ],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    /// The match of a session. What became known about it since is filled in.
    pub fn match_of_session(&mut self, new: &NewMatch) -> Result<i64> {
        let known = self
            .db
            .query_row(
                "SELECT id FROM play WHERE session = ?",
                [new.session],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = known.filter(|_| new.session.is_some()) else {
            return self.add_match(new);
        };
        self.db.execute(
            "UPDATE play SET map = coalesce(?, map), outcome = coalesce(?, outcome),
             own = coalesce(?, own), other = coalesce(?, other) WHERE id = ?",
            params![
                new.map,
                new.outcome.map(outcome_key),
                new.score.map(|s| s.0),
                new.score.map(|s| s.1),
                id
            ],
        )?;
        Ok(id)
    }

    /// Whether a file is in the library already, in the trash or not.
    pub fn has_file(&self, file: &Path) -> Result<bool> {
        let found = self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM clip WHERE file = ?)",
            [file.to_string_lossy()],
            |row| row.get(0),
        )?;
        Ok(found)
    }

    /// Takes over what the recorder has found out about a clip later, unless someone has given
    /// it a name since.
    pub fn improve_clip(&mut self, new: &NewClip) -> Result<()> {
        self.db.execute(
            "UPDATE clip SET title = ?1, detail = coalesce(?2, detail), weapon = coalesce(?3, weapon)
             WHERE file = ?4 AND title <> ?1 AND kind = 'saved'
             AND (title LIKE 'Saved with %' OR title IN ('Saved clip', 'Saved by voice'))",
            params![new.title, new.detail, new.weapon, new.file.to_string_lossy()],
        )?;
        Ok(())
    }

    pub fn add_clip(&mut self, play: i64, new: &NewClip) -> Result<i64> {
        let transaction = self.db.transaction()?;
        transaction.execute(
            "INSERT INTO clip (play, title, detail, weapon, file, length_ms, width, height, kind,
             created, fps, bytes)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                play,
                new.title,
                new.detail,
                new.weapon,
                new.file.to_string_lossy(),
                new.length_ms,
                new.size.0,
                new.size.1,
                new.kind.key(),
                new.created,
                new.fps,
                new.bytes as i64,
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
                "INSERT INTO track (clip, stream, kind, name, muted, volume)
                 VALUES (?, ?, ?, ?, ?, ?)",
                params![
                    id,
                    track.stream,
                    track_key(track.kind),
                    track.name,
                    track.muted,
                    track.volume,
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

    pub fn set_volume(&self, clip: i64, stream: u32, volume: f32) -> Result<()> {
        self.db.execute(
            "UPDATE track SET volume = ? WHERE clip = ? AND stream = ?",
            params![volume, clip, stream],
        )?;
        Ok(())
    }

    pub fn set_title(&self, clip: i64, title: &str) -> Result<()> {
        self.db.execute(
            "UPDATE clip SET title = ? WHERE id = ?",
            params![title, clip],
        )?;
        Ok(())
    }

    pub fn count_view(&self, clip: i64) -> Result<()> {
        self.db
            .execute("UPDATE clip SET views = views + 1 WHERE id = ?", [clip])?;
        Ok(())
    }

    pub fn add_marker(&self, clip: i64, marker: &Marker) -> Result<()> {
        self.db.execute(
            "INSERT INTO marker (clip, at_ms, label) VALUES (?, ?, ?)",
            params![clip, marker.at_ms, marker.label],
        )?;
        Ok(())
    }

    pub fn add_tag(&self, clip: i64, name: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR IGNORE INTO tag (clip, name) VALUES (?, ?)",
            params![clip, name],
        )?;
        Ok(())
    }

    pub fn remove_tag(&self, clip: i64, name: &str) -> Result<()> {
        self.db.execute(
            "DELETE FROM tag WHERE clip = ? AND name = ?",
            params![clip, name],
        )?;
        Ok(())
    }

    pub fn albums(&self) -> Result<Vec<Album>> {
        let mut query = self
            .db
            .prepare("SELECT id, name, created FROM album ORDER BY name COLLATE NOCASE")?;
        let rows = query.query_map([], |row| {
            Ok(Album {
                id: row.get(0)?,
                name: row.get(1)?,
                created: row.get(2)?,
                clips: Vec::new(),
            })
        })?;
        let mut albums = rows.collect::<Result<Vec<_>>>()?;
        let mut query = self.db.prepare(
            "SELECT clip FROM album_clip JOIN clip ON clip.id = clip
             WHERE album = ? AND trashed IS NULL ORDER BY place",
        )?;
        for album in &mut albums {
            album.clips = query
                .query_map([album.id], |row| row.get(0))?
                .collect::<Result<_>>()?;
        }
        Ok(albums)
    }

    pub fn add_album(&self, name: &str, now: i64) -> Result<i64> {
        self.db.execute(
            "INSERT INTO album (name, created) VALUES (?, ?)",
            params![name, now],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn rename_album(&self, album: i64, name: &str) -> Result<()> {
        self.db.execute(
            "UPDATE album SET name = ? WHERE id = ?",
            params![name, album],
        )?;
        Ok(())
    }

    /// Removes the album. Its clips stay in the library.
    pub fn remove_album(&self, album: i64) -> Result<()> {
        self.db.execute("DELETE FROM album WHERE id = ?", [album])?;
        Ok(())
    }

    pub fn put_in_album(&self, album: i64, clip: i64) -> Result<()> {
        self.db.execute(
            "INSERT OR IGNORE INTO album_clip (album, clip, place)
             VALUES (?1, ?2, (SELECT coalesce(max(place), 0) + 1 FROM album_clip WHERE album = ?1))",
            params![album, clip],
        )?;
        Ok(())
    }

    pub fn take_out_of_album(&self, album: i64, clip: i64) -> Result<()> {
        self.db.execute(
            "DELETE FROM album_clip WHERE album = ? AND clip = ?",
            params![album, clip],
        )?;
        Ok(())
    }

    /// Saved edits, the last changed first.
    pub fn edits(&self) -> Result<Vec<Edit>> {
        let mut query = self.db.prepare(
            "SELECT id, name, created, changed, length_ms, width, height FROM edit
             ORDER BY changed DESC",
        )?;
        let rows = query.query_map([], |row| {
            Ok(Edit {
                id: row.get(0)?,
                name: row.get(1)?,
                created: row.get(2)?,
                changed: row.get(3)?,
                length_ms: row.get(4)?,
                size: (row.get(5)?, row.get(6)?),
            })
        })?;
        rows.collect()
    }

    pub fn edit_body(&self, edit: i64) -> Result<String> {
        self.db
            .query_row("SELECT body FROM edit WHERE id = ?", [edit], |row| {
                row.get(0)
            })
    }

    /// Stores an edit, as a new one when its id is 0. Returns the id.
    pub fn save_edit(&self, edit: &Edit, body: &str) -> Result<i64> {
        let id = (edit.id != 0).then_some(edit.id);
        self.db.execute(
            "INSERT INTO edit (id, name, created, changed, length_ms, width, height, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (id) DO UPDATE SET name = ?2, changed = ?4, length_ms = ?5, width = ?6,
             height = ?7, body = ?8",
            params![
                id,
                edit.name,
                edit.created,
                edit.changed,
                edit.length_ms,
                edit.size.0,
                edit.size.1,
                body
            ],
        )?;
        Ok(id.unwrap_or_else(|| self.db.last_insert_rowid()))
    }

    pub fn rename_edit(&self, edit: i64, name: &str) -> Result<()> {
        self.db
            .execute("UPDATE edit SET name = ? WHERE id = ?", params![name, edit])?;
        Ok(())
    }

    pub fn remove_edit(&self, edit: i64) -> Result<()> {
        self.db.execute("DELETE FROM edit WHERE id = ?", [edit])?;
        Ok(())
    }

    /// Finished video files, newest first.
    pub fn exports(&self) -> Result<Vec<Export>> {
        let mut query = self.db.prepare(
            "SELECT id, name, file, created, length_ms, bytes FROM export ORDER BY created DESC",
        )?;
        let rows = query.query_map([], |row| {
            Ok(Export {
                id: row.get(0)?,
                name: row.get(1)?,
                file: row.get::<_, String>(2)?.into(),
                created: row.get(3)?,
                length_ms: row.get(4)?,
                bytes: row.get::<_, i64>(5)? as u64,
            })
        })?;
        rows.collect()
    }

    pub fn add_export(&self, export: &Export) -> Result<i64> {
        self.db.execute(
            "INSERT INTO export (name, file, created, length_ms, bytes) VALUES (?, ?, ?, ?, ?)",
            params![
                export.name,
                export.file.to_string_lossy(),
                export.created,
                export.length_ms,
                export.bytes as i64
            ],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    /// Forgets that a file was made. The file itself stays.
    pub fn remove_export(&self, export: i64) -> Result<()> {
        self.db
            .execute("DELETE FROM export WHERE id = ?", [export])?;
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

/// Goes through all texts in a document and changes those for which `change` has something new.
fn change_texts(value: &mut serde_json::Value, change: &impl Fn(&str) -> Option<String>) {
    use serde_json::Value;
    match value {
        Value::String(text) => {
            if let Some(new) = change(text) {
                *text = new;
            }
        }
        Value::Array(all) => all.iter_mut().for_each(|v| change_texts(v, change)),
        Value::Object(all) => all.values_mut().for_each(|v| change_texts(v, change)),
        _ => {}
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
            session: None,
        };
        let other = NewMatch {
            game: Game::RainbowSixSiege,
            map: Some("Clubhouse"),
            outcome: Some(Outcome::Lost),
            score: Some((3, 4)),
            started: 1000,
            session: Some("evening"),
        };
        let play = library.add_match(&mirage).unwrap();
        let track = |stream, kind, name: &str| Track {
            kind,
            name: name.into(),
            stream,
            muted: false,
            volume: 1.,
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
            kind: Kind::Auto,
            created: 2100,
            fps: 60,
            bytes: 1000,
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

    #[test]
    fn brings_old_libraries_up_to_date() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(FIRST).unwrap();
        db.execute_batch(
            "INSERT INTO play (id, game, started) VALUES (1, 'cs2', 700);
             INSERT INTO clip (play, title, file, length_ms, width, height)
             VALUES (1, 'Ace', 'a.mp4', 9000, 1920, 1080),
                    (1, 'Saved with F9', 'b.mp4', 9000, 1920, 1080);
             INSERT INTO track (clip, stream, kind, name) VALUES (1, 0, 'mix', 'Everything');",
        )
        .unwrap();
        let library = Library::prepare(db, Path::new("clips")).unwrap();
        let clips = library.matches().unwrap().remove(0).clips;
        assert_eq!((clips[0].kind, clips[1].kind), (Kind::Auto, Kind::Saved));
        assert_eq!((clips[0].created, clips[0].tracks[0].volume), (700, 1.));
    }

    #[test]
    fn collects_the_clips_of_a_session() {
        let mut library = sample();
        let again = NewMatch {
            game: Game::RainbowSixSiege,
            map: None,
            outcome: Some(Outcome::Won),
            score: None,
            started: 5000,
            session: Some("evening"),
        };
        library.match_of_session(&again).unwrap();
        let matches = library.matches().unwrap();
        assert_eq!(matches.len(), 2);
        let siege = &matches[1];
        assert_eq!(
            (siege.map.as_deref(), siege.outcome),
            (Some("Clubhouse"), Some(Outcome::Won))
        );
        let other = NewMatch {
            session: Some("morning"),
            ..again
        };
        let first = library.match_of_session(&other).unwrap();
        assert_eq!(library.match_of_session(&other).unwrap(), first);
    }

    #[test]
    fn keeps_tags_albums_and_edits() {
        let library = sample();
        let clips = library.matches().unwrap().remove(0).clips;
        let (ace, knife) = (clips[0].id, clips[1].id);
        library.add_tag(ace, "best").unwrap();
        library.add_tag(ace, "Best").unwrap();
        library.set_volume(ace, 1, 0.5).unwrap();
        library.set_title(ace, "The ace").unwrap();
        library.count_view(ace).unwrap();
        let changed = library.matches().unwrap().remove(0).clips.remove(0);
        assert_eq!(changed.tags, ["best"]);
        assert_eq!((changed.title.as_str(), changed.views), ("The ace", 1));
        assert_eq!(changed.tracks[0].volume, 0.5);

        let album = library.add_album("Mirage", 10).unwrap();
        for clip in [knife, ace, knife] {
            library.put_in_album(album, clip).unwrap();
        }
        assert_eq!(library.albums().unwrap()[0].clips, [knife, ace]);
        library.trash(knife, 20).unwrap();
        assert_eq!(library.albums().unwrap()[0].clips, [ace]);
        assert_eq!(library.trashed().unwrap()[0].clip.id, knife);

        let mut edit = Edit {
            id: 0,
            name: "Montage".into(),
            created: 1,
            changed: 1,
            length_ms: 5000,
            size: (1080, 1920),
        };
        edit.id = library.save_edit(&edit, "{}").unwrap();
        edit.changed = 9;
        assert_eq!(library.save_edit(&edit, "{\"a\":1}").unwrap(), edit.id);
        assert_eq!(library.edits().unwrap(), [edit.clone()]);
        assert_eq!(library.edit_body(edit.id).unwrap(), "{\"a\":1}");
        library.remove_edit(edit.id).unwrap();
        assert!(library.edits().unwrap().is_empty());
    }

    #[test]
    fn ranks_clips() {
        let clips = sample().matches().unwrap().remove(0).clips;
        assert_eq!(clips[0].kills(), (2, 1));
        assert!(clips[0].score() > clips[1].score());
    }

    #[test]
    fn edits_and_exports_follow_a_move() {
        let mut library = sample();
        library.folder = PathBuf::from("E:\\New");
        let edit = Edit {
            id: 0,
            name: "Best".into(),
            created: 1,
            changed: 1,
            length_ms: 10,
            size: (1920, 1080),
        };
        let body = r#"{"tracks":[{"file":"C:\\Clips\\Game\\a.mp4"},{"file":"D:\\Music\\b.mp3"}]}"#;
        let id = library.save_edit(&edit, body).unwrap();
        library.moved_from(Path::new("C:\\Clips")).unwrap();
        let changed: serde_json::Value =
            serde_json::from_str(&library.edit_body(id).unwrap()).unwrap();
        assert_eq!(changed["tracks"][0]["file"], "E:\\New\\Game\\a.mp4");
        assert_eq!(changed["tracks"][1]["file"], "D:\\Music\\b.mp3");
    }
}
