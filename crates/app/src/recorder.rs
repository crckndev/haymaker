//! What the window knows about the recorder.

use crate::controls::{Button, row};
use crate::overlay::Entry;
use crate::theme;
use gpui::*;

#[derive(Clone, Default)]
pub struct Status {
    pub running: bool,
}

impl Status {
    pub fn look(&self) -> (&'static str, Hsla) {
        ("game-controller-fill", theme::text_muted())
    }

    pub fn text(&self) -> String {
        "Recorder is off".into()
    }

    pub fn about(&self) -> String {
        "The recorder is not running".into()
    }

    pub fn numbers(&self) -> Vec<(&'static str, String, &'static str)> {
        Vec::new()
    }
}

pub fn connect(_: &mut App) {}

pub fn settings_changed(_: &mut App) {}

pub fn status(_: &App) -> Status {
    Status::default()
}

pub fn entries(_: &App) -> Vec<Entry> {
    Vec::new()
}

pub fn microphones(_: &App) -> Vec<(String, String)> {
    Vec::new()
}

pub fn start_with_windows(_: bool) {}

pub fn cs2_row(_: &App) -> Div {
    row("Connection", "", Button::new("connect", "Connect"))
}
