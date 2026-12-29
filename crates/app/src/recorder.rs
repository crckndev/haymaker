//! The connection to the recorder, which is a program of its own: its state, and what it saved.

use crate::overlay::{self, Entry};
use crate::store::{prefs, set_prefs, store};
use crate::{exports, format, shell, theme};
use futures::StreamExt;
use gpui::*;
use library::{Game, Kind, Marker, NewClip, NewMatch, Outcome, Track, TrackKind};
use link::{Client, ClipInfo, Event, Request, State, Status as Told};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW,
};
use windows::core::{HSTRING, w};

/// The name that the recorder listens to.
pub const PIPE: &str = "haymaker";

#[derive(Default)]
pub struct Recorder {
    client: Option<Client>,
    told: Option<Told>,
    /// When that was, so a running recording can be counted on.
    since: Option<Instant>,
    /// The user has turned it off, so it is not started again.
    off: bool,
    microphones: Vec<(String, String)>,
    /// What was said last, how sure that is, and whether it counts as a command.
    heard: Option<(String, f32, bool)>,
}

struct Handle(Entity<Recorder>);

impl Global for Handle {}

/// How the recorder is reached. Tests have one of their own.
#[derive(Clone)]
pub struct Reach {
    pub pipe: String,
    /// Start the recorder if it is not running.
    pub start: bool,
    pub settings: PathBuf,
}

impl Global for Reach {}

pub fn recorder(cx: &App) -> Entity<Recorder> {
    cx.global::<Handle>().0.clone()
}

/// What the window shows about the recorder.
#[derive(Clone, Default)]
pub struct Status {
    told: Option<Told>,
    since: Option<Instant>,
}

impl Status {
    pub fn look(&self) -> (&'static str, Hsla) {
        match &self.told {
            Some(told) if told.recording_ms.is_some() => ("record-fill", theme::red()),
            Some(told) => match told.state {
                State::Waiting => ("game-controller-fill", theme::text_muted()),
                State::Replay if told.desktop => ("monitor-fill", theme::green()),
                State::Replay => ("broadcast-fill", theme::green()),
                State::Paused => ("pause-fill", theme::text_muted()),
                State::Trouble => ("warning-circle-fill", theme::red()),
            },
            None => ("game-controller-fill", theme::text_faint()),
        }
    }

    /// Whether a game is running that is being recorded.
    pub fn is_playing(&self) -> bool {
        self.told.as_ref().is_some_and(|t| t.game.is_some())
    }

    /// Whether something can be saved.
    pub fn is_ready(&self) -> bool {
        self.told.as_ref().is_some_and(|t| t.state == State::Replay)
    }

    pub fn is_recording(&self) -> bool {
        self.told.as_ref().is_some_and(|t| t.recording_ms.is_some())
    }

    pub fn is_paused(&self) -> bool {
        self.told.as_ref().is_some_and(|t| t.state == State::Paused)
    }

    pub fn is_muted(&self) -> bool {
        self.told.as_ref().is_some_and(|t| t.mic_muted)
    }

    /// Clips that are saved but not in the library yet.
    pub fn waiting(&self) -> u32 {
        self.told.as_ref().map_or(0, |t| t.waiting)
    }

    pub fn text(&self) -> String {
        let Some(told) = &self.told else {
            return "Recorder is off".into();
        };
        if let Some(ms) = told.recording_ms {
            let more = self
                .since
                .map_or(0, |since| since.elapsed().as_millis() as u64);
            return format!("Recording {}", format::length((ms + more) as u32));
        }
        match told.state {
            State::Waiting => "Waiting for a game".into(),
            State::Replay if told.desktop => "Clipping your desktop".into(),
            State::Replay => told.game.clone().unwrap_or_else(|| "Ready".into()),
            State::Paused => "Paused".into(),
            State::Trouble => "Not recording".into(),
        }
    }

