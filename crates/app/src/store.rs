//! The library and the settings as every page sees them. Changes are stored right away.

use crate::overlay;
use gpui::*;
use library::{Album, Clip, Edit, Export, Library, Marker, Match, NewClip, NewMatch, Trashed};
use settings::Settings;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub struct Store {
    library: Option<Library>,
    /// Everything in the library, newest match first.
    pub matches: Vec<Match>,
    pub albums: Vec<Album>,
    pub edits: Vec<Edit>,
    pub exports: Vec<Export>,
    pub trashed: Vec<Trashed>,
}

struct Shared {
    store: Entity<Store>,
    prefs: Entity<Prefs>,
}

impl Global for Shared {}

impl Prefs {
    /// A file next to the one with the settings.
    pub fn beside(&self, name: &str) -> PathBuf {
        self.path.with_file_name(name)
    }
}

/// The user's settings, and the file they are kept in.
pub struct Prefs {
    pub all: Settings,
    /// There were no settings before, so this is the first start.
    pub fresh: bool,
    path: PathBuf,
    saving: Option<Task<()>>,
}

pub fn install(folder: Option<PathBuf>, path: PathBuf, cx: &mut App) {
    let fresh = !path.exists();
    let mut all = Settings::load(&path);
    if fresh && folder.is_none() {
        all.storage.folder = Some(crate::folder::suggestion());
    }
    crate::theme::set_accent(all.window.accent);
    let folder = folder
        .or(all.storage.folder.clone())
        .unwrap_or_else(|| all.storage.folder());
    let library = crate::folder::open(&folder);
    let store = cx.new(|cx| {
        let mut store = Store {
            library,
            matches: Vec::new(),
            albums: Vec::new(),
            edits: Vec::new(),
            exports: Vec::new(),
            trashed: Vec::new(),
        };
        store.reload(cx);
        store
    });
    let prefs = cx.new(|_| Prefs {
        all,
        fresh,
        path,
        saving: None,
    });
    cx.set_global(Shared { store, prefs });
}

pub fn store(cx: &App) -> Entity<Store> {
    cx.global::<Shared>().store.clone()
}

pub fn prefs_entity(cx: &App) -> Entity<Prefs> {
    cx.global::<Shared>().prefs.clone()
}

pub fn prefs(cx: &App) -> &Settings {
    &cx.global::<Shared>().prefs.read(cx).all
}

/// Changes settings and saves them a moment later, so dragging a slider writes once.
pub fn set_prefs(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    prefs_entity(cx).update(cx, |prefs, cx| {
        change(&mut prefs.all);
        crate::theme::set_accent(prefs.all.window.accent);
        let timer = cx.background_executor().timer(Duration::from_millis(300));
        prefs.saving = Some(cx.spawn(async move |prefs, cx| {
            timer.await;
            let _ = prefs.update(cx, |prefs, cx| {
                if prefs.all.save(&prefs.path).is_err() {
                    overlay::note("warning-circle-fill", "The settings could not be saved", cx);
                }
                crate::recorder::settings_changed(cx);
            });
        }));
        cx.notify();
    });
    cx.refresh_windows();
}

impl Store {
    pub fn folder(&self) -> Option<&Path> {
        self.library.as_ref().map(Library::folder)
    }

