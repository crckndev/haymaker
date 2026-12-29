//! The folder of the library: choosing one, changing it, and taking all clips along.

use crate::controls::{Button, progress_bar};
use crate::store::{set_prefs, store};
use crate::{exports, format, overlay, recorder, theme};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::prelude::*;
use gpui::*;
use library::Library;
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows::core::HSTRING;

/// A drive that clips could go to.
#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    /// "D:\"
    pub root: PathBuf,
    pub free: u64,
}

pub fn free_space(folder: &Path) -> u64 {
    // The folder does not have to exist yet, but its drive does.
    let place = folder.ancestors().find(|p| p.is_dir()).unwrap_or(folder);
    let mut free = 0;
    let _ = unsafe {
        GetDiskFreeSpaceExW(
            &HSTRING::from(place.as_os_str()),
            Some(&mut free),
            None,
            None,
        )
    };
    free
}

/// Drives that stay in the PC, the one with the most space first.
pub fn drives() -> Vec<Drive> {
    let there = unsafe { GetLogicalDrives() };
    let letters = (0..26u8).filter(|n| there & (1 << n) != 0);
    let mut found: Vec<Drive> = letters
        .map(|n| format!("{}:\\", char::from(b'A' + n)))
        .filter(|root| unsafe { GetDriveTypeW(&HSTRING::from(root.as_str())) } == DRIVE_FIXED)
        .map(|root| Drive {
            free: free_space(Path::new(&root)),
            root: root.into(),
        })
        .collect();
    found.sort_by_key(|drive| std::cmp::Reverse(drive.free));
    found
}

/// Asks for a folder.
pub fn pick(cx: &mut App, chosen: impl FnOnce(PathBuf, &mut AsyncApp) + 'static) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Choose".into()),
    });
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(mut folders))) = picked.await
            && let Some(folder) = folders.pop()
        {
            chosen(folder, cx);
        }
    })
    .detach();
}

/// Asks for another folder for the clips, and whether they should move there.
pub fn ask_for_library(window: &mut Window, cx: &mut App) {
    let busy = exports::is_busy(cx) || recorder::status(cx).is_playing();
    if busy {
        return overlay::note(
            "info-fill",
            "Not while a game is running or a video is being made",
            cx,
        );
    }
    let handle = window.window_handle();
    pick(cx, move |new, cx| {
        let _ = handle.update(cx, |_, window, cx| offer(new, window, cx));
    });
}

fn offer(new: PathBuf, window: &mut Window, cx: &mut App) {
    let (old, count) = {
        let store = store(cx).read(cx);
        let count = store.clips().count() + store.trashed.len();
        (store.folder().map(Path::to_owned), count)
    };
    if old.as_deref() == Some(new.as_path()) {
        return;
    }
    // Someone who comes back to a folder with clips wants to see those.
    if count == 0 || new.join("library.db").is_file() {
        return switch(new, cx);
    }
    let view = cx.new(|_| Offer { new, count });
    overlay::dialog(view.into(), window, cx);
}

/// Uses another folder from now on. What is in the old one stays there.
pub fn switch(new: PathBuf, cx: &mut App) {
    let (old, empty) = {
        let store = store(cx).read(cx);
        let empty = store.clips().next().is_none()
            && store.trashed.is_empty()
            && store.edits.is_empty()
            && store.exports.is_empty();
        (store.folder().map(Path::to_owned), empty)
    };
    let opened = store(cx).update(cx, |s, cx| s.open(&new, cx));
    if opened {
        // A list without anything in it is not worth keeping.
        if let Some(old) = old.filter(|old| empty && *old != new) {
            let _ = std::fs::remove_file(old.join("library.db"));
            let _ = std::fs::remove_dir(old);
        }
        let text = format!("Clips go to {} now", format::short_path(&new));
        set_prefs(cx, |s| s.storage.folder = Some(new));
        overlay::note("folder-open-fill", text, cx);
    } else {
        overlay::note("warning-circle-fill", "This folder cannot be used", cx);
    }
}

struct Offer {
    new: PathBuf,
    count: usize,
}

