//! Decides what happens when: a game starts, a key is pressed, a clip is ready to be finished.
//! Everything here runs on one thread that sleeps until Windows has news.

mod auto;

pub use auto::read_replay;

use crate::draw::Painter;
use crate::games::{Game, game_of};
use crate::keys::{Action, KeyWatch};
use crate::note::{Look, Note};
use crate::pack::Order;
use crate::record::{Options, Session, Shot, lock};
use crate::segments::Store;
use crate::tray::{Line, Tray};
use crate::voice::{Spoken, Voice};
use crate::{Arguments, usage};
use auto::{Auto, Heard, reach};
use capture::clock_now;
use link::{ClipInfo, Event, Kind, MarkInfo, Request, Server, State, Status};
use settings::{ClipSound, KeepIn, Settings};
use std::cell::RefCell;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, w};

/// Messages to the hidden window.
const NEWS: u32 = WM_APP + 1;
const ICON: u32 = WM_APP + 2;
/// Timers.
const SECOND: usize = 1;
const NOTE: usize = 2;
const HOLD: usize = 3;
const LOOK: usize = 4;
const AGAIN: usize = 5;
const REST: usize = 6;
const TRY: usize = 7;

/// How long the clip key has to be held for a long clip.
const HELD: Duration = Duration::from_millis(450);

const YELLOW: u32 = 0xff_d21f;
const RED: u32 = 0xff_5257;
const GREEN: u32 = 0x45_d483;
const GRAY: u32 = 0x8a_909c;

/// What other threads tell this one.
enum News {
    Asked(Request),
    /// A clip is finished, or why it is not.
    Packed(u64, Result<ClipInfo, String>),
    Shot(Result<ClipInfo, String>),
    Auto(Heard),
    Said(Spoken),
}

/// Lets other threads tell the desk something.
#[derive(Clone)]
struct Post(Sender<News>, isize);

impl Post {
    fn send(&self, news: News) {
        let _ = self.0.send(news);
        let _ = unsafe { PostMessageW(Some(HWND(self.1 as *mut _)), NEWS, WPARAM(0), LPARAM(0)) };
    }
}

/// Where clips come from.
#[derive(Clone)]
struct Origin {
    /// Short name of the game, and the one that people know.
    key: String,
    name: String,
    /// The name that all clips share that are not from a certain match, and the time when the
    /// game was started, in seconds since 1970.
    id: String,
    started: i64,
}

struct Playing {
    game: Game,
    origin: Origin,
    session: Option<Session>,
    process: HANDLE,
    /// A recording without a set length: where it goes, its pin, its first picture and its start.
    recording: Option<(Arc<Mutex<Store>>, u32, u64, Instant)>,
    /// Moments that were marked by hand or found, on the performance counter.
    marks: Vec<(i64, String)>,
}

/// What the desktop is called where games have their names.
const DESKTOP: &str = "Desktop";

impl Playing {
    fn is_desktop(&self) -> bool {
        self.game.window == 0
    }

    fn mark(&mut self, time: i64, word: String) {
        self.marks.push((time, word));
        if self.marks.len() > 2000 {
            self.marks.remove(0);
        }
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        // The threads end first, then the process may be forgotten.
        self.session = None;
        let _ = unsafe { CloseHandle(self.process) };
    }
}

/// A clip that is saved, but not a video file yet.
struct Waiting {
    id: u64,
    store: Arc<Mutex<Store>>,
    pin: u32,
    order: Order,
    /// Marks that are placed once it is clear with which picture the clip begins.
    marks: Vec<(i64, String)>,
    /// The pictures that are needed to make it. More than the clip itself if its exact place
    /// has to be found first.
    needed: (u64, u64),
}

/// A clip that was saved since the program started.
struct Made {
    id: u64,
    session: String,
    /// On the performance counter.
    from: i64,
    to: i64,
    by_hand: bool,
    file: PathBuf,
    /// The file is there.
    done: bool,
}

pub struct Desk {
    window: HWND,
    arguments: Arguments,
    settings: Settings,
    library: PathBuf,
    playing: Option<Playing>,
    auto: Auto,
    waiting: Vec<Waiting>,
    made: Vec<Made>,
    /// The clip that a child process is finishing.
    packing: Option<u64>,
    /// Finish clips also while the game is in front.
    hurry: bool,
    next_id: u64,
    server: Option<Server>,
    post: Post,
    news: Receiver<News>,
    tray: Option<Tray>,
    keys: Option<KeyWatch>,
    /// Since when the clip key is down.
    held: Option<Instant>,
    note: Option<Note>,
    /// The panel over the game, which is a program of its own.
    panel: Option<Child>,
    voice: Option<Voice>,
    /// Someone tries out the voice commands, so nothing is done.
    trying: bool,
    paused: bool,
    /// Nothing is recorded for a moment, because someone measures what that is worth.
    resting: bool,
    mic_muted: bool,
    /// How often a new window is still looked at, in case it is a game that is starting.
    looks: u32,
    /// A game was recorded, and since when there is nothing left to do.
    used: bool,
    idle: Option<Instant>,
    usage: usage::Usage,
    last: Option<Status>,
    explorer: u32,
    _painter: Painter,
}

thread_local! {
    static DESK: RefCell<Option<Desk>> = const { RefCell::new(None) };
}

/// Runs something with the desk, unless it is in the middle of something itself.
fn with(act: impl FnOnce(&mut Desk)) {
    DESK.with(|desk| {
        if let Ok(mut desk) = desk.try_borrow_mut()
            && let Some(desk) = desk.as_mut()
        {
            act(desk);
        }
    });
}

