//! The video editor.

use gpui::*;
use std::rc::Rc;

pub struct Editor;

impl Editor {
    pub fn open(_: i64, _: &mut Window, _: &mut App) -> Option<Entity<Self>> {
        None
    }

    pub fn close(&mut self, _: &mut Context<Self>) {}

    #[cfg(feature = "testing")]
    pub fn describe(&self) -> String {
        String::new()
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub fn new_edit(_: &[i64], _: &mut App) -> Option<i64> {
    None
}

pub fn montage(_: &Rc<Vec<i64>>, _: &mut Window, _: &mut App) {}

pub fn montage_of_best(_: &mut Window, _: &mut App) {}

pub fn start(_: (u32, u32), _: &mut Window, _: &mut App) {}

pub fn duplicate(_: i64, _: &mut App) {}

pub fn vertical(_: i64, _: &mut Window, _: &mut App) {}
