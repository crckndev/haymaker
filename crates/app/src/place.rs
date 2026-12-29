//! Remembers where the window was, so that it opens there again.

use crate::store::prefs_entity;
use gpui::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;

/// Moving a window changes its place many times a second.
const SETTLED: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    /// The screen, by a name that is still the same after a restart.
    screen: String,
    corner: (f32, f32),
    size: (f32, f32),
    maximized: bool,
}

fn file(cx: &App) -> PathBuf {
    prefs_entity(cx).read(cx).beside("window.json")
}

fn name(screen: &dyn PlatformDisplay) -> Option<String> {
    Some(screen.uuid().ok()?.to_string())
}

/// Where the window was the last time, if its screen is still there.
pub fn last(cx: &App) -> Option<(DisplayId, WindowBounds)> {
    let place: Place = serde_json::from_slice(&std::fs::read(file(cx)).ok()?).ok()?;
    let screen = cx
        .displays()
        .into_iter()
        .find(|screen| name(&**screen).as_ref() == Some(&place.screen))?;
    let wanted = Bounds::new(
        point(px(place.corner.0), px(place.corner.1)),
        size(px(place.size.0), px(place.size.1)),
    );
    let bounds = inside(wanted, screen.visible_bounds());
    let bounds = if place.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    Some((screen.id(), bounds))
}

/// Screens can get smaller. The window has to stay where it can be reached.
fn inside(wanted: Bounds<Pixels>, room: Bounds<Pixels>) -> Bounds<Pixels> {
    let size = wanted.size.min(&room.size);
    let most = room.bottom_right() - point(size.width, size.height);
    Bounds::new(wanted.origin.max(&room.origin).min(&most), size)
}

fn of(window: &Window, cx: &App) -> Option<Place> {
    let (bounds, maximized) = match window.window_bounds() {
        WindowBounds::Windowed(bounds) => (bounds, false),
        WindowBounds::Maximized(bounds) | WindowBounds::Fullscreen(bounds) => (bounds, true),
    };
    // The window itself still names its old screen while it is moved to another one.
    let screens = cx.displays();
    let screen = screens
        .iter()
        .find(|screen| screen.bounds().contains(&bounds.center()))?;
    Some(Place {
        screen: name(&**screen)?,
        corner: (bounds.origin.x.into(), bounds.origin.y.into()),
        size: (bounds.size.width.into(), bounds.size.height.into()),
        maximized,
    })
}

/// Writes down where the window is, whenever it was moved.
pub fn watch<T: 'static>(window: &mut Window, cx: &mut Context<T>) {
    let mut writing = None;
    cx.observe_window_bounds(window, move |_, window, cx| {
        let Some(place) = of(window, cx) else {
            return;
        };
        let file = file(cx);
        let pause = cx.background_executor().timer(SETTLED);
        let write = cx.background_executor().spawn(async move {
            pause.await;
            if let Ok(text) = serde_json::to_vec(&place) {
                let _ = std::fs::write(file, text);
            }
        });
        // Whatever was waiting to be written is out of date.
        drop(writing.replace(write));
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::inside;
    use gpui::{Bounds, Pixels, point, px, size};

    fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn stays_on_its_screen() {
        let left = bounds(-1920., 0., 1920., 1040.);
        let fine = bounds(-1800., 60., 1360., 860.);
        assert_eq!(inside(fine, left), fine);
        let beyond = bounds(-900., 700., 1360., 860.);
        assert_eq!(inside(beyond, left), bounds(-1360., 180., 1360., 860.));
        let larger = bounds(-2600., -30., 2560., 1400.);
        assert_eq!(inside(larger, left), left);
    }
}