unsafe extern "system" fn on_message(
    window: HWND,
    message: u32,
    wide: WPARAM,
    long: LPARAM,
) -> LRESULT {
    match message {
        NEWS => with(Desk::hear_news),
        WM_TIMER => with(|desk| desk.timer(wide.0)),
        WM_HOTKEY => {
            if let Some(action) = KeyWatch::action(wide.0) {
                with(|desk| desk.act(action));
            }
        }
        ICON => {
            let what = long.0 as u32;
            if what == WM_LBUTTONUP {
                with(|desk| drop(desk.open_window(&[])));
            } else if what == WM_MBUTTONUP {
                with(|desk| desk.save_clip(desk.settings.recording.clip, false));
            } else if what == WM_RBUTTONUP {
                with(Desk::show_menu);
            }
        }
        WM_ENDSESSION | WM_CLOSE => unsafe { PostQuitMessage(0) },
        other => {
            let mut known = false;
            with(|desk| {
                if other == desk.explorer {
                    known = true;
                    if let Some(tray) = &mut desk.tray {
                        tray.add_again(ICON);
                    }
                    desk.tell();
                }
            });
            if !known {
                return unsafe { DefWindowProcW(window, message, wide, long) };
            }
        }
    }
    LRESULT(0)
}

unsafe extern "system" fn on_foreground(
    _: HWINEVENTHOOK,
    _: u32,
    window: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    with(|desk| {
        desk.looks = 6;
        desk.look_at(window);
        desk.pack_next();
    });
}

/// Runs until the user ends it.
pub fn run(arguments: Arguments) -> gpu::Result<()> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            lpszClassName: w!("HaymakerDesk"),
            ..Default::default()
        };
        RegisterClassW(&class);
        // A window that is never shown. Message-only windows would not hear that the Explorer
        // has started anew.
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("HaymakerDesk"),
            w!("Haymaker"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )?;
        let (send, news) = channel();
        let post = Post(send, window.0 as isize);
        let asked = post.clone();
        let server = Server::start(&arguments.pipe, move |request| {
            asked.send(News::Asked(request))
        })?;
        let settings = Settings::load(&arguments.settings);
        let library = arguments
            .library
            .clone()
            .unwrap_or_else(|| settings.storage.folder());
        let mut desk = Desk {
            window,
            tray: (!arguments.no_tray).then(|| Tray::new(window, ICON)),
            arguments,
            settings,
            library,
            playing: None,
            auto: Auto::default(),
            waiting: Vec::new(),
            made: Vec::new(),
            packing: None,
            hurry: false,
            next_id: 0,
            server: Some(server),
            post,
            news,
            keys: None,
            held: None,
            note: None,
            panel: None,
            voice: None,
            trying: false,
            paused: false,
            resting: false,
            mic_muted: false,
            looks: 0,
            used: false,
            idle: None,
            usage: usage::Usage::new(),
            last: None,
            explorer: RegisterWindowMessageW(w!("TaskbarCreated")),
            _painter: Painter::start(),
        };
        desk.rescue();
        desk.tell();
        let given = desk.arguments.window.map(|window| HWND(window as *mut _));
        desk.look_at(given.unwrap_or_else(|| GetForegroundWindow()));
        desk.start_desktop();
        DESK.with(|slot| *slot.borrow_mut() = Some(desk));
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        usage::give_back_memory();
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        let _ = UnhookWinEvent(hook);
        // Clips that are still waiting get their file before the program ends.
        let desk = DESK.with(|slot| slot.borrow_mut().take());
        if let Some(mut desk) = desk {
            desk.end_game();
            desk.finish_all();
        }
    }
    Ok(())
}

fn unix_time() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_secs() as i64)
}

/// A name for a file from the date and the time.
fn stamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// A folder name that Windows accepts.
fn folder_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "\\/:*?\"<>|".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = clean.trim_matches('.').trim();
    let devices = ["con", "prn", "aux", "nul"];
    if clean.is_empty() || devices.contains(&clean.to_lowercase().as_str()) {
        "Game".into()
    } else {
        clean.into()
    }
}

fn free_file(folder: &Path, name: &str, end: &str) -> PathBuf {
    let numbered = (2..).map(|n| folder.join(format!("{name} {n}.{end}")));
    let mut all = std::iter::once(folder.join(format!("{name}.{end}"))).chain(numbered);
    // A clip that is still waiting has no file, but its name is taken by its seconds.
    all.find(|file| !file.exists()).unwrap_or_default()
}

impl Desk {
    fn timer_on(&self, id: usize, ms: u32) {
        unsafe { SetTimer(Some(self.window), id, ms, None) };
    }

    fn timer_off(&self, id: usize) {
        let _ = unsafe { KillTimer(Some(self.window), id) };
    }