impl Render for Offer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (there, here) = (self.new.clone(), self.new.clone());
        let clips = format::count(self.count, "clip");
        overlay::dialog_box(440., "Take your clips along?")
            .child(div().text_color(theme::text_muted()).child(format!(
                "{clips} can move to {}. If they stay, they show up again when you go back to the \
                 old folder.",
                format::short_path(&self.new)
            )))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(Button::new("stay", "Leave them").quiet().on_click(
                        move |_, window, cx| {
                            overlay::close(window, cx);
                            switch(there.clone(), cx);
                        },
                    ))
                    .child(
                        Button::new("move", format!("Move {clips}"))
                            .main()
                            .on_click(move |_, window, cx| {
                                overlay::close(window, cx);
                                carry(here.clone(), window, cx);
                            }),
                    ),
            )
    }
}

/// Shows how far moving is.
struct Moving {
    done: u64,
    all: u64,
}

impl Render for Moving {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let part = self.done as f32 / self.all.max(1) as f32;
        overlay::dialog_box(440., "Moving your clips")
            .child(progress_bar(part))
            .child(div().text_color(theme::text_muted()).child(format!(
                "{} of {}",
                format::bytes(self.done),
                format::bytes(self.all)
            )))
    }
}

/// Moves everything to another folder and goes on there.
fn carry(new: PathBuf, window: &mut Window, cx: &mut App) {
    let entity = store(cx);
    let Some(old) = entity.read(cx).folder().map(Path::to_owned) else {
        return;
    };
    let files = files_of(entity.read(cx), &old);
    // The list of clips can only move while nobody has it open.
    entity.update(cx, |s, cx| s.close(cx));
    let shown = cx.new(|_| Moving { done: 0, all: 0 });
    overlay::dialog(shown.clone().into(), window, cx);
    let (send, mut told) = unbounded();
    let (from, to) = (old.clone(), new.clone());
    let work = cx
        .background_executor()
        .spawn(async move { move_all(&files, &from, &to, &send) });
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        while let Some((done, all)) = told.next().await {
            shown.update(cx, |shown, cx| {
                (shown.done, shown.all) = (done, all);
                cx.notify();
            });
        }
        let result = work.await;
        let _ = handle.update(cx, |_, window, cx| {
            overlay::close(window, cx);
            let folder = if result.is_ok() { &new } else { &old };
            store(cx).update(cx, |s, cx| s.open(folder, cx));
            match result {
                Ok(()) => {
                    store(cx).update(cx, |s, cx| s.moved_from(&old, cx));
                    let text = format!("Everything is in {} now", format::short_path(&new));
                    set_prefs(cx, |s| s.storage.folder = Some(new.clone()));
                    overlay::note("folder-open-fill", text, cx);
                }
                Err(problem) => overlay::note(
                    "warning-circle-fill",
                    format!("Nothing was moved: {problem}"),
                    cx,
                ),
            }
        });
    })
    .detach();
}

/// All files that belong to the library, relative to its folder. Whatever else someone keeps
/// there stays.
fn files_of(store: &crate::store::Store, folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let trashed = store.trashed.iter().map(|t| &t.clip);
    for clip in store.clips().map(|(_, clip)| clip).chain(trashed) {
        let preview = media::Preview::for_clip(&clip.file);
        files.extend([
            clip.file.clone(),
            clip.file.with_extension("json"),
            preview.poster,
            preview.strip,
            preview.waves,
        ]);
    }
    files.extend(store.edits.iter().map(|edit| store.edit_poster(edit.id)));
    files.extend(store.exports.iter().map(|export| export.file.clone()));
    let mut inside: Vec<PathBuf> = files
        .into_iter()
        .filter(|file| file.is_file())
        .filter_map(|file| file.strip_prefix(folder).ok().map(Path::to_owned))
        .collect();
    inside.sort();
    inside.dedup();
    // Last, so that a move that was cut off can still be found in the old place.
    inside.push("library.db".into());
    inside
}

