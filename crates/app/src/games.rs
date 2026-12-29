//! What has to be set up for single games, so that their clips can be made without a key.

use crate::controls::{Button, icon, row};
use crate::store::{prefs, set_prefs, unix_time};
use crate::{format, overlay, recorder, theme};
use detect::{cs2, places};
use gpui::prelude::*;
use gpui::*;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

/// Whether a game has written replays.
#[derive(Clone, Copy, Default, PartialEq)]
enum Replays {
    /// The game is not on this PC.
    #[default]
    NoGame,
    None,
    /// When the last one was written, in seconds since 1970.
    Last(i64),
}

#[derive(Default)]
struct Found {
    /// Counter-Strike's folder for settings, and whether the recorder's file is in it.
    cs2: Option<PathBuf>,
    connected: bool,
    siege: Replays,
    fortnite: Replays,
}

#[derive(Default)]
pub struct Games {
    found: Found,
    looked: bool,
}

struct Handle(Entity<Games>);

impl Global for Handle {}

fn games(cx: &App) -> Entity<Games> {
    cx.global::<Handle>().0.clone()
}

/// Tests must never touch the real game.
fn cs2_folder() -> Option<PathBuf> {
    #[cfg(feature = "testing")]
    if crate::testing::is_hidden() {
        return std::env::var_os("TEST_CS2").map(PathBuf::from);
    }
    places::cs2()
}

fn replays(folder: Option<PathBuf>, end: &str) -> Replays {
    let Some(folder) = folder else {
        return Replays::NoGame;
    };
    let last = places::files(&folder, end).into_iter().next();
    last.map_or(Replays::None, |(_, written)| {
        let since = written.duration_since(UNIX_EPOCH).unwrap_or_default();
        Replays::Last(since.as_secs() as i64)
    })
}

pub fn install(cx: &mut App) {
    let entity = cx.new(|_| Games::default());
    cx.set_global(Handle(entity));
    look(cx);
}

/// Looks for the games again.
pub fn look(cx: &mut App) {
    let found = cx.background_executor().spawn(async {
        let cs2 = cs2_folder();
        let file = cs2.as_ref().map(|folder| folder.join(cs2::FILE));
        // Fortnite's folder is there as soon as the game was started once.
        let fortnite =
            places::fortnite_replays().filter(|f| f.parent().is_some_and(|p| p.is_dir()));
        Found {
            connected: file.is_some_and(|file| cs2::Address::read(&file).is_some()),
            cs2,
            siege: replays(places::siege(), "rec"),
            fortnite: replays(fortnite, "replay"),
        }
    });
    let games = games(cx).downgrade();
    cx.spawn(async move |cx| {
        let found = found.await;
        let _ = games.update(cx, |games, cx| {
            (games.found, games.looked) = (found, true);
            cx.notify();
        });
    })
    .detach();
}

/// Whether the game is there and does not report yet.
pub fn can_connect(cx: &App) -> bool {
    let games = games(cx).read(cx);
    games.found.cs2.is_some() && !games.found.connected
}

pub fn set_connected(on: bool, cx: &mut App) {
    let Some(folder) = games(cx).read(cx).found.cs2.clone() else {
        return;
    };
    let done = if on {
        cs2::connect(&folder)
    } else {
        cs2::disconnect(&folder)
    };
    match done {
        Ok(()) if on => overlay::note(
            "plugs-connected-fill",
            "Connected. If Counter-Strike 2 is open, start it again",
            cx,
        ),
        Ok(()) => overlay::note("plugs-fill", "Counter-Strike 2 is no longer connected", cx),
        Err(problem) => overlay::note(
            "warning-circle-fill",
            format!("The game's folder cannot be changed: {problem}"),
            cx,
        ),
    }
    look(cx);
}

/// The line in the settings that connects Counter-Strike 2.
pub fn cs2_row(cx: &App) -> Div {
    let games = games(cx).read(cx);
    let found = &games.found;
    let connect = |label: &'static str, on: bool| {
        Button::new("cs2 connect", label).on_click(move |_, _, cx| set_connected(on, cx))
    };
    if !games.looked {
        return row("Connection", "Looking for the game", div());
    }
    if found.cs2.is_none() {
        return row("Connection", "The game was not found on this PC", div());
    }
    if !found.connected {
        let about = "Adds one small file to the game's folder, so that it reports your kills to \
                     the recorder. Nothing else in the game changes";
        return row(
            "Not connected",
            about,
            connect("Connect", true).icon("plugs-connected-fill").main(),
        );
    }
    let about = if recorder::hears_cs2(cx) {
        "The game is reporting to the recorder right now"
    } else {
        "The recorder hears from the game while you play"
    };
    row(
        "Connected",
        about,
        connect("Disconnect", false).icon("plugs-fill"),
    )
}

/// The line in the settings that shows whether a game writes replays.
pub fn replay_row(siege: bool, cx: &App) -> Div {
    let games = games(cx).read(cx);
    let state = if siege {
        games.found.siege
    } else {
        games.found.fortnite
    };
    let about = match state {
        _ if !games.looked => "Looking for the game".into(),
        Replays::NoGame => "The game was not found on this PC".into(),
        Replays::None if siege => {
            "None yet. In the game, turn on Match Replay under Options, General".into()
        }
        Replays::None => {
            "None yet. In the game, turn on Record Replays under Settings, Game".into()
        }
        Replays::Last(time) => format!("The last one is from {}", format::when(time, unix_time())),
    };
    row("Replays", about, div())
}

/// Tells on the first page that the game is there but does not report yet.
pub fn hint(cx: &App) -> Option<Div> {
    let games = games(cx).read(cx);
    let wanted = games.looked
        && can_connect(cx)
        && prefs(cx).auto_clips.on
        && prefs(cx).auto_clips.cs2.on
        && !prefs(cx).window.cs2_hint_seen;
    wanted.then(|| {
        div()
            .mb(px(18.))
            .px(px(18.))
            .py(px(14.))
            .flex()
            .items_center()
            .gap(px(14.))
            .rounded(theme::PANEL_CORNER)
            .bg(theme::panel())
            .child(icon("plugs-fill", 24., theme::accent()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Counter-Strike 2 can report your kills"),
                    )
                    .child(div().text_color(theme::text_muted()).child(
                        "Connect it once, and aces, multi kills and knife kills are clipped \
                         without a key",
                    )),
            )
            .child(
                Button::new("hint later", "Not now")
                    .quiet()
                    .on_click(|_, _, cx| set_prefs(cx, |s| s.window.cs2_hint_seen = true)),
            )
            .child(
                Button::new("hint connect", "Connect")
                    .icon("plugs-connected-fill")
                    .main()
                    .on_click(|_, _, cx| set_connected(true, cx)),
            )
    })
}

/// Has a page follow changes of this.
pub fn observe<T: 'static>(cx: &mut Context<T>) {
    cx.observe(&games(cx), |_, _, cx| cx.notify()).detach();
}