    fn timer(&mut self, id: usize) {
        match id {
            SECOND => self.every_second(),
            NOTE => match self.note.as_ref().and_then(Note::step) {
                Some(wait) => self.timer_on(NOTE, wait),
                None => {
                    self.note = None;
                    self.timer_off(NOTE);
                }
            },
            HOLD => self.check_held(),
            LOOK => {
                let pressed = self.keys.as_mut().map(KeyWatch::look).unwrap_or_default();
                pressed.into_iter().for_each(|action| self.act(action));
            }
            TRY => {
                self.timer_off(TRY);
                self.trying = false;
                self.listen_again();
            }
            REST => {
                self.timer_off(REST);
                self.rest(false);
            }
            AGAIN => {
                self.timer_off(AGAIN);
                self.look_at(unsafe { GetForegroundWindow() });
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ games

    /// Checks whether a window in front is a game.
    fn look_at(&mut self, window: HWND) {
        let found = game_of(window, &self.settings);
        let Some(game) = found else {
            // Games often open something small first, and grow a few seconds later.
            if self.looks > 0 && self.playing.is_none() {
                self.looks -= 1;
                self.timer_on(AGAIN, 1500);
            }
            return;
        };
        self.looks = 0;
        match &mut self.playing {
            Some(playing) if playing.game.process == game.process => {
                // The same game in another window, for example after a change of the resolution.
                if playing.game.window != game.window {
                    playing.game = game;
                    playing.session = None;
                    self.start_session();
                }
            }
            // Nobody wants a recording of the desktop to end because of a game.
            Some(playing) if playing.is_desktop() && playing.recording.is_some() => {}
            // Another game goes first only once the one before has ended.
            Some(playing)
                if !playing.is_desktop()
                    && unsafe { WaitForSingleObject(playing.process, 0) } == WAIT_TIMEOUT => {}
            _ => {
                self.end_game();
                self.start_game(game);
            }
        }
    }

    /// Keeps the last minutes of a screen while no game runs, if that is wanted.
    fn start_desktop(&mut self) {
        if self.settings.recording.desktop && self.playing.is_none() {
            self.start_game(Game {
                window: 0,
                // This program is there for as long as the desktop is recorded.
                process: std::process::id(),
                program: String::new(),
                key: DESKTOP.into(),
                name: DESKTOP.into(),
            });
        }
    }

    fn start_game(&mut self, game: Game) {
        let Ok(process) = (unsafe {
            OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                game.process,
            )
        }) else {
            return;
        };
        let started = unix_time();
        let name = folder_name(&game.key).replace(' ', "-").to_lowercase();
        let origin = Origin {
            key: game.key.clone(),
            name: game.name.clone(),
            id: format!("{name}-{started}"),
            started,
        };
        self.playing = Some(Playing {
            game,
            origin,
            session: None,
            process,
            recording: None,
            marks: Vec::new(),
        });
        self.hurry = false;
        self.used = true;
        self.keys = Some(KeyWatch::new(
            self.window,
            &self.settings.keys,
            &self.settings.pad,
        ));
        if self.keys.as_ref().is_some_and(KeyWatch::has_to_look) {
            self.timer_on(LOOK, 33);
        }
        self.start_session();
        self.begin_auto();
        self.listen_again();
        self.timer_on(SECOND, 1000);
        self.tell();
    }

    fn buffer(&self) -> PathBuf {
        self.settings
            .storage
            .buffer
            .clone()
            .unwrap_or_else(|| self.library.join("buffer"))
    }

    fn start_session(&mut self) {
        let buffer = self.buffer();
        let loud = self.wants_loud().then(|| {
            let post = self.post.clone();
            Arc::new(move |time| post.send(News::Auto(Heard::Loud(time)))) as crate::record::Loud
        });
        let Some(playing) = &mut self.playing else {
            return;
        };
        let recording = &self.settings.recording;
        let rule = recording
            .games
            .iter()
            .find(|r| r.program.eq_ignore_ascii_case(&playing.game.program));
        let quality = rule.and_then(|r| r.quality).unwrap_or(recording.quality);
        let desktop = playing.is_desktop().then(|| recording.screen.clone());
        let options = Options {
            desktop,
            window: playing.game.window,
            process: playing.game.process,
            height: quality.height(),
            fps: rule
                .and_then(|r| r.fps)
                .unwrap_or(recording.fps)
                .clamp(15, 240),
            bitrate: rule
                .and_then(|r| r.bitrate)
                .unwrap_or(recording.bitrate)
                .clamp(1, 200)
                * 1_000_000,
            encoder: recording.encoder,
            cursor: recording.cursor,
            sound: self.settings.sound.clone(),
            // A new folder every time, because the one before may still be needed.
            folder: buffer.join(format!(
                "{}-{}",
                playing.origin.id,
                clock_now() / 10_000_000
            )),
            kept: if recording.replay {
                recording.kept.max(recording.long_clip + 10)
            } else {
                20
            },
            in_memory: recording.keep_in == KeepIn::Memory,
            loud,
        };
        let session = Session::start(options);
        session
            .shared
            .mic_muted
            .store(self.mic_muted, std::sync::atomic::Ordering::Relaxed);
        session.shared.paused.store(
            self.paused || self.resting,
            std::sync::atomic::Ordering::Relaxed,
        );
        playing.session = Some(session);
    }

    fn end_game(&mut self) {
        if self.playing.is_none() {
            return;
        }
        if self.playing.as_ref().is_some_and(|p| p.recording.is_some()) {
            self.stop_recording();
        }
        self.end_auto();
        self.playing = None;
        self.listen_again();
        (self.keys, self.held) = (None, None);
        for id in [LOOK, HOLD] {
            self.timer_off(id);
        }
        self.pack_next();
        self.tell();
        usage::give_back_memory();
    }

    fn every_second(&mut self) {
        if let Some(playing) = &self.playing {
            let gone = unsafe { WaitForSingleObject(playing.process, 0) } != WAIT_TIMEOUT;
            if gone {
                self.end_game();
                self.start_desktop();
            }
        } else if self.waiting.is_empty()
            && self.auto.is_done()
            && !self.has_listeners()
            && (!self.used || self.arguments.stay)
        {
            self.timer_off(SECOND);
        }
        self.auto_tick();
        self.start_wanted_recording();
        self.pack_next();
        self.tell();
        self.begin_anew();
    }

    /// Graphics drivers keep much of what they have loaded for a game. A fresh process does not
    /// have any of it, and nothing can pile up from game to game.
    fn begin_anew(&mut self) {
        let panel = self.panel.as_mut().map(|open| open.try_wait());
        let done = self.used
            && !matches!(panel, Some(Ok(None)))
            && self.playing.is_none()
            && self.waiting.is_empty()
            && self.packing.is_none()
            && self.auto.is_done()
            && self.note.is_none();
        if !done || self.arguments.stay {
            self.idle = None;
            return;
        }
        let since = *self.idle.get_or_insert_with(Instant::now);
        if since.elapsed() < Duration::from_secs(8) {
            return;
        }
        let mut arguments: Vec<_> = std::env::args_os().skip(1).collect();
        // From an earlier time.
        if let Some(at) = arguments.iter().position(|a| a == "--after") {
            arguments.drain(at..(at + 2).min(arguments.len()));
        }
        let started = std::env::current_exe().and_then(|own| {
            Command::new(own)
                .args(arguments)
                .args(["--after", &std::process::id().to_string()])
                .stdin(Stdio::null())
                .spawn()
        });
        // Without a successor, this one goes on.
        self.used = false;
        if started.is_ok() {
            unsafe { PostQuitMessage(0) };
        }
    }

    fn has_listeners(&self) -> bool {
        self.server.as_ref().is_some_and(Server::has_clients)
    }

    // ------------------------------------------------------------ what people ask for

    fn act(&mut self, action: Action) {
        match action {
            Action::Clip => {
                // Whether it is a tap or a hold shows a little later.
                self.held = Some(Instant::now());
                self.timer_on(HOLD, 30);
            }
            Action::Bookmark => self.bookmark(),
            Action::Record => {
                if self.playing.as_ref().is_some_and(|p| p.recording.is_some()) {
                    self.stop_recording();
                } else {
                    self.start_recording(true);
                }
            }
            Action::Screenshot => self.screenshot(),
            Action::MuteMic => self.mute_mic(!self.mic_muted),
            Action::Panel => self.toggle_panel(),
        }
    }

    fn check_held(&mut self) {
        let Some(since) = self.held else {
            return self.timer_off(HOLD);
        };
        let long = since.elapsed() >= HELD;
        if !long && self.keys.as_ref().is_some_and(KeyWatch::is_held) {
            return;
        }
        self.held = None;
        self.timer_off(HOLD);
        let recording = &self.settings.recording;
        let seconds = if long {
            recording.long_clip
        } else {
            recording.clip
        };
        self.save_clip(seconds, true);
    }

    /// Starts to listen for commands, or stops, whatever is right now.
    fn listen_again(&mut self) {
        let wanted = self.trying || self.settings.voice.on && self.playing.is_some();
        if !wanted {
            self.voice = None;
        } else if self.voice.is_none() {
            let post = self.post.clone();
            self.voice = Some(Voice::start(
                self.settings.voice.called().to_owned(),
                self.settings.sound.mic_device.clone(),
                move |spoken| post.send(News::Said(spoken)),
            ));
        }
    }

    fn hear_voice(&mut self, spoken: Spoken) {
        let heard = &spoken.heard;
        let counts = heard.counts(self.settings.voice.strict);
        self.broadcast(&Event::Heard(
            heard.text.clone(),
            heard.sure.min(heard.name),
            counts,
        ));
        let Some(command) = heard.command.filter(|_| counts && !self.trying) else {
            return;
        };
        match command {
            voice::Command::Clip(seconds) => {
                let seconds = seconds.unwrap_or(self.settings.recording.clip);
                // Nobody wants to hear the command at the end of the clip.
                self.save_clip_until(seconds, "Saved by voice".into(), Some(spoken.time));
            }
            voice::Command::Mark => self.bookmark(),
            voice::Command::Screenshot => self.screenshot(),
            voice::Command::Record(true) => {
                if self.playing.as_ref().is_some_and(|p| p.recording.is_none()) {
                    self.start_recording(true);
                }
            }
            voice::Command::Record(false) => self.stop_recording(),
            voice::Command::Mute(muted) => self.mute_mic(muted),
        }
    }

    /// `by_key` is for the title: people remember better how they saved something.
    fn save_clip(&mut self, seconds: u32, by_key: bool) {
        let key = self
            .settings
            .keys
            .clip
            .filter(|_| by_key)
            .map(|k| k.to_string());
        let title = key.map_or_else(|| "Saved clip".into(), |key| format!("Saved with {key}"));
        self.save_clip_until(seconds, title, None);
    }

    /// Saves what came before a time on the performance counter, or before now.
    fn save_clip_until(&mut self, seconds: u32, title: String, until: Option<i64>) {
        let Some((store, playing)) = self.running() else {
            return self.show(&Look {
                symbol: "\u{e783}",
                title: "Nothing to save yet".into(),
                text: "No game is being recorded".into(),
                color: RED,
            });
        };
        let (from, to, fps, start) = {
            let store = lock(&store);
            let fps = u64::from(store.info.fps);
            let to = until.map_or(store.newest, |t| store.picture_at(t).min(store.newest));
            (
                to.saturating_sub(u64::from(seconds) * fps)
                    .max(store.oldest()),
                to,
                fps,
                store.info.start,
            )
        };
        if to <= from + fps {
            return self.show(&Look {
                symbol: "\u{e783}",
                title: "Nothing to save yet".into(),
                text: "The recording has only just begun".into(),
                color: RED,
            });
        }
        let time = |frame: u64| start + (frame * 10_000_000 / fps) as i64;
        let marks = playing
            .marks
            .iter()
            .filter(|m| (time(from)..time(to)).contains(&m.0))
            .cloned()
            .collect();
        let game = playing.game.name.clone();
        let info = ClipInfo {
            kind: Kind::Saved,
            title,
            ..Default::default()
        };
        let poster = ((to - from) * 1000 / fps).saturating_sub(4000) as u32;
        self.keep(store, (from, to), info, marks, poster, Vec::new());
        let length = (to - from + fps / 2) / fps;
        let text = if length >= 60 {
            format!("{}:{:02} min of {game}", length / 60, length % 60)
        } else {
            format!("{length} s of {game}")
        };
        self.show(&Look {
            symbol: "\u{e73e}",
            title: "Clip saved".into(),
            text,
            color: YELLOW,
        });
        self.sound();
    }

    /// The files that are being written now, and the game.
    fn running(&self) -> Option<(Arc<Mutex<Store>>, &Playing)> {
        let playing = self.playing.as_ref()?;
        Some((playing.session.as_ref()?.store()?, playing))
    }

    /// Keeps a part of the recording and puts it in line for its file. `timer` is what the
    /// game's own timer showed and when, if the times are not exact.
    fn keep(
        &mut self,
        store: Arc<Mutex<Store>>,
        (from, to): (u64, u64),
        mut info: ClipInfo,
        marks: Vec<(i64, String)>,
        poster_ms: u32,
        timer: Vec<(u32, i64)>,
    ) {
        let own = self.playing.as_ref().map(|p| &p.origin);
        let Some(origin) = own.or(self.auto.origin()).cloned() else {
            return;
        };
        let mut name = stamp();
        // Several clips can be saved within one second.
        let same = self
            .waiting
            .iter()
            .filter(|w| w.order.info.file.to_string_lossy().contains(&name))
            .count();
        if same > 0 {
            name = format!("{name} {}", same + 1);
        }
        let folder = self.library.join(folder_name(&origin.name));
        let file = free_file(&folder, &name, "mp4");
        info.file = file.strip_prefix(&self.library).unwrap_or(&file).to_owned();
        info.game.clone_from(&origin.key);
        (info.session, info.session_started) = self.auto.session(&origin);
        info.created = unix_time();
        self.auto.describe(&mut info);
        self.next_id += 1;
        let (start, fps) = {
            let files = lock(&store);
            (files.info.start, u64::from(files.info.fps.max(1)))
        };
        let reach = if timer.is_empty() {
            0
        } else {
            reach(fps as u32)
        };
        let (needed, pin) = {
            let mut files = lock(&store);
            // Whoever knows the times knows them because it is over.
            let end = (to + reach).min(files.newest).max(to);
            let needed = (from.saturating_sub(reach), end);
            (needed, files.pin(needed.0, needed.1))
        };
        let time = |picture: u64| start + (picture * 10_000_000 / fps) as i64;
        self.made.push(Made {
            id: self.next_id,
            session: info.session.clone(),
            from: time(from),
            to: time(to),
            by_hand: info.kind == Kind::Saved,
            file: info.file.clone(),
            done: false,
        });
        if self.made.len() > 300 {
            self.made.remove(0);
        }
        let order = Order {
            files: Vec::new(),
            from,
            to,
            library: self.library.clone(),
            info,
            separate: self.settings.sound.separate,
            poster_ms,
            reach,
            timer: timer
                .into_iter()
                .map(|(shown, at)| (shown, (at - time(from)) / 10_000))
                .collect(),
        };
        self.waiting.push(Waiting {
            id: self.next_id,
            store,
            pin,
            order,
            marks,
            needed,
        });
        self.timer_on(SECOND, 1000);
        self.pack_next();
    }

    fn bookmark(&mut self) {
        let Some(playing) = &mut self.playing else {
            return;
        };
        playing.mark(clock_now(), "Marked".into());
        self.show(&Look {
            symbol: "\u{e718}",
            title: "Marked".into(),
            text: "The next clip shows this moment".into(),
            color: YELLOW,
        });
        self.broadcast(&Event::Marked);
    }

    fn start_wanted_recording(&mut self) {
        let wanted = self.settings.recording.whole_matches
            && !self.paused
            // Nobody wants to see the menu.
            && self.auto.in_match != Some(false);
        // A desktop has no matches.
        let waits = |p: &Playing| p.recording.is_none() && !p.is_desktop();
        if wanted && self.playing.as_ref().is_some_and(waits) && self.running().is_some() {
            self.start_recording(false);
        }
    }

    fn start_recording(&mut self, loud: bool) {
        let Some((store, _)) = self.running() else {
            return;
        };
        let (pin, from) = {
            let mut files = lock(&store);
            let from = files.newest;
            (files.pin(from, u64::MAX), from)
        };
        if let Some(playing) = &mut self.playing {
            playing.recording = Some((store, pin, from, Instant::now()));
        }
        if loud {
            let key = self
                .settings
                .keys
                .record
                .map_or_else(String::new, |k| format!("{k} stops it"));
            self.show(&Look {
                symbol: "\u{e7c8}",
                title: "Recording".into(),
                text: key,
                color: RED,
            });
        }
        self.tell();
    }

    /// Ends a recording without saving it.
    fn forget_recording(&mut self) {
        let recording = self.playing.as_mut().and_then(|p| p.recording.take());
        if let Some((store, pin, ..)) = recording {
            lock(&store).unpin(pin);
        }
    }

    fn stop_recording(&mut self) {
        let Some((store, pin, from, _)) = self.playing.as_mut().and_then(|p| p.recording.take())
        else {
            return;
        };
        let (to, fps, start) = {
            let mut files = lock(&store);
            files.unpin(pin);
            (files.newest, u64::from(files.info.fps), files.info.start)
        };
        if to <= from + fps {
            return;
        }
        let desktop = self.playing.as_ref().is_some_and(Playing::is_desktop);
        let whole = self.settings.recording.whole_matches && !desktop;
        if desktop {
            // A game may have started meanwhile.
            self.looks = 1;
            self.timer_on(AGAIN, 500);
        }
        let since = start + (from * 10_000_000 / fps) as i64;
        let marks = self
            .playing
            .as_ref()
            .map(|p| p.marks.iter().filter(|m| m.0 >= since).cloned().collect())
            .unwrap_or_default();
        let info = ClipInfo {
            kind: if whole { Kind::Whole } else { Kind::Recording },
            title: if whole {
                "Whole match".into()
            } else {
                "Recording".into()
            },
            ..Default::default()
        };
        let poster = ((to - from) * 500 / fps) as u32;
        self.keep(store, (from, to), info, marks, poster, Vec::new());
        let seconds = (to - from) / fps;
        self.show(&Look {
            symbol: "\u{e73e}",
            title: "Recording saved".into(),
            text: format!("{}:{:02} min", seconds / 60, seconds % 60),
            color: YELLOW,
        });
        self.tell();
    }

    fn mute_mic(&mut self, muted: bool) {
        self.mic_muted = muted;
        if let Some(session) = self.playing.as_ref().and_then(|p| p.session.as_ref()) {
            session
                .shared
                .mic_muted
                .store(muted, std::sync::atomic::Ordering::Relaxed);
        }
        let title = if muted {
            "Microphone is off"
        } else {
            "Microphone is on"
        };
        self.show(&Look {
            symbol: "\u{e720}",
            title: title.into(),
            text: String::new(),
            color: if muted { RED } else { GREEN },
        });
        self.tell();
    }

    fn pause(&mut self, paused: bool) {
        self.paused = paused;
        if paused {
            self.stop_recording();
        }
        self.tell_paused();
        self.tell();
    }

    fn rest(&mut self, resting: bool) {
        self.resting = resting;
        self.tell_paused();
    }

    fn tell_paused(&self) {
        if let Some(session) = self.playing.as_ref().and_then(|p| p.session.as_ref()) {
            session.shared.paused.store(
                self.paused || self.resting,
                std::sync::atomic::Ordering::Relaxed,
            );
        }
    }

    fn screenshot(&mut self) {
        let Some((_, playing)) = self.running() else {
            return self.show(&Look {
                symbol: "\u{e783}",
                title: "No picture to save".into(),
                text: "No game is being recorded".into(),
                color: RED,
            });
        };
        let folder = folder_name(&playing.game.name);
        let file = free_file(
            &self.library.join(&folder),
            &format!("{} picture", stamp()),
            "jpg",
        );
        let (session, session_started) = self.auto.session(&playing.origin);
        let mut info = ClipInfo {
            file: file.strip_prefix(&self.library).unwrap_or(&file).to_owned(),
            kind: Kind::Screenshot,
            title: "Screenshot".into(),
            game: playing.game.key.clone(),
            session,
            session_started,
            created: unix_time(),
            ..Default::default()
        };
        self.auto.describe(&mut info);
        let post = self.post.clone();
        let save = move |shot: Shot| {
            // Turning it into a file takes a while, and the recording cannot wait.
            let work = move || {
                post.send(News::Shot(
                    crate::shot::save(&shot, &file, info).map_err(|e| e.to_string()),
                ))
            };
            let _ = std::thread::Builder::new()
                .stack_size(512 * 1024)
                .spawn(work);
        };
        if let Some(session) = playing.session.as_ref() {
            *lock(&session.shared.shot) = Some(Box::new(save));
        }
    }

    // ------------------------------------------------------------ finishing clips

    fn is_in_front(&self) -> bool {
        let Some(playing) = &self.playing else {
            return false;
        };
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process)) };
        process == playing.game.process
    }

    /// Makes the file of the next clip, but not while someone is playing.
    fn pack_next(&mut self) {
        if self.packing.is_some() || self.waiting.is_empty() || (self.is_in_front() && !self.hurry)
        {
            return;
        }
        // The first whose last picture is on the drive.
        let ready = self.waiting.iter_mut().find_map(|clip| {
            let files = lock(&clip.store).files(clip.needed.0, clip.needed.1)?;
            (clip.order.files, clip.order.info.markers) = (files, place_marks(clip));
            Some((clip.id, clip.order.clone()))
        });
        let Some((id, order)) = ready else {
            return;
        };
        self.packing = Some(id);
        let post = self.post.clone();
        let background = self.playing.is_some();
        let _ = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || post.send(News::Packed(id, pack(&order, background))));
    }

    fn packed(&mut self, id: u64, result: Result<ClipInfo, String>) {
        self.packing = None;
        let mut known = None;
        if let Some(place) = self.waiting.iter().position(|w| w.id == id) {
            let clip = self.waiting.remove(place);
            lock(&clip.store).unpin(clip.pin);
            known = Some(clip.order.info);
        }
        if let Some(made) = self.made.iter_mut().find(|m| m.id == id) {
            made.done = result.is_ok();
        }
        match result {
            Ok(mut info) => {
                // The match may have ended while the file was being made.
                if let Some(known) = known {
                    let before = info.clone();
                    (info.title, info.detail, info.weapon) =
                        (known.title, known.detail, known.weapon);
                    (info.map, info.score, info.outcome) = (known.map, known.score, known.outcome);
                    if info != before {
                        let _ = info.save(&self.library.join(&info.file));
                    }
                }
                self.broadcast(&Event::Saved(Box::new(info)));
            }
            Err(problem) => self.broadcast(&Event::Failed(problem)),
        }
        if self.waiting.is_empty() {
            self.hurry = false;
        }
        self.pack_next();
        self.tell();
    }

    /// Finishes everything before the program ends.
    fn finish_all(&mut self) {
        let until = Instant::now() + Duration::from_secs(90);
        while Instant::now() < until && !self.waiting.is_empty() {
            self.hurry = true;
            self.pack_next();
            if self.packing.is_none() {
                break;
            }
            if let Ok(News::Packed(id, result)) = self.news.recv_timeout(Duration::from_secs(1)) {
                self.packed(id, result);
            }
        }
    }

    /// Saves what is left of a recording that was cut off, by a crash or a power cut.
    fn rescue(&mut self) {
        let buffer = self.buffer();
        let mut found: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
        for session in std::fs::read_dir(&buffer).into_iter().flatten().flatten() {
            for part in std::fs::read_dir(session.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                let mut files: Vec<PathBuf> = std::fs::read_dir(part.path())
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|f| f.path())
                    .collect();
                files.sort();
                if !files.is_empty() {
                    found.push((session.path(), files));
                }
            }
        }
        if found.is_empty() {
            let _ = std::fs::remove_dir_all(&buffer);
            return;
        }
        let library = self.library.clone();
        let post = self.post.clone();
        let _ = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || {
                for (_, files) in &found {
                    if let Some(order) = crate::pack::rescue(files, &library, &stamp()) {
                        post.send(News::Packed(u64::MAX, pack(&order, false)));
                    }
                }
                for (session, _) in found {
                    let _ = std::fs::remove_dir_all(session);
                }
            });
    }

    // ------------------------------------------------------------ news and status

    fn hear_news(&mut self) {
        while let Ok(news) = self.news.try_recv() {
            match news {
                News::Asked(request) => self.answer(request),
                News::Packed(id, result) => self.packed(id, result),
                News::Shot(Ok(info)) => {
                    self.show(&Look {
                        symbol: "\u{e722}",
                        title: "Screenshot saved".into(),
                        text: format!("{}×{}", info.size.0, info.size.1),
                        color: YELLOW,
                    });
                    self.broadcast(&Event::Saved(Box::new(info)));
                }
                News::Shot(Err(problem)) => self.broadcast(&Event::Failed(problem)),
                News::Auto(heard) => self.hear_auto(heard),
                News::Said(spoken) => self.hear_voice(spoken),
            }
        }
    }

    fn answer(&mut self, request: Request) {
        match request {
            Request::Hello => {
                self.last = None;
                self.timer_on(SECOND, 1000);
                self.tell();
            }
            Request::Reload => self.reload(),
            Request::SaveClip { seconds } => self.save_clip(seconds, false),
            Request::Bookmark => self.bookmark(),
            Request::StartRecording => self.start_recording(true),
            Request::StopRecording => self.stop_recording(),
            Request::Screenshot => self.screenshot(),
            Request::Pause(paused) => self.pause(paused),
            Request::MuteMic(muted) => self.mute_mic(muted),
            Request::Rest(ms) => {
                self.rest(true);
                // A minute at most, whoever asks.
                self.timer_on(REST, ms.min(60_000));
            }
            Request::TryVoice => {
                self.trying = true;
                self.listen_again();
                self.timer_on(TRY, 30_000);
            }
            Request::CancelImpact => self.broadcast(&Event::CancelImpact),
            Request::Note(title, text) => self.show(&Look {
                symbol: "\u{ec4a}",
                title,
                text,
                color: YELLOW,
            }),
            Request::Finish => {
                self.hurry = true;
                self.pack_next();
            }
            Request::Quit => unsafe { PostQuitMessage(0) },
        }
    }

    fn reload(&mut self) {
        let new = Settings::load(&self.arguments.settings);
        let old = std::mem::replace(&mut self.settings, new);
        let new = &self.settings;
        if self.arguments.library.is_none() {
            self.library = new.storage.folder();
        }
        let changed = old.voice.on != self.settings.voice.on
            || old.voice.called() != self.settings.voice.called()
            || old.sound.mic_device != self.settings.sound.mic_device;
        if changed {
            self.voice = None;
            self.listen_again();
        }
        let wanted = |s: &Settings| s.recording.desktop.then(|| s.recording.screen.clone());
        if wanted(&old) != wanted(&self.settings) {
            if self.playing.as_ref().is_some_and(Playing::is_desktop) {
                self.end_game();
            }
            self.start_desktop();
        }
        let loud = self.wants_loud();
        let new = &self.settings;
        if self.playing.is_none() {
            return;
        }
        if (&old.keys, &old.pad) != (&new.keys, &new.pad) {
            // The old keys have to be free before the new ones can be taken.
            self.keys = None;
            self.keys = Some(KeyWatch::new(self.window, &new.keys, &new.pad));
            if self.keys.as_ref().is_some_and(KeyWatch::has_to_look) {
                self.timer_on(LOOK, 33);
            } else {
                self.timer_off(LOOK);
            }
        }
        let (a, b) = (&old.recording, &self.settings.recording);
        // Lengths of clips do not concern what is being recorded.
        let same = (
            (a.replay, a.kept, a.keep_in),
            (a.quality, a.fps, a.bitrate, a.encoder, a.cursor, &a.games),
        ) == (
            (b.replay, b.kept, b.keep_in),
            (b.quality, b.fps, b.bitrate, b.encoder, b.cursor, &b.games),
        ) && old.sound == self.settings.sound
            && old.storage == self.settings.storage
            && old.auto_clips.loud_moments == self.settings.auto_clips.loud_moments
            && (!loud || old.auto_clips.on);
        if !same {
            self.stop_recording();
            if let Some(playing) = &mut self.playing {
                playing.session = None;
            }
            self.start_session();
        }
    }

    fn status(&mut self) -> Status {
        let (processor, memory) = self.usage.now();
        let mut status = Status {
            processor,
            memory,
            mic_muted: self.mic_muted,
            waiting: self.waiting.len() as u32,
            cs2: self.auto.heard,
            ..Default::default()
        };
        let Some(playing) = &self.playing else {
            status.state = if self.paused {
                State::Paused
            } else {
                State::Waiting
            };
            return status;
        };
        status.game = Some(playing.game.name.clone());
        status.desktop = playing.is_desktop();
        status.program = Some(playing.game.program.clone());
        status.process = playing.game.process;
        status.recording_ms = playing
            .recording
            .as_ref()
            .map(|r| r.3.elapsed().as_millis() as u64);
        if let Some(session) = &playing.session {
            let shared = &session.shared;
            status.trouble.clone_from(&*lock(&shared.trouble));
            status.size = *lock(&shared.size);
            status.fps = session.fps;
            status.dropped = shared.dropped.load(std::sync::atomic::Ordering::Relaxed);
            status.encoder.clone_from(&*lock(&shared.encoder));
            status.sounds.clone_from(&*lock(&shared.sounds));
            if let Some(store) = session.store() {
                let store = lock(&store);
                status.kept_ms =
                    (store.newest - store.oldest()) * 1000 / u64::from(session.fps.max(1));
                status.kept_ms = status
                    .kept_ms
                    .min(u64::from(self.settings.recording.kept) * 1000);
            }
        }
        status.state = if self.paused {
            State::Paused
        } else if status.trouble.is_some() {
            State::Trouble
        } else {
            State::Replay
        };
        status
    }

    /// Tells the window and the icon how things are, if anything has changed.
    fn tell(&mut self) {
        let status = self.status();
        let (color, text) = match status.state {
            State::Waiting => (GRAY, "Waiting for a game".to_owned()),
            State::Paused => (GRAY, "Paused".to_owned()),
            State::Trouble => (
                RED,
                status
                    .trouble
                    .clone()
                    .map_or_else(String::new, |t| format!("Not recording: {t}")),
            ),
            State::Replay if status.recording_ms.is_some() => (
                RED,
                format!("Recording {}", status.game.clone().unwrap_or_default()),
            ),
            State::Replay => (
                GREEN,
                format!("Ready to clip {}", status.game.clone().unwrap_or_default()),
            ),
        };
        if let Some(tray) = &mut self.tray {
            tray.set(color, &text);
        }
        if self.has_listeners() && self.last.as_ref() != Some(&status) {
            self.broadcast(&Event::Status(status.clone()));
            self.last = Some(status);
        }
    }

    fn broadcast(&self, event: &Event) {
        if let Some(server) = &self.server {
            server.send(event);
        }
    }

    fn show(&mut self, look: &Look) {
        let Some(playing) = self
            .playing
            .as_ref()
            .filter(|_| self.settings.overlay.notes)
        else {
            return;
        };
        let over = HWND(playing.game.window as *mut _);
        self.note = None;
        self.note = Note::show(
            look,
            self.settings.overlay.corner,
            over,
            self.arguments.out_of_sight,
        );
        self.timer_on(NOTE, 10);
    }

    fn sound(&self) {
        let overlay = &self.settings.overlay;
        let name = match overlay.sound {
            ClipSound::None => return,
            ClipSound::Tick => "tick",
            ClipSound::Chime => "coin",
            ClipSound::Shutter => "shutter",
        };
        if !self.arguments.silent {
            sound::play(name, overlay.sound_volume);
        }
    }

    fn show_menu(&mut self) {
        let Some(tray) = &self.tray else {
            return;
        };
        let playing = self.playing.is_some();
        let recording = self.playing.as_ref().is_some_and(|p| p.recording.is_some());
        let head = self
            .playing
            .as_ref()
            .map_or_else(|| "Waiting for a game".to_owned(), |p| p.game.name.clone());
        let save = |seconds: u32| match (seconds / 60, seconds % 60) {
            (1, 0) => "Save the last minute".to_owned(),
            (minutes, 0) => format!("Save the last {minutes} minutes"),
            _ => format!("Save the last {seconds} seconds"),
        };
        let recorded = &self.settings.recording;
        let (clip, long) = (save(recorded.clip), save(recorded.long_clip));
        let mut lines = vec![Line::Gray(&head), Line::Break, Line::Text(1, "Open")];
        if playing {
            lines.push(Line::Text(2, &clip));
            lines.push(Line::Text(11, &long));
            lines.push(Line::Text(
                3,
                if recording {
                    "Stop recording"
                } else {
                    "Start recording"
                },
            ));
            lines.push(Line::Text(8, "Take a screenshot"));
            lines.push(Line::Text(9, "Mark this moment"));
        }
        lines.push(Line::Ticked(4, "Pause", self.paused));
        lines.push(Line::Ticked(5, "Microphone off", self.mic_muted));
        lines.push(Line::Break);
        lines.push(Line::Text(10, "Open the clips folder"));
        lines.push(Line::Text(6, "Settings"));
        lines.push(Line::Text(7, "Quit"));
        match tray.menu(&lines) {
            1 => drop(self.open_window(&[])),
            2 => self.save_clip(self.settings.recording.clip, false),
            3 if recording => self.stop_recording(),
            3 => self.start_recording(true),
            4 => self.pause(!self.paused),
            5 => self.mute_mic(!self.mic_muted),
            6 => drop(self.open_window(&["--page", "settings"])),
            7 => unsafe { PostQuitMessage(0) },
            8 => self.screenshot(),
            11 => self.save_clip(self.settings.recording.long_clip, false),
            9 => self.bookmark(),
            10 => drop(Command::new("explorer.exe").arg(&self.library).spawn()),
            _ => {}
        }
    }

    /// Opens the window, which is a program of its own.
    fn open_window(&self, arguments: &[&str]) -> Option<Child> {
        let own = std::env::current_exe().unwrap_or_default();
        let given = &self.arguments;
        let mut command = Command::new(own.with_file_name("haymaker.exe"));
        command.args(arguments).stdin(Stdio::null());
        // Whatever this program was told about its places holds for the window as well.
        if given.settings != Settings::default_path() {
            command.arg("--settings").arg(&given.settings);
        }
        if given.pipe != crate::PIPE {
            command.args(["--pipe", &given.pipe]);
        }
        if given.silent {
            command.arg("--silent");
        }
        if given.out_of_sight {
            command.arg("--out-of-sight");
        }
        if let Some(library) = &given.library {
            command.arg(library);
        }
        let opened = command.spawn().ok()?;
        // The key or the click was for that window, not for this program.
        let _ = unsafe { AllowSetForegroundWindow(opened.id()) };
        Some(opened)
    }

    /// The same key opens and closes the panel over the game.
    fn toggle_panel(&mut self) {
        if let Some(mut open) = self.panel.take()
            && matches!(open.try_wait(), Ok(None))
        {
            close_windows_of(open.id());
            return;
        }
        self.panel = self.open_window(&["--panel"]);
    }
}