fn move_all(
    files: &[PathBuf],
    from: &Path,
    to: &Path,
    tell: &UnboundedSender<(u64, u64)>,
) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(to).map_err(text)?;
    let size = |file: &PathBuf| std::fs::metadata(from.join(file)).map_or(0, |m| m.len());
    let all: u64 = files.iter().map(size).sum();
    let near = drive(from) == drive(to) && drive(to).is_some();
    if !near && free_space(to) < all + (1 << 30) {
        return Err(format!(
            "there is not enough space, {} are needed",
            format::bytes(all)
        ));
    }
    if let Some(taken) = files.iter().find(|file| to.join(file).exists()) {
        return Err(format!("{} is there already", taken.display()));
    }
    let mut done = 0;
    for (index, file) in files.iter().enumerate() {
        let (old, new) = (from.join(file), to.join(file));
        let folder = new.parent().map_or(Ok(()), std::fs::create_dir_all);
        let moved = folder.and_then(|()| {
            if near {
                std::fs::rename(&old, &new)
            } else {
                std::fs::copy(&old, &new).map(drop)
            }
        });
        if let Err(problem) = moved {
            // Everything goes back to where it was.
            for file in &files[..=index] {
                let (old, new) = (from.join(file), to.join(file));
                let _ = if near {
                    std::fs::rename(&new, &old)
                } else {
                    std::fs::remove_file(&new)
                };
            }
            return Err(text(problem));
        }
        done += size(file).max(std::fs::metadata(&new).map_or(0, |m| m.len()));
        let _ = tell.unbounded_send((done, all));
    }
    if !near {
        for file in files {
            let _ = std::fs::remove_file(from.join(file));
        }
    }
    // Folders that are empty now.
    let mut folders: Vec<_> = files.iter().filter_map(|f| f.parent()).collect();
    folders.sort_unstable();
    folders.dedup();
    for folder in folders.iter().rev().filter(|f| !f.as_os_str().is_empty()) {
        let _ = std::fs::remove_dir(from.join(folder));
    }
    Ok(())
}

fn drive(path: &Path) -> Option<std::path::Prefix<'_>> {
    match path.components().next()? {
        std::path::Component::Prefix(prefix) => Some(prefix.kind()),
        _ => None,
    }
}

/// Where clips go if nobody chooses: the drive with the most space, if that is much more than
/// where videos go otherwise.
pub fn suggestion() -> PathBuf {
    let usual = settings::Storage::default().folder();
    let here = free_space(&usual);
    match drives().first() {
        Some(best) if best.free > here * 3 && here < 200 << 30 => best.root.join("Clips"),
        _ => usual,
    }
}

/// Opens a library, and makes the folder if there is none.
pub fn open(folder: &Path) -> Option<Library> {
    std::fs::create_dir_all(folder).ok()?;
    Library::open(folder).ok()
}

#[cfg(test)]
mod tests {
    // Not everything, because the interface library has a `test` of its own.
    use super::{drives, move_all};
    use futures::channel::mpsc::unbounded;
    use std::path::PathBuf;

    fn place(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn moves_only_what_belongs_to_it() {
        let (from, to) = (place("move-from"), place("move-to"));
        std::fs::create_dir_all(from.join("Game")).unwrap();
        for file in ["Game/a.mp4", "Game/a.json", "library.db", "holiday.jpg"] {
            std::fs::write(from.join(file), file).unwrap();
        }
        let files = ["Game/a.mp4", "Game/a.json", "library.db"].map(PathBuf::from);
        let (send, _told) = unbounded();
        move_all(&files, &from, &to, &send).unwrap();
        assert!(
            files
                .iter()
                .all(|f| to.join(f).is_file() && !from.join(f).exists())
        );
        assert!(from.join("holiday.jpg").is_file());
        assert!(!from.join("Game").exists());
        // Back again, but there is something in the way.
        std::fs::write(from.join("library.db"), "new").unwrap();
        assert!(move_all(&files, &to, &from, &send).is_err());
        assert!(files.iter().all(|f| to.join(f).is_file()));
        assert_eq!(std::fs::read(from.join("library.db")).unwrap(), b"new");
        // A file that is gone in the middle: everything goes back.
        std::fs::remove_file(from.join("library.db")).unwrap();
        std::fs::remove_file(to.join("Game/a.json")).unwrap();
        let sorted = ["Game/a.mp4", "Game/a.json", "library.db"].map(PathBuf::from);
        assert!(move_all(&sorted, &to, &from, &send).is_err());
        assert!(to.join("Game/a.mp4").is_file() && !from.join("Game/a.mp4").exists());
        for folder in [from, to] {
            std::fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn finds_drives() {
        let all = drives();
        assert!(!all.is_empty());
        assert!(all.windows(2).all(|pair| pair[0].free >= pair[1].free));
    }
}
