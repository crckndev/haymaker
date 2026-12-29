//! Making video files from clips and edits, one after the other in the background.

use crate::controls::Button;
use crate::overlay::Entry;
use gpui::*;
use std::path::{Path, PathBuf};

pub fn button(_: &App) -> Button {
    Button::icon_only("exports", "bell-bold", "Finished videos")
}

pub fn copy_for_discord(_: i64, _: &mut Window, _: &mut App) {}

pub fn ask_for_clip(_: i64, _: &mut Window, _: &mut App) {}

pub fn sizes(_: i64) -> Vec<Entry> {
    Vec::new()
}

pub fn import_files(_: &mut App) {}

pub fn import(_: Vec<PathBuf>, _: &mut App) {}

pub fn copy_file(_: &Path) {}