/// Asks all windows of a program to close.
fn close_windows_of(process: u32) {
    unsafe extern "system" fn close(window: HWND, process: LPARAM) -> BOOL {
        let mut own = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut own)) };
        if own as isize == process.0 && unsafe { IsWindowVisible(window) }.as_bool() {
            let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        true.into()
    }
    let _ = unsafe { EnumWindows(Some(close), LPARAM(process as isize)) };
}

/// Where the marks of a clip are, from its start.
fn place_marks(clip: &Waiting) -> Vec<MarkInfo> {
    let (start, fps) = {
        let store = lock(&clip.store);
        (store.info.start, i128::from(store.info.fps.max(1)))
    };
    let begin = start + (i128::from(clip.order.from) * 10_000_000 / fps) as i64;
    let marks = clip.marks.iter().map(|(time, label)| MarkInfo {
        at_ms: ((time - begin).max(0) / 10_000) as u32,
        label: label.clone(),
    });
    marks.collect()
}

/// Has a child process make the file, so that its memory is gone right after.
fn pack(order: &Order, background: bool) -> Result<ClipInfo, String> {
    let file = std::env::temp_dir().join(format!(
        "haymaker-{}-{}.json",
        std::process::id(),
        clock_now()
    ));
    let text = serde_json::to_vec(order).map_err(|e| e.to_string())?;
    std::fs::write(&file, text).map_err(|e| e.to_string())?;
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    let priority = if background {
        IDLE_PRIORITY_CLASS
    } else {
        BELOW_NORMAL_PRIORITY_CLASS
    };
    let done = Command::new(own)
        .arg("--pack")
        .arg(&file)
        .creation_flags(priority.0 | CREATE_NO_WINDOW.0)
        .output();
    let _ = std::fs::remove_file(&file);
    let done = done.map_err(|e| e.to_string())?;
    if done.status.success() {
        ClipInfo::load(&order.library.join(&order.info.file))
            .ok_or_else(|| "The clip has no description".into())
    } else {
        Err(String::from_utf8_lossy(&done.stderr).trim().to_owned())
    }
}
