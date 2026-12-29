//! The test of what the recorder costs in a real game: starting it, and showing what it found.

use crate::controls::{Button, heading, icon, progress_bar, row};
use crate::store::{prefs_entity, unix_time};
use crate::{format, overlay, recorder, theme};
use gpui::prelude::*;
use gpui::*;
use link::{Impact, Request, Stage};
use std::path::PathBuf;
use std::time::Duration;
use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{HSTRING, PCWSTR, w};

/// Someone may wait this long before they start a game, and the test this long for the next step.
const WAITING: Duration = Duration::from_secs(50 * 60);
const STEP: Duration = Duration::from_secs(90);

#[derive(Default)]
pub struct Cost {
    found: Option<Impact>,
    watching: Option<Task<()>>,
}

struct Handle(Entity<Cost>);

impl Global for Handle {}

fn cost(cx: &App) -> Entity<Cost> {
    cx.global::<Handle>().0.clone()
}

/// The test runs as a process of its own, and writes down here how far it is.
fn file(cx: &App) -> PathBuf {
    prefs_entity(cx).read(cx).beside("cost.json")
}

pub fn install(cx: &mut App) {
    let entity = cx.new(|_| Cost::default());
    cx.set_global(Handle(entity));
    look(cx);
}

/// Has a page follow changes of this.
pub fn observe<T: 'static>(cx: &mut Context<T>) {
    cx.observe(&cost(cx), |_, _, cx| cx.notify()).detach();
}

/// Reads what the test has written, unless that was cut off long ago.
fn read(file: &PathBuf) -> Option<Impact> {
    let found: Impact = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let written = std::fs::metadata(file).and_then(|m| m.modified()).ok()?;
    let age = written.elapsed().unwrap_or_default();
    let stale = match found.stage {
        Stage::Waiting => age > WAITING,
        Stage::Running => age > STEP,
        Stage::Done | Stage::Failed(_) => false,
    };
    (!stale).then_some(found)
}

/// Follows a test for as long as it runs.
fn look(cx: &mut App) {
    let file = file(cx);
    let entity = cost(cx);
    entity.update(cx, |cost, cx| {
        cost.watching = Some(cx.spawn(async move |cost, cx| {
            loop {
                let place = file.clone();
                let found = cx.background_executor().spawn(async move { read(&place) });
                let found = found.await;
                let goes_on = found
                    .as_ref()
                    .is_some_and(|f| matches!(f.stage, Stage::Waiting | Stage::Running));
                let told = cost.update(cx, |cost, cx| {
                    if cost.found != found {
                        cost.found = found;
                        cx.notify();
                    }
                });
                if told.is_err() || !goes_on {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        }));
    });
}

/// Starts the test. Windows asks whether it may, because only administrators get to know what a
/// game shows and when.
fn start(cx: &mut App) {
    #[cfg(feature = "testing")]
    if crate::testing::is_hidden() {
        return;
    }
    let file = file(cx);
    let _ = std::fs::remove_file(&file);
    let program = HSTRING::from(recorder::program().as_os_str());
    let arguments = HSTRING::from(format!(
        "--impact \"{}\" {}",
        file.display(),
        recorder::PIPE
    ));
    let mut how = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut how) }.is_err() {
        return overlay::note("info-fill", "Without permission, there is no test", cx);
    }
    cost(cx).update(cx, |cost, cx| {
        cost.found = Some(Impact::default());
        cx.notify();
    });
    // The first words of the test take a moment.
    let timer = cx.background_executor().timer(Duration::from_secs(2));
    cx.spawn(async move |cx| {
        timer.await;
        cx.update(look);
    })
    .detach();
}

/// "−1.2%"
fn percent(value: f32) -> String {
    let sign = if value < -0.05 {
        "−"
    } else if value > 0.05 {
        "+"
    } else {
        "±"
    };
    format!("{sign}{:.1}%", value.abs())
}

fn result(found: &Impact) -> Div {
    let tile = |value: (f32, f32, f32), name: &'static str| {
        let (mean, low, high) = value;
        let color = if mean > -1.5 {
            theme::green()
        } else if mean > -3.5 {
            theme::accent()
        } else {
            theme::red()
        };
        div()
            .flex_1()
            .p(px(18.))
            .rounded(theme::PANEL_CORNER)
            .bg(theme::panel())
            .child(
                heading(percent(mean))
                    .text_size(px(26.))
                    .line_height(px(32.))
                    .text_color(color),
            )
            .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::text_muted())
                    .child(format!(
                        "Most likely between {} and {}",
                        percent(low),
                        percent(high)
                    )),
            )
    };
    div()
        .flex()
        .gap(px(12.))
        .child(tile(found.average, "Pictures per second"))
        .child(tile(found.lows, "In the slowest moments"))
}

/// The part of the page about performance.
pub fn section(cx: &App) -> Div {
    let found = cost(cx).read(cx).found.clone();
    let begin = |label: &'static str| {
        Button::new("cost start", label)
            .icon("gauge-fill")
            .on_click(|_, _, cx| start(cx))
    };
    let panel = |line: Div| {
        div()
            .rounded(theme::PANEL_CORNER)
            .bg(theme::panel())
            .child(line)
    };
    let about = "While you play, it is switched on and off in random order for four minutes, and \
                 Windows tells how many pictures your game shows. Windows asks for permission once";
    let body = match found.as_ref().map(|f| (&f.stage, f)) {
        None => panel(row("Test it in your game", about, begin("Test").main())),
        Some((Stage::Failed(problem), _)) => panel(row(
            "The test did not work",
            problem.clone(),
            begin("Try again"),
        )),
        Some((Stage::Waiting, _)) => panel(row(
            "Waiting for your game",
            "Play as usual. It begins once you have been in the game for a minute",
            Button::new("cost stop", "Cancel")
                .on_click(|_, _, cx| recorder::ask(cx, &Request::CancelImpact)),
        )),
        Some((Stage::Running, found)) => panel(
            row(
                format!("Measuring in {}", found.game),
                format!("{} of {} parts are done", found.done, found.all),
                Button::new("cost stop", "Cancel")
                    .on_click(|_, _, cx| recorder::ask(cx, &Request::CancelImpact)),
            )
            .pb(px(16.)),
        )
        .child(
            div()
                .px(px(18.))
                .pb(px(18.))
                .child(progress_bar(found.done as f32 / found.all.max(1) as f32)),
        ),
        Some((Stage::Done, found)) => div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(result(found))
            .child(panel(row(
                format!(
                    "{}, {}",
                    found.game,
                    format::when(found.when, unix_time()).to_lowercase()
                ),
                format!(
                    "{:.0} pictures per second with the recorder, {:.0} without it",
                    found.with, found.without
                ),
                begin("Test again"),
            ))),
    };
    div()
        .mt(px(26.))
        .child(
            div()
                .mb(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon("gauge-fill", 18., theme::text_muted()))
                .child(heading("What it costs in your game")),
        )
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::percent;

    #[test]
    fn writes_changes_with_a_sign() {
        assert_eq!(percent(-1.23), "−1.2%");
        assert_eq!(percent(0.4), "+0.4%");
        assert_eq!(percent(-0.01), "±0.0%");
    }
}