    pub fn about(&self) -> String {
        let Some(told) = &self.told else {
            return "Click to turn the recorder on".into();
        };
        match told.state {
            State::Waiting => "Start a game, and the last minutes are kept from then on".into(),
            State::Replay => format!(
                "The last {} can be saved",
                format::length(told.kept_ms as u32)
            ),
            State::Paused => "Nothing is recorded until you go on".into(),
            State::Trouble => told.trouble.clone().unwrap_or_default(),
        }
    }

    /// Icon, value and name of everything worth knowing about its work.
    pub fn numbers(&self) -> Vec<(&'static str, String, &'static str)> {
        let Some(told) = &self.told else {
            return Vec::new();
        };
        let mut numbers = vec![
            ("memory-fill", format!("{:.0} MB", told.memory), "Memory"),
            (
                "cpu-fill",
                format!("{:.2}%", told.processor),
                "Of the processor",
            ),
        ];
        if told.fps > 0 {
            numbers.push((
                "frame-corners",
                format!("{}p{}", told.size.0.min(told.size.1), told.fps),
                "Picture",
            ));
            numbers.push((
                "film-strip-fill",
                told.dropped.to_string(),
                "Pictures left out",
            ));
            numbers.push(("graphics-card-fill", told.encoder.clone(), "Encoder"));
            numbers.push((
                "clock-counter-clockwise",
                format::length(told.kept_ms as u32),
                "Kept to clip from",
            ));
        }
        numbers
    }
}

pub fn status(cx: &App) -> Status {
    let recorder = recorder(cx).read(cx);
    Status {
        told: recorder.told.clone(),
        since: recorder.since,
    }
}

pub fn ask(cx: &App, request: &Request) {
    if let Some(client) = &recorder(cx).read(cx).client {
        client.send(request);
    }
}

/// Looks for the recorder from now on, starts it if it is not there, and listens to it.
pub fn connect(cx: &mut App) {
    let entity = cx.new(|_| Recorder::default());
    cx.set_global(Handle(entity.clone()));
    let mics = cx
        .background_executor()
        .spawn(async { sound::microphones().unwrap_or_default() });
    let known = entity.downgrade();
    cx.spawn(async move |cx| {
        let found = mics.await.into_iter().map(|m| (m.id, m.name)).collect();
        let _ = known.update(cx, |recorder, cx| {
            recorder.microphones = found;
            cx.notify();
        });
    })
    .detach();
    // Clips that were saved while the window was closed.
    look_for_clips(cx);
    let Some(reach) = cx.try_global::<Reach>().cloned() else {
        return;
    };
    let recorder = entity.downgrade();
    cx.spawn(async move |cx| {
        let mut started: Option<Instant> = None;
        loop {
            let (send, mut events) = futures::channel::mpsc::unbounded();
            let pipe = reach.pipe.clone();
            let connecting = cx.background_executor().spawn(async move {
                Client::connect(&pipe, move |event: Option<Event>| {
                    let _ = send.unbounded_send(event);
                })
            });
            if let Ok(client) = connecting.await {
                client.send(&Request::Hello);
                if recorder.update(cx, |r, _| r.client = Some(client)).is_err() {
                    return;
                }
                while let Some(Some(event)) = events.next().await {
                    if recorder.update(cx, |r, cx| r.heard(event, cx)).is_err() {
                        return;
                    }
                }
                let gone = recorder.update(cx, |r, cx| {
                    (r.client, r.told, r.since) = (None, None, None);
                    cx.notify();
                });
                if gone.is_err() {
                    return;
                }
            } else {
                let Ok(off) = recorder.update(cx, |r, _| r.off) else {
                    return;
                };
                let again = started.is_none_or(|since| since.elapsed() > Duration::from_secs(15));
                if reach.start && !off && again {
                    started = Some(Instant::now());
                    start(&reach.settings);
                }
            }
            cx.background_executor()
                .timer(Duration::from_millis(700))
                .await;
        }
    })
    .detach();
}

/// The recorder's program, next to this one.
pub fn program() -> PathBuf {
    std::env::current_exe()
        .unwrap_or_default()
        .with_file_name("engine.exe")
}

fn start(settings: &Path) {
    let _ = Command::new(program())
        .arg("--settings")
        .arg(settings)
        .spawn();
}