    /// Closes the library, so that its files can be moved.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.library = None;
        self.matches = Vec::new();
        (self.albums, self.edits) = (Vec::new(), Vec::new());
        (self.exports, self.trashed) = (Vec::new(), Vec::new());
        cx.notify();
    }

    /// Goes on with the library in another folder. `false` if that does not work.
    pub fn open(&mut self, folder: &Path, cx: &mut Context<Self>) -> bool {
        let Some(library) = crate::folder::open(folder) else {
            return false;
        };
        self.library = Some(library);
        self.reload(cx);
        true
    }

    /// Edits name their files by the whole path, which has changed.
    pub fn moved_from(&mut self, old: &Path, cx: &mut Context<Self>) {
        let old = old.to_owned();
        self.write(cx, move |l| l.moved_from(&old));
        self.reload(cx);
    }

    /// Reads everything again if another program has changed it.
    pub fn catch_up(&mut self, cx: &mut Context<Self>) {
        if self.library.as_mut().is_some_and(Library::has_changed) {
            self.reload(cx);
        }
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(library) = &self.library {
            self.matches = library.matches().unwrap_or_default();
            // Older libraries did not remember how large files are.
            let clips = self.matches.iter_mut().flat_map(|m| &mut m.clips);
            for clip in clips.filter(|clip| clip.bytes == 0) {
                clip.bytes = std::fs::metadata(&clip.file).map_or(0, |file| file.len());
            }
            self.albums = library.albums().unwrap_or_default();
            self.edits = library.edits().unwrap_or_default();
            self.exports = library.exports().unwrap_or_default();
            self.trashed = library.trashed().unwrap_or_default();
        }
        cx.notify();
    }

    /// Stores a change. Tells the user when that did not work.
    fn write<T>(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Library) -> library::Result<T>,
    ) -> Option<T> {
        let done = self.library.as_mut().map(change);
        if let Some(Ok(value)) = done {
            cx.notify();
            return Some(value);
        }
        cx.defer(|cx| overlay::note("warning-circle-fill", "That change could not be saved", cx));
        None
    }

    pub fn clips(&self) -> impl Iterator<Item = (&Match, &Clip)> {
        self.matches
            .iter()
            .flat_map(|m| m.clips.iter().map(move |c| (m, c)))
    }

    pub fn find(&self, clip: i64) -> Option<(&Match, &Clip)> {
        self.clips().find(|(_, c)| c.id == clip)
    }

    fn change(&mut self, clip: i64, change: impl Fn(&mut Clip)) {
        let clips = self.matches.iter_mut().flat_map(|m| &mut m.clips);
        clips.filter(|c| c.id == clip).for_each(change);
    }

    /// Bytes all clips take up, the ones in the trash included.
    pub fn bytes(&self) -> u64 {
        let trashed = self.trashed.iter().map(|t| &t.clip);
        self.clips()
            .map(|(_, c)| c)
            .chain(trashed)
            .map(|c| c.bytes)
            .sum()
    }

    pub fn set_favorite(&mut self, clips: &[i64], favorite: bool, cx: &mut Context<Self>) {
        for &clip in clips {
            if self.write(cx, |l| l.set_favorite(clip, favorite)).is_some() {
                self.change(clip, |c| c.favorite = favorite);
            }
        }
    }

    pub fn toggle_favorite(&mut self, clip: i64, cx: &mut Context<Self>) {
        let favorite = self.find(clip).is_some_and(|(_, c)| c.favorite);
        self.set_favorite(&[clip], !favorite, cx);
    }

    pub fn trash(&mut self, clips: Vec<i64>, cx: &mut Context<Self>) {
        let now = unix_time();
        for &clip in &clips {
            self.write(cx, |l| l.trash(clip, now));
        }
        self.reload(cx);
        let text = match clips.len() {
            1 => "Moved to trash".to_owned(),
            count => format!("{count} clips moved to trash"),
        };
        cx.defer(move |cx| {
            overlay::note_with(
                "trash-fill",
                text,
                "Undo",
                move |_, cx| store(cx).update(cx, |store, cx| store.restore(&clips, cx)),
                cx,
            );
        });
    }

    pub fn restore(&mut self, clips: &[i64], cx: &mut Context<Self>) {
        for &clip in clips {
            self.write(cx, |l| l.restore(clip));
        }
        self.reload(cx);
    }

    /// Deletes files in the trash for good.
    pub fn empty_trash(&mut self, older_than: i64, cx: &mut Context<Self>) {
        for trashed in std::mem::take(&mut self.trashed) {
            if trashed.since > older_than {
                continue;
            }
            let clip = trashed.clip;
            let previews = media::Preview::for_clip(&clip.file);
            let about = link::ClipInfo::beside(&clip.file);
            for file in [&previews.poster, &previews.strip, &previews.waves, &about] {
                let _ = std::fs::remove_file(file);
            }
            if std::fs::remove_file(&clip.file).is_ok() || !clip.file.exists() {
                self.write(cx, |l| l.forget(clip.id));
            }
        }
        self.reload(cx);
    }

    pub fn set_title(&mut self, clip: i64, title: &str, cx: &mut Context<Self>) {
        if self.write(cx, |l| l.set_title(clip, title)).is_some() {
            self.change(clip, |c| c.title = title.to_owned());
        }
    }

    pub fn set_trim(&mut self, clip: i64, trim: Option<(u32, u32)>, cx: &mut Context<Self>) {
        if self.write(cx, |l| l.set_trim(clip, trim)).is_some() {
            self.change(clip, |c| c.trim = trim);
        }
    }

    pub fn set_track(
        &mut self,
        clip: i64,
        stream: u32,
        volume: f32,
        muted: bool,
        cx: &mut Context<Self>,
    ) {
        self.write(cx, |l| {
            l.set_muted(clip, stream, muted)?;
            l.set_volume(clip, stream, volume)
        });
        self.change(clip, |c| {
            for track in c.tracks.iter_mut().filter(|t| t.stream == stream) {
                (track.volume, track.muted) = (volume, muted);
            }
        });
    }

    pub fn count_view(&mut self, clip: i64, cx: &mut Context<Self>) {
        if self.write(cx, |l| l.count_view(clip)).is_some() {
            self.change(clip, |c| c.views += 1);
        }
    }

    pub fn add_marker(&mut self, clip: i64, marker: Marker, cx: &mut Context<Self>) {
        if self.write(cx, |l| l.add_marker(clip, &marker)).is_some() {
            self.change(clip, |c| {
                let place = c.markers.partition_point(|m| m.at_ms <= marker.at_ms);
                c.markers.insert(place, marker.clone());
            });
        }
    }

    pub fn set_tag(&mut self, clips: &[i64], tag: &str, on: bool, cx: &mut Context<Self>) {
        let tag = tag.trim().trim_start_matches('#').to_owned();
        if tag.is_empty() {
            return;
        }
        for &clip in clips {
            let add = |l: &mut Library| l.add_tag(clip, &tag);
            let remove = |l: &mut Library| l.remove_tag(clip, &tag);
            let done = if on {
                self.write(cx, add)
            } else {
                self.write(cx, remove)
            };
            if done.is_some() {
                self.change(clip, |c| {
                    c.tags.retain(|t| !t.eq_ignore_ascii_case(&tag));
                    if on {
                        c.tags.push(tag.clone());
                    }
                });
            }
        }
    }

    pub fn add_album(&mut self, name: &str, clips: &[i64], cx: &mut Context<Self>) -> Option<i64> {
        let album = self.write(cx, |l| l.add_album(name, unix_time()))?;
        self.put_in_album(album, clips, true, cx);
        Some(album)
    }

    pub fn put_in_album(&mut self, album: i64, clips: &[i64], on: bool, cx: &mut Context<Self>) {
        for &clip in clips {
            self.write(cx, |l| {
                if on {
                    l.put_in_album(album, clip)
                } else {
                    l.take_out_of_album(album, clip)
                }
            });
        }
        self.reload(cx);
    }

    pub fn rename_album(&mut self, album: i64, name: &str, cx: &mut Context<Self>) {
        self.write(cx, |l| l.rename_album(album, name));
        self.reload(cx);
    }

    pub fn remove_album(&mut self, album: i64, cx: &mut Context<Self>) {
        self.write(cx, |l| l.remove_album(album));
        self.reload(cx);
    }

    pub fn edit_body(&self, edit: i64) -> Option<String> {
        self.library.as_ref()?.edit_body(edit).ok()
    }

    pub fn save_edit(&mut self, edit: &Edit, body: &str, cx: &mut Context<Self>) -> Option<i64> {
        let id = self.write(cx, |l| l.save_edit(edit, body))?;
        if let Some(library) = &self.library {
            self.edits = library.edits().unwrap_or_default();
        }
        Some(id)
    }

    pub fn rename_edit(&mut self, edit: i64, name: &str, cx: &mut Context<Self>) {
        self.write(cx, |l| l.rename_edit(edit, name));
        self.reload(cx);
    }

    pub fn remove_edit(&mut self, edit: i64, cx: &mut Context<Self>) {
        self.write(cx, |l| l.remove_edit(edit));
        self.reload(cx);
    }

    /// Where the picture of a saved edit is.
    pub fn edit_poster(&self, edit: i64) -> PathBuf {
        let folder = self.folder().unwrap_or(Path::new(""));
        folder.join("edits").join(format!("{edit}.jpg"))
    }

    pub fn add_export(&mut self, export: &Export, cx: &mut Context<Self>) {
        self.write(cx, |l| l.add_export(export));
        self.reload(cx);
    }

    pub fn remove_export(&mut self, export: i64, cx: &mut Context<Self>) {
        self.write(cx, |l| l.remove_export(export));
        self.reload(cx);
    }

    /// Adds finished clips of the recorder. What is there already only gets news about its match.
    /// Returns how many were new.
    pub fn add_clips(&mut self, clips: &[link::ClipInfo], cx: &mut Context<Self>) -> usize {
        let folder = self.folder().map(PathBuf::from).unwrap_or_default();
        let mut added = 0;
        for info in clips {
            let bytes = std::fs::metadata(folder.join(&info.file)).map_or(0, |file| file.len());
            let new = crate::recorder::with_description(info, bytes, |found, clip| {
                self.write(cx, |l| {
                    let play = l.match_of_session(found)?;
                    let new = !l.has_file(clip.file)?;
                    if new {
                        l.add_clip(play, clip)?;
                    } else {
                        l.improve_clip(clip)?;
                    }
                    Ok(new)
                })
            });
            added += usize::from(new == Some(true));
        }
        self.reload(cx);
        added
    }

    /// Keeps the folder below a size: first the trash goes, oldest first, then the oldest clips
    /// that nobody marked as worth keeping.
    pub fn make_room(&mut self, limit: u64, cx: &mut Context<Self>) {
        let trash: u64 = self.trashed.iter().map(|t| t.clip.bytes).sum();
        let mut over = (self.bytes() + trash).saturating_sub(limit);
        if over == 0 {
            return;
        }
        let mut waiting: Vec<(i64, u64)> = self
            .trashed
            .iter()
            .map(|t| (t.since, t.clip.bytes))
            .collect();
        waiting.sort_unstable();
        let mut until = i64::MIN;
        for (since, bytes) in waiting {
            if over == 0 {
                break;
            }
            (until, over) = (since, over.saturating_sub(bytes));
        }
        if until > i64::MIN {
            self.empty_trash(until, cx);
        }
        let kept: std::collections::HashSet<i64> = self
            .albums
            .iter()
            .flat_map(|a| a.clips.iter().copied())
            .collect();
        let mut old: Vec<(i64, i64, u64)> = self
            .clips()
            .filter(|(_, c)| !c.favorite && c.tags.is_empty() && !kept.contains(&c.id))
            .map(|(_, c)| (c.created, c.id, c.bytes))
            .collect();
        old.sort_unstable();
        let mut gone = Vec::new();
        for (_, id, bytes) in old {
            if over == 0 {
                break;
            }
            gone.push(id);
            over = over.saturating_sub(bytes);
        }
        if !gone.is_empty() {
            let now = unix_time();
            for &clip in &gone {
                self.write(cx, |l| l.trash(clip, now));
            }
            self.reload(cx);
            let text = format!(
                "The folder is full. {} moved to the trash",
                crate::format::count(gone.len(), "old clip")
            );
            cx.defer(move |cx| overlay::note("hard-drives-fill", text, cx));
        }
    }

    /// Takes a new clip into the library, unless its file is there already.
    pub fn take_in(&mut self, found: &NewMatch, clip: &NewClip, cx: &mut Context<Self>) {
        self.write(cx, |l| {
            if !l.has_file(clip.file)? {
                let play = l.match_of_session(found)?;
                l.add_clip(play, clip)?;
            }
            Ok(())
        });
        self.reload(cx);
    }
}

pub fn unix_time() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or(Duration::ZERO).as_secs() as i64
}