impl Recorder {
    fn heard(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Status(told) => {
                // The desktop is not a game, and makes room for one.
                let waited = |t: &Told| t.state == State::Waiting || t.desktop;
                let begins = self.told.as_ref().is_some_and(waited)
                    && told.state == State::Replay
                    && !told.desktop;
                (self.told, self.since) = (Some(told), Some(Instant::now()));
                if begins {
                    cx.defer(close_for_game);
                }
            }
            Event::Saved(info) => {
                let text = format!("{} is in your library", info.title);
                let added = store(cx).update(cx, |s, cx| s.add_clips(&[*info], cx));
                if added > 0 {
                    cx.defer(move |cx| {
                        overlay::note("check-circle-fill", text, cx);
                        make_room(cx);
                    });
                }
            }
            Event::Failed(problem) => {
                cx.defer(move |cx| {
                    overlay::note(
                        "warning-circle-fill",
                        format!("A clip could not be saved: {problem}"),
                        cx,
                    )
                });
            }
            Event::Heard(text, sure, counts) => self.heard = Some((text, sure, counts)),
            Event::Marked | Event::CancelImpact => {}
        }
        cx.notify();
    }
}

/// The window costs memory that a game could use.
fn close_for_game(cx: &mut App) {
    // The panel over a game is there because of the game.
    let is_panel = !shell::is_open(cx);
    let wanted = prefs(cx).window.close_for_games && !exports::is_busy(cx) && !is_panel;
    #[cfg(feature = "testing")]
    let wanted = wanted && !crate::testing::is_hidden();
    if wanted {
        cx.quit();
    }
}

/// Tells the recorder that the settings file has changed.
pub fn settings_changed(cx: &mut App) {
    ask(cx, &Request::Reload);
}

pub fn heard(cx: &App) -> Option<(String, f32, bool)> {
    recorder(cx).read(cx).heard.clone()
}

/// Listens for commands for half a minute, to try them out.
pub fn try_voice(cx: &mut App) {
    recorder(cx).update(cx, |recorder, cx| {
        recorder.heard = None;
        cx.notify();
    });
    ask(cx, &Request::TryVoice);
}

pub fn microphones(cx: &App) -> Vec<(String, String)> {
    recorder(cx).read(cx).microphones.clone()
}

pub fn turn_on(cx: &mut App) {
    recorder(cx).update(cx, |r, _| r.off = false);
    if let Some(reach) = cx.try_global::<Reach>().filter(|reach| reach.start) {
        start(&reach.settings);
    }
}

/// A name for a screen that people recognize.
pub fn screen_name(screen: &gpu::Screen, all: &[gpu::Screen]) -> String {
    let main = all.iter().find(|s| s.main).map_or(0, |s| s.corner.0);
    let side = if screen.main {
        "Main screen"
    } else if screen.corner.0 < main {
        "Left screen"
    } else if screen.corner.0 > main {
        "Right screen"
    } else {
        "Other screen"
    };
    format!("{side}, {}×{}", screen.size.0, screen.size.1)
}

/// Starts or stops keeping the last minutes of a screen.
fn clip_desktop(on: bool, screen: Option<String>, cx: &mut App) {
    set_prefs(cx, move |s| {
        s.recording.desktop = on;
        if screen.is_some() {
            s.recording.screen = screen;
        }
    });
    let recording = &prefs(cx).recording;
    let text = match (on, prefs(cx).keys.clip) {
        (false, _) => "Your desktop is not recorded any more".into(),
        (true, Some(key)) => format!(
            "{key} now saves the last {} of your desktop",
            format::seconds(recording.clip)
        ),
        (true, None) => "The last minutes of your desktop are kept".into(),
    };
    overlay::note(if on { "monitor-fill" } else { "monitor-bold" }, text, cx);
}

/// Clipping a whole screen while no game runs.
fn desktop(cx: &App) -> Vec<Entry> {
    let recording = &prefs(cx).recording;
    let (on, chosen) = (recording.desktop, recording.screen.clone());
    let stop = || {
        Entry::new("Stop clipping my desktop", |_, cx| {
            clip_desktop(false, None, cx);
        })
        .icon("stop")
    };
    let screens = gpu::screens();
    if screens.len() < 2 {
        let start = Entry::new("Clip my desktop", |_, cx| clip_desktop(true, None, cx));
        return vec![if on { stop() } else { start.icon("monitor") }];
    }
    let known = screens.iter().any(|s| Some(&s.id) == chosen.as_ref());
    let mut entries = vec![Entry::heading("Clip my desktop")];
    // The main one first, because it is what most people want.
    let sorted = screens.iter().filter(|s| s.main);
    let sorted = sorted.chain(screens.iter().filter(|s| !s.main));
    for screen in sorted {
        let own = Some(&screen.id) == chosen.as_ref() || !known && screen.main;
        let id = screen.id.clone();
        let name = screen_name(screen, &screens);
        entries.push(
            Entry::new(name, move |_, cx| clip_desktop(true, Some(id.clone()), cx))
                .icon("monitor")
                .checked(on && own),
        );
    }
    if on {
        entries.push(stop());
    }
    entries
}

/// What can be done right now, for the menu at the top.
pub fn entries(cx: &App) -> Vec<Entry> {
    let Some(told) = recorder(cx).read(cx).told.clone() else {
        return vec![Entry::new("Turn the recorder on", |_, cx| turn_on(cx)).icon("power")];
    };
    let entry = |label: String, picture: &'static str, request: Request| {
        Entry::new(label, move |_, cx| ask(cx, &request)).icon(picture)
    };
    let mut entries = Vec::new();
    if told.game.is_none() || told.desktop {
        entries.extend(desktop(cx));
        entries.push(Entry::heading(""));
    }
    if matches!(told.state, State::Replay) {
        let lengths = &prefs(cx).recording;
        for seconds in [lengths.clip, lengths.long_clip] {
            entries.push(entry(
                format!("Save the last {}", format::seconds(seconds)),
                "scissors",
                Request::SaveClip { seconds },
            ));
        }
        entries.push(if told.recording_ms.is_some() {
            entry("Stop recording".into(), "stop", Request::StopRecording)
        } else {
            entry("Start recording".into(), "record", Request::StartRecording)
        });
        entries.push(entry(
            "Take a screenshot".into(),
            "camera",
            Request::Screenshot,
        ));
        entries.push(Entry::heading(""));
    }
    let muted = told.mic_muted;
    let microphone = if muted {
        ("Turn the microphone on", "microphone")
    } else {
        ("Turn the microphone off", "microphone-slash")
    };
    entries.push(entry(
        microphone.0.into(),
        microphone.1,
        Request::MuteMic(!muted),
    ));
    let paused = told.state == State::Paused;
    entries.push(entry(
        if paused { "Go on" } else { "Pause" }.into(),
        if paused { "play" } else { "pause" },
        Request::Pause(!paused),
    ));
    entries.push(
        Entry::new("Turn the recorder off", |_, cx| {
            ask(cx, &Request::Quit);
            recorder(cx).update(cx, |r, _| r.off = true);
        })
        .icon("power"),
    );
    entries
}

/// Has Windows start the recorder, not the window, when the user signs in.
pub fn start_with_windows(on: bool) {
    const PLACE: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let name = HSTRING::from(settings::APP_NAME);
    unsafe {
        if on {
            let command: Vec<u16> = format!("\"{}\"", program().display())
                .encode_utf16()
                .chain([0])
                .collect();
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PLACE,
                &name,
                REG_SZ.0,
                Some(command.as_ptr().cast()),
                command.len() as u32 * 2,
            );
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, PLACE, &name);
        }
    }
}

/// Whether Counter-Strike 2 has reported something since it was started.
pub fn hears_cs2(cx: &App) -> bool {
    recorder(cx).read(cx).told.as_ref().is_some_and(|t| t.cs2)
}

// ---------------------------------------------------------------- clips on their way in

/// Adds clips that are in the folder but not in the list.
fn look_for_clips(cx: &mut App) {
    let all = store(cx).read(cx);
    let Some(folder) = all.folder().map(PathBuf::from) else {
        return;
    };
    // What happened to a match may have been written down after its clips were added.
    let fresh = crate::store::unix_time() - 2 * 86_400;
    let shown = all
        .clips()
        .filter(|(_, clip)| clip.created < fresh)
        .map(|(_, clip)| clip.file.clone());
    let known: HashSet<PathBuf> = shown
        .chain(all.trashed.iter().map(|t| t.clip.file.clone()))
        .collect();
    let found = cx.background_executor().spawn(async move {
        let mut found = Vec::new();
        for place in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            for entry in std::fs::read_dir(place.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                let file = entry.path();
                if file.extension().is_none_or(|end| end != "json") {
                    continue;
                }
                let video = ["mp4", "jpg"]
                    .map(|end| file.with_extension(end))
                    .into_iter()
                    .find(|v| v.is_file());
                if let Some(video) = video.filter(|v| !known.contains(v)) {
                    found.extend(ClipInfo::load(&video));
                }
            }
        }
        found.sort_by_key(|info| info.created);
        found
    });
    cx.spawn(async move |cx| {
        let found = found.await;
        if !found.is_empty() {
            cx.update(|cx| {
                let added = store(cx).update(cx, |s, cx| s.add_clips(&found, cx));
                if added > 0 {
                    overlay::note(
                        "film-strip-fill",
                        format!(
                            "{} since you were here last",
                            format::count(added, "new clip")
                        ),
                        cx,
                    );
                }
                make_room(cx);
            });
        }
    })
    .detach();
}

/// Moves the oldest clips to the trash when the folder has grown beyond its limit, and deletes
/// what has been in the trash the longest. Favorites and clips in albums stay.
fn make_room(cx: &mut App) {
    let limit = u64::from(prefs(cx).storage.limit) * 1_000_000_000;
    if limit > 0 {
        store(cx).update(cx, |s, cx| s.make_room(limit, cx));
    }
}

/// Reads a description in the form that the library takes.
pub fn with_description<T>(
    info: &ClipInfo,
    bytes: u64,
    act: impl FnOnce(&NewMatch, &NewClip) -> T,
) -> T {
    let markers: Vec<Marker> = info
        .markers
        .iter()
        .map(|m| Marker {
            at_ms: m.at_ms,
            label: m.label.clone(),
        })
        .collect();
    let tracks: Vec<Track> = info
        .tracks
        .iter()
        .enumerate()
        .map(|(stream, track)| Track {
            kind: match track.kind {
                link::TrackKind::Mix => TrackKind::Mix,
                link::TrackKind::Game => TrackKind::Game,
                link::TrackKind::Voice => TrackKind::Voice,
                link::TrackKind::Mic => TrackKind::Mic,
            },
            name: track.name.clone(),
            stream: stream as u32,
            muted: false,
            volume: 1.,
        })
        .collect();
    let found = NewMatch {
        game: Game::from_key(&info.game),
        map: info.map.as_deref(),
        outcome: info.outcome.map(|outcome| match outcome {
            link::Outcome::Won => Outcome::Won,
            link::Outcome::Lost => Outcome::Lost,
            link::Outcome::Draw => Outcome::Draw,
        }),
        score: info.score,
        started: info.session_started,
        session: Some(&info.session),
    };
    let clip = NewClip {
        title: &info.title,
        detail: info.detail.as_deref(),
        weapon: info.weapon.as_deref(),
        file: &info.file,
        length_ms: info.length_ms,
        size: info.size,
        markers: &markers,
        tracks: &tracks,
        kind: match info.kind {
            link::Kind::Saved => Kind::Saved,
            link::Kind::Auto => Kind::Auto,
            link::Kind::Recording => Kind::Recording,
            link::Kind::Whole => Kind::Whole,
            link::Kind::Screenshot => Kind::Screenshot,
        },
        created: info.created,
        fps: info.fps,
        bytes,
    };
    act(&found, &clip)
}
