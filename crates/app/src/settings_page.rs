//! Every setting, sorted into pages.

use crate::controls::{
    Button, Select, Slider, Switch, heading, icon, keycap, lines, row, rows, title,
};
use crate::motion::{self, Arrive, scaled};
use crate::overlay;
use crate::scroller::Scroller;
use crate::store::{prefs, prefs_entity, set_prefs, store};
use crate::text_field::{Changed, TextField};
use crate::{cost, folder, format, games, news, others, recorder, theme};
use gpui::prelude::*;
use gpui::*;
use pad::Pads;
use settings::{Buttons, ClipSound, Corner, Encoder, Hotkey, KeepIn, Quality, Settings};
use std::time::{Duration, Instant};

const PAGES: [(&str, &str); 10] = [
    ("Recording", "record"),
    ("Sound", "speaker-high"),
    ("Keys and voice", "keyboard"),
    ("Auto clips", "magic-wand"),
    ("Overlay", "app-window"),
    ("Storage", "hard-drives"),
    ("Editor", "scissors"),
    ("Appearance", "palette"),
    ("Performance", "gauge"),
    ("About", "info"),
];

pub struct SettingsPage {
    page: &'static str,
    /// The key that is being changed right now.
    listening: Option<usize>,
    /// The same for a controller, with what waits for its buttons.
    pad_listening: Option<(usize, Task<()>)>,
    /// The word that spoken commands begin with.
    name: Entity<TextField>,
    focus: FocusHandle,
}

type Slot = fn(&mut Settings) -> &mut Option<Hotkey>;
type PadSlot = fn(&mut Settings) -> &mut Option<Buttons>;

const KEYS: [(&str, &str, Slot, PadSlot); 6] = [
    (
        "Save a clip",
        "Tap for a short clip, hold for a long one",
        |s| &mut s.keys.clip,
        |s| &mut s.pad.clip,
    ),
    (
        "Mark a moment",
        "Leaves a mark in the recording without saving a clip",
        |s| &mut s.keys.bookmark,
        |s| &mut s.pad.bookmark,
    ),
    (
        "Start or stop recording",
        "Records until you press it again",
        |s| &mut s.keys.record,
        |s| &mut s.pad.record,
    ),
    (
        "Screenshot",
        "Saves the current picture of the game",
        |s| &mut s.keys.screenshot,
        |s| &mut s.pad.screenshot,
    ),
    (
        "Mute microphone",
        "Only in recordings, not in your voice chat",
        |s| &mut s.keys.mute_mic,
        |s| &mut s.pad.mute_mic,
    ),
    (
        "Open the panel",
        "Your latest clips, on top of the game",
        |s| &mut s.keys.panel,
        |s| &mut s.pad.panel,
    ),
];

/// The hotkey that was pressed, unless it is only Ctrl, Shift or Alt.
fn hotkey_of(stroke: &Keystroke) -> Option<Hotkey> {
    let name = match stroke.key.as_str() {
        "pageup" => "Page Up",
        "pagedown" => "Page Down",
        "printscreen" => "Print Screen",
        "scrolllock" => "Scroll Lock",
        "capslock" => "Caps Lock",
        other => other,
    };
    let mut hotkey: Hotkey = name.to_uppercase().parse().or_else(|_| name.parse()).ok()?;
    let held = &stroke.modifiers;
    (hotkey.ctrl, hotkey.shift, hotkey.alt, hotkey.win) =
        (held.control, held.shift, held.alt, held.platform);
    Some(hotkey)
}

/// The extra buttons of a mouse can be keys too.
fn mouse_key(event: &MouseDownEvent) -> Option<Hotkey> {
    let key = match event.button {
        MouseButton::Middle => 0x04,
        MouseButton::Navigate(NavigationDirection::Back) => 0x05,
        MouseButton::Navigate(NavigationDirection::Forward) => 0x06,
        _ => return None,
    };
    let held = &event.modifiers;
    Some(Hotkey {
        key,
        ctrl: held.control,
        shift: held.shift,
        alt: held.alt,
        win: held.platform,
    })
}

/// Collects buttons until all of them are let go again.
fn wait_for_buttons(index: usize, cx: &mut Context<SettingsPage>) -> Task<()> {
    cx.spawn(async move |page, cx| {
        let mut pads = Pads::new();
        let mut pressed = [Buttons::default(); 4];
        let since = Instant::now();
        let chosen = loop {
            let held = pads.held();
            for (all, held) in pressed.iter_mut().zip(held) {
                all.0 |= held.0;
            }
            let done =
                (pressed.iter().zip(held)).find(|(all, held)| !all.is_empty() && held.is_empty());
            if let Some((all, _)) = done {
                break Some(*all);
            }
            if since.elapsed() > Duration::from_secs(15) {
                break None;
            }
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
        };
        let _ = page.update(cx, |page, cx| {
            if chosen.is_some() {
                set_prefs(cx, |s| *KEYS[index].3(s) = chosen);
            }
            page.pad_listening = None;
            cx.notify();
        });
    })
}

/// The box that shows a key and waits for another one after a click.
fn key_field(id: impl Into<ElementId>, listening: bool, taken: bool) -> Stateful<Div> {
    div()
        .id(id)
        .min_w(px(150.))
        .h(px(36.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(theme::CONTROL_CORNER)
        .bg(theme::control())
        .border_1()
        .border_color(if listening {
            theme::accent()
        } else if taken {
            theme::red()
        } else {
            theme::line()
        })
        .cursor_pointer()
        .hover(|s| s.bg(theme::control_hover()))
}

fn switch(
    id: &'static str,
    title: &'static str,
    about: impl Into<SharedString>,
    on: bool,
    change: impl Fn(&mut Settings, bool) + 'static,
) -> Div {
    row(
        title,
        about,
        Switch::new(id, on, move |on, _, cx| set_prefs(cx, |s| change(s, on))),
    )
}

fn slide(
    id: &'static str,
    title: &'static str,
    about: &'static str,
    value: (f32, String),
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    change: impl Fn(&mut Settings, f32) + 'static,
) -> Div {
    row(
        title,
        about,
        div()
            .w(px(320.))
            .flex()
            .items_center()
            .gap(px(14.))
            .child(
                Slider::new(id, value.0, range, move |v, _, _, cx| {
                    set_prefs(cx, |s| change(s, v))
                })
                .step(step)
                .accent(),
            )
            .child(
                div()
                    .w(px(112.))
                    .flex_none()
                    .text_right()
                    .font_weight(FontWeight::SEMIBOLD)
                    .font_features(theme::steady_digits())
                    .child(value.1),
            ),
    )
}

fn choose<T: Copy + PartialEq + 'static>(
    id: &'static str,
    title: &'static str,
    about: &'static str,
    options: Vec<(T, &'static str)>,
    now: T,
    change: impl Fn(&mut Settings, T) + 'static,
) -> Div {
    let current = options.iter().position(|option| option.0 == now);
    let names: Vec<_> = options.iter().map(|option| option.1).collect();
    row(
        title,
        about,
        Select::new(id, names, current, move |index, _, cx| {
            set_prefs(cx, |s| change(s, options[index].0));
        })
        .width(190.),
    )
}

fn section(name: &'static str, lines: Vec<Div>) -> Div {
    div()
        .mt(px(26.))
        .child(heading(name).mb(px(10.)))
        .child(rows(lines))
}

/// A section of which a part can be folded away.
fn folding(name: &'static str, first: Div, more: Option<Div>) -> Div {
    div()
        .mt(px(26.))
        .child(heading(name).mb(px(10.)))
        .child(rows([first]).children(more))
}

impl SettingsPage {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&prefs_entity(cx), |_, _, cx| cx.notify())
            .detach();
        games::observe(cx);
        games::look(cx);
        cost::observe(cx);
        news::observe(cx);
        cx.observe(&recorder::recorder(cx), |_, _, cx| cx.notify())
            .detach();
        let name = cx.new(|cx| {
            let mut field = TextField::new(settings::APP_NAME, cx);
            field.set_text(&prefs(cx).voice.name.clone(), cx);
            field
        });
        cx.subscribe(&name, |_, field, _: &Changed, cx| {
            let text = field.read(cx).text().trim().to_owned();
            if prefs(cx).voice.name != text {
                set_prefs(cx, |s| s.voice.name = text);
            }
        })
        .detach();
        Self {
            page: "Recording",
            listening: None,
            pad_listening: None,
            name,
            focus: cx.focus_handle(),
        }
    }

    pub fn show(&mut self, page: &'static str, cx: &mut Context<Self>) {
        let line = |name: &str| PAGES.iter().position(|page| page.0 == name);
        let down = line(page) >= line(self.page);
        (self.page, self.listening) = (page, None);
        self.pad_listening = None;
        motion::enter(cx.entity_id(), (0., if down { 24. } else { -24. }), cx);
        cx.notify();
    }

    /// Recording a screen while no game runs.
    fn desktop(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let s = prefs(cx).recording.clone();
        let first = switch(
            "desktop",
            "Clip the desktop",
            "Keeps the last minutes of a screen. A game takes over when it starts",
            s.desktop,
            |s, on| s.recording.desktop = on,
        );
        let screens = gpu::screens();
        let more = motion::unfold(
            "desktop",
            s.desktop && screens.len() > 1,
            || {
                let names = screens
                    .iter()
                    .map(|one| recorder::screen_name(one, &screens));
                let chosen = |one: &gpu::Screen| Some(&one.id) == s.screen.as_ref();
                let main = |one: &gpu::Screen| one.main;
                let at = screens.iter().position(chosen);
                let at = at.or_else(|| screens.iter().position(main));
                let ids: Vec<_> = screens.iter().map(|one| one.id.clone()).collect();
                let pick = Select::new("screen", names.collect::<Vec<_>>(), at, {
                    move |index, _, cx| {
                        let id = ids.get(index).cloned();
                        set_prefs(cx, |s| s.recording.screen = id);
                    }
                });
                lines([row("Screen", "Which one is recorded", pick)], 1)
            },
            window,
            cx,
        );
        folding("While no game runs", first, more)
    }

    fn recording(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        let desktop = self.desktop(window, cx);
        let s = prefs(cx).recording.clone();
        // What a minute takes, video and four tracks of sound.
        let minute = u64::from(s.bitrate) * 60 / 8 * 1_000_000 + 4 * 1_400_000;
        let kept = minute * u64::from(s.kept) / 60;
        let quality = Quality::ALL.map(|q| (q, q.name())).to_vec();
        vec![
            section(
                "While you play",
                vec![
                    switch(
                        "replay",
                        "Keep the last minutes",
                        "So you can save something after it happened",
                        s.replay,
                        |s, on| s.recording.replay = on,
                    ),
                    switch(
                        "whole",
                        "Record whole matches",
                        "Every match from start to end, as one long video",
                        s.whole_matches,
                        |s, on| s.recording.whole_matches = on,
                    ),
                    slide(
                        "clip",
                        "Length of a clip",
                        "For a tap on the clip key",
                        (s.clip as f32, format::seconds(s.clip)),
                        10. ..=120.,
                        5.,
                        |s, v| s.recording.clip = v as u32,
                    ),
                    slide(
                        "long",
                        "Length of a long clip",
                        "For holding the clip key down",
                        (s.long_clip as f32, format::seconds(s.long_clip)),
                        30. ..=600.,
                        30.,
                        |s, v| s.recording.long_clip = v as u32,
                    ),
                    slide(
                        "kept",
                        "Kept to clip from",
                        "About this much space is used while you play",
                        (
                            s.kept as f32,
                            format!("{}, {}", format::seconds(s.kept), format::bytes(kept)),
                        ),
                        60. ..=900.,
                        60.,
                        |s, v| s.recording.kept = v as u32,
                    ),
                    choose(
                        "where",
                        "Kept in",
                        "Memory spares your drive but takes it from your games",
                        vec![(KeepIn::Drive, "A drive"), (KeepIn::Memory, "Memory")],
                        s.keep_in,
                        |s, v| s.recording.keep_in = v,
                    ),
                ],
            ),
            desktop,
            section(
                "Picture",
                vec![
                    choose(
                        "quality",
                        "Resolution",
                        "Games with a higher resolution are scaled down",
                        quality,
                        s.quality,
                        |s, v| s.recording.quality = v,
                    ),
                    choose(
                        "fps",
                        "Pictures per second",
                        "60 is right for almost everything",
                        vec![
                            (30, "30"),
                            (60, "60"),
                            (90, "90"),
                            (120, "120"),
                            (144, "144"),
                        ],
                        s.fps,
                        |s, v| s.recording.fps = v,
                    ),
                    slide(
                        "bitrate",
                        "Quality",
                        "Higher looks better in fast scenes and takes more space",
                        (s.bitrate as f32, format!("{} Mbit/s", s.bitrate)),
                        5. ..=80.,
                        5.,
                        |s, v| s.recording.bitrate = v as u32,
                    ),
                    choose(
                        "encoder",
                        "Video chip",
                        "Automatic picks the one that costs the least",
                        vec![
                            (Encoder::Auto, "Automatic"),
                            (Encoder::Nvidia, "NVIDIA"),
                            (Encoder::Windows, "AMD, Intel, others"),
                            (Encoder::Software, "Processor (slow)"),
                        ],
                        s.encoder,
                        |s, v| s.recording.encoder = v,
                    ),
                    switch(
                        "cursor",
                        "Show the mouse pointer",
                        "Only useful for games without their own",
                        s.cursor,
                        |s, on| s.recording.cursor = on,
                    ),
                ],
            ),
        ]
    }

    fn sound(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let s = prefs(cx).sound.clone();
        let loud = |v: f32| (v, format!("{:.0}%", v * 100.));
        let mics = recorder::microphones(cx);
        let mut names = vec!["Windows' default".to_owned()];
        names.extend(mics.iter().map(|m| m.1.clone()));
        let now = s
            .mic_device
            .as_ref()
            .and_then(|id| mics.iter().position(|m| &m.0 == id));
        vec![
            section(
                "Game",
                vec![
                    switch("game", "Record the game", "", s.game, |s, on| {
                        s.sound.game = on
                    }),
                    slide(
                        "game loud",
                        "Volume",
                        "",
                        loud(s.game_volume),
                        0. ..=2.,
                        0.05,
                        |s, v| s.sound.game_volume = v,
                    ),
                ],
            ),
            section(
                "Voice chat",
                vec![
                    switch(
                        "voice",
                        "Record voice chat",
                        "Discord and TeamSpeak, on a track of their own",
                        s.voice,
                        |s, on| s.sound.voice = on,
                    ),
                    slide(
                        "voice loud",
                        "Volume",
                        "",
                        loud(s.voice_volume),
                        0. ..=2.,
                        0.05,
                        |s, v| s.sound.voice_volume = v,
                    ),
                ],
            ),
            section(
                "Microphone",
                vec![
                    switch("mic", "Record your microphone", "", s.mic, |s, on| {
                        s.sound.mic = on
                    }),
                    row(
                        "Device",
                        "",
                        Select::new(
                            "device",
                            names,
                            Some(now.map_or(0, |n| n + 1)),
                            move |index, _, cx| {
                                let id = index.checked_sub(1).map(|n| mics[n].0.clone());
                                set_prefs(cx, |s| s.sound.mic_device = id);
                            },
                        )
                        .width(270.),
                    ),
                    slide(
                        "mic loud",
                        "Volume",
                        "",
                        loud(s.mic_volume),
                        0. ..=2.,
                        0.05,
                        |s, v| s.sound.mic_volume = v,
                    ),
                ],
            ),
            section(
                "Tracks",
                vec![switch(
                    "separate",
                    "Keep sounds apart",
                    "Lets you mute or change game, voices and microphone after recording",
                    s.separate,
                    |s, on| s.sound.separate = on,
                )],
            ),
        ]
    }

    fn keys(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        let lines =
            KEYS.iter()
                .enumerate()
                .map(|(index, &(name, about, slot, _))| {
                    let now = *slot(&mut prefs(cx).clone());
                    let listening = self.listening == Some(index);
                    let taken = now.is_some()
                        && KEYS.iter().enumerate().any(|(other, key)| {
                            other != index && *key.2(&mut prefs(cx).clone()) == now
                        });
                    let field = key_field(("key", index), listening, taken)
                        .map(|s| match now {
                            _ if listening => s.child("Press a key…"),
                            Some(key) => s.child(keycap(key.to_string())),
                            None => s.text_color(theme::text_muted()).child("Not set"),
                        })
                        .on_click(cx.listener(move |page, _, window, cx| {
                            (page.listening, page.pad_listening) = (Some(index), None);
                            window.focus(&page.focus, cx);
                            cx.notify();
                        }));
                    let clear =
                        Button::icon_only(("clear", index), "x-bold", "Remove").off(now.is_none());
                    row(
                        name,
                        if taken {
                            "This key is used twice"
                        } else {
                            about
                        },
                        div().flex().items_center().gap(px(6.)).child(field).child(
                            clear.on_click(move |_, _, cx| set_prefs(cx, |s| *slot(s) = None)),
                        ),
                    )
                });
        let lines: Vec<_> = lines.collect();
        vec![
            section("In games", lines),
            self.pad_keys(cx),
            self.voice(window, cx),
        ]
    }

    /// The same keys on a controller.
    fn pad_keys(&self, cx: &mut Context<Self>) -> Div {
        let mut lines = vec![row(
            "Two buttons together work best",
            "Games use every single button. For Xbox controllers and others that act like one",
            div(),
        )];
        for (index, &(name, about, _, slot)) in KEYS.iter().enumerate() {
            let now = *slot(&mut prefs(cx).clone());
            let listening = self.pad_listening.as_ref().is_some_and(|l| l.0 == index);
            let taken = now.is_some()
                && KEYS
                    .iter()
                    .enumerate()
                    .any(|(other, key)| other != index && *key.3(&mut prefs(cx).clone()) == now);
            let field = key_field(("pad", index), listening, taken)
                .map(|s| match now {
                    _ if listening => s.child("Press buttons…"),
                    Some(buttons) => s.child(keycap(buttons.to_string())),
                    None => s.text_color(theme::text_muted()).child("Not set"),
                })
                .on_click(cx.listener(move |page, _, window, cx| {
                    page.listening = None;
                    page.pad_listening = Some((index, wait_for_buttons(index, cx)));
                    window.focus(&page.focus, cx);
                    cx.notify();
                }));
            let clear =
                Button::icon_only(("clear pad", index), "x-bold", "Remove").off(now.is_none());
            lines.push(row(
                name,
                if taken {
                    "These buttons are used twice"
                } else {
                    about
                },
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(field)
                    .child(clear.on_click(move |_, _, cx| set_prefs(cx, |s| *slot(s) = None))),
            ));
        }
        section("On a controller", lines)
    }

    /// Commands that are spoken.
    fn voice(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let s = prefs(cx).voice.clone();
        let called = s.called().to_owned();
        let first = switch(
            "voice",
            "Listen for your voice",
            format!("Say “{called}, clip that” while you play. Nothing you say leaves this PC"),
            s.on,
            |s, on| s.voice.on = on,
        );
        let more = {
            let mut lines = Vec::new();
            let field = div()
                .w(px(190.))
                .h(px(36.))
                .px(px(11.))
                .flex()
                .items_center()
                .rounded(theme::CONTROL_CORNER)
                .bg(theme::control())
                .child(self.name.clone());
            lines.push(row(
                "Name to listen for",
                "Two clear syllables are heard best",
                field,
            ));
            lines.push(slide(
                "strict",
                "How sure it has to be",
                "Higher means fewer false alarms, but it may miss you",
                (s.strict, format!("{:.0}%", s.strict * 100.)),
                0. ..=1.,
                0.05,
                |s, v| s.voice.strict = v,
            ));
            let heard = match recorder::heard(cx) {
                None => "Listens for half a minute and shows what it hears".into(),
                Some((_, _, true)) => "Heard you. That was a command".into(),
                Some((text, sure, false)) => {
                    format!("Not sure enough: “{text}”, {:.0}%", sure * 100.)
                }
            };
            lines.push(row(
                "Try it",
                heard,
                Button::new("try voice", "Listen")
                    .icon("microphone-fill")
                    .on_click(|_, _, cx| recorder::try_voice(cx)),
            ));
            lines.push(row(
                "What you can say",
                format!(
                    "“{called}, …” clip that, clip the last ten seconds, clip the last fifteen seconds, clip the last thirty seconds, clip the last forty five seconds, clip the last minute, save the last minute, \
                     clip the last two minutes, clip the last three minutes, clip the last five minutes, mark that, mark this, bookmark that, take a screenshot, screenshot that, start recording, \
                     stop recording, mute me, unmute me"
                ),
                div(),
            ));
            lines
        };
        let more = motion::unfold("voice", s.on, || lines(more, 1), window, cx);
        folding("By voice", first, more)
    }

    fn auto_clips(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let s = prefs(cx).auto_clips.clone();
        let kills = |n: u32| {
            (
                n as f32,
                if n == 1 {
                    "Every kill".into()
                } else {
                    format!("{n} kills")
                },
            )
        };
        vec![
            section(
                "Everything",
                vec![
                    switch(
                        "auto",
                        "Clip by itself",
                        "Kills, aces and wins are saved without pressing anything",
                        s.on,
                        |s, on| s.auto_clips.on = on,
                    ),
                    slide(
                        "before",
                        "Before it happens",
                        "",
                        (s.before as f32, format::seconds(s.before)),
                        2. ..=30.,
                        1.,
                        |s, v| s.auto_clips.before = v as u32,
                    ),
                    slide(
                        "after",
                        "After it happens",
                        "",
                        (s.after as f32, format::seconds(s.after)),
                        1. ..=30.,
                        1.,
                        |s, v| s.auto_clips.after = v as u32,
                    ),
                    slide(
                        "join",
                        "One clip if closer than",
                        "Two kills shortly after another end up together",
                        (s.join as f32, format::seconds(s.join)),
                        3. ..=40.,
                        1.,
                        |s, v| s.auto_clips.join = v as u32,
                    ),
                ],
            ),
            section(
                "Counter-Strike 2",
                vec![
                    switch(
                        "cs2",
                        "Clip Counter-Strike 2",
                        "Uses Valve's official game state feed",
                        s.cs2.on,
                        |s, on| s.auto_clips.cs2.on = on,
                    ),
                    games::cs2_row(cx),
                    slide(
                        "cs2 kills",
                        "Kills in a round",
                        "",
                        kills(s.cs2.kills),
                        1. ..=5.,
                        1.,
                        |s, v| s.auto_clips.cs2.kills = v as u32,
                    ),
                    switch(
                        "cs2 heads",
                        "Every headshot",
                        "",
                        s.cs2.headshots,
                        |s, on| s.auto_clips.cs2.headshots = on,
                    ),
                    switch(
                        "cs2 knife",
                        "Knife and Zeus kills",
                        "",
                        s.cs2.knife,
                        |s, on| s.auto_clips.cs2.knife = on,
                    ),
                    switch(
                        "cs2 mvp",
                        "Rounds you are MVP in",
                        "",
                        s.cs2.mvp,
                        |s, on| s.auto_clips.cs2.mvp = on,
                    ),
                    switch("cs2 deaths", "Your deaths", "", s.cs2.deaths, |s, on| {
                        s.auto_clips.cs2.deaths = on
                    }),
                    switch(
                        "cs2 dm",
                        "Also in deathmatch",
                        "",
                        s.cs2.deathmatch,
                        |s, on| s.auto_clips.cs2.deathmatch = on,
                    ),
                ],
            ),
            section(
                "Rainbow Six Siege",
                vec![
                    switch(
                        "siege",
                        "Clip Rainbow Six Siege",
                        "Found in the replays that the game writes, after each round or match",
                        s.siege.on,
                        |s, on| s.auto_clips.siege.on = on,
                    ),
                    games::replay_row(true, cx),
                    slide(
                        "siege kills",
                        "Kills in a round",
                        "",
                        kills(s.siege.kills),
                        1. ..=5.,
                        1.,
                        |s, v| s.auto_clips.siege.kills = v as u32,
                    ),
                    switch(
                        "siege heads",
                        "Every headshot",
                        "",
                        s.siege.headshots,
                        |s, on| s.auto_clips.siege.headshots = on,
                    ),
                ],
            ),
            section(
                "Fortnite",
                vec![
                    switch(
                        "fort",
                        "Clip Fortnite",
                        "Found in the replays that the game writes, after each match",
                        s.fortnite.on,
                        |s, on| s.auto_clips.fortnite.on = on,
                    ),
                    games::replay_row(false, cx),
                    slide(
                        "fort kills",
                        "Eliminations close together",
                        "",
                        kills(s.fortnite.kills),
                        1. ..=5.,
                        1.,
                        |s, v| s.auto_clips.fortnite.kills = v as u32,
                    ),
                    switch("fort knocks", "Knocks", "", s.fortnite.knocks, |s, on| {
                        s.auto_clips.fortnite.knocks = on
                    }),
                    switch("fort wins", "Victories", "", s.fortnite.wins, |s, on| {
                        s.auto_clips.fortnite.wins = on
                    }),
                ],
            ),
            section(
                "Other games",
                vec![switch(
                    "loud",
                    "Loud moments",
                    "Big fights and shouting, found by their sound",
                    s.loud_moments,
                    |s, on| s.auto_clips.loud_moments = on,
                )],
            ),
        ]
    }

    fn overlay(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let s = prefs(cx).overlay.clone();
        let corners = vec![
            (Corner::TopLeft, "Top left"),
            (Corner::TopRight, "Top right"),
            (Corner::BottomLeft, "Bottom left"),
            (Corner::BottomRight, "Bottom right"),
        ];
        let sounds = vec![
            (ClipSound::None, "None"),
            (ClipSound::Tick, "Tick"),
            (ClipSound::Chime, "Chime"),
            (ClipSound::Shutter, "Shutter"),
        ];
        vec![
            section(
                "Notes over the game",
                vec![
                    switch(
                        "notes",
                        "Show when a clip is saved",
                        "A small note for two seconds. It is not in the recording",
                        s.notes,
                        |s, on| s.overlay.notes = on,
                    ),
                    choose("corner", "Where", "", corners, s.corner, |s, v| {
                        s.overlay.corner = v
                    }),
                    switch(
                        "quiet",
                        "Wait until the round is over",
                        "For automatic clips, so nothing appears in a fight",
                        s.quiet_in_rounds,
                        |s, on| s.overlay.quiet_in_rounds = on,
                    ),
                ],
            ),
            section(
                "Sound",
                vec![
                    choose(
                        "sound",
                        "When a clip is saved",
                        "",
                        sounds,
                        s.sound,
                        |s, v| s.overlay.sound = v,
                    ),
                    slide(
                        "sound loud",
                        "Volume",
                        "",
                        (s.sound_volume, format!("{:.0}%", s.sound_volume * 100.)),
                        0. ..=1.,
                        0.05,
                        |s, v| s.overlay.sound_volume = v,
                    ),
                ],
            ),
        ]
    }

    fn storage(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let s = prefs(cx).storage.clone();
        let entity = store(cx);
        let (folder, bytes, count) = {
            let store = entity.read(cx);
            (
                store.folder().map(|f| f.to_owned()),
                store.bytes(),
                store.clips().count(),
            )
        };
        let shown = folder.clone().unwrap_or_default().display().to_string();
        let limit = if s.limit == 0 {
            "No limit".into()
        } else {
            format!("{} GB", s.limit)
        };
        let buffer = s
            .buffer
            .as_ref()
            .map_or("Picked automatically".into(), |b| b.display().to_string());
        let part = if s.limit > 0 {
            bytes as f32 / (u64::from(s.limit) << 30) as f32
        } else {
            0.
        };
        vec![
            div()
                .mt(px(26.))
                .p(px(20.))
                .rounded(theme::PANEL_CORNER)
                .bg(theme::panel())
                .child(
                    div()
                        .mb(px(12.))
                        .flex()
                        .child(heading(format::bytes(bytes)).text_size(px(22.)))
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child(format::count(count, "clip")),
                        ),
                )
                .child(crate::controls::progress_bar(part).h(px(8.))),
            section(
                "Clips",
                vec![
                    row(
                        "Folder",
                        "",
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .max_w(px(330.))
                                    .truncate()
                                    .text_color(theme::text_muted())
                                    .child(shown),
                            )
                            .child(
                                Button::new("open", "Open")
                                    .icon("folder-open-bold")
                                    .on_click(move |_, _, cx| {
                                        if let Some(folder) = &folder {
                                            cx.open_with_system(folder);
                                        }
                                    }),
                            )
                            .child(
                                Button::new("change", "Change")
                                    .on_click(|_, window, cx| folder::ask_for_library(window, cx)),
                            ),
                    ),
                    slide(
                        "limit",
                        "Most space clips may take",
                        "When it is full, the oldest clips that are not favorites go to the trash",
                        (s.limit as f32, limit),
                        0. ..=1000.,
                        10.,
                        |s, v| s.storage.limit = v as u32,
                    ),
                    slide(
                        "trash",
                        "Keep the trash for",
                        "",
                        (s.trash_days as f32, format!("{} days", s.trash_days)),
                        1. ..=90.,
                        1.,
                        |s, v| s.storage.trash_days = v as u32,
                    ),
                ],
            ),
            section(
                "While playing",
                vec![row(
                    "Folder for the last minutes",
                    "Best on a drive your games are not on",
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .max_w(px(330.))
                                .truncate()
                                .text_color(theme::text_muted())
                                .child(buffer),
                        )
                        .child(Button::new("buffer", "Change").on_click(|_, _, cx| {
                            folder::pick(cx, |new, cx| {
                                cx.update(|cx| set_prefs(cx, |s| s.storage.buffer = Some(new)));
                            })
                        })),
                )],
            ),
        ]
    }

    fn editor(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let s = prefs(cx).editor.clone();
        vec![
            section("New exports", {
                let mut rows = vec![switch(
                    "original",
                    "As good as the clips",
                    "Same resolution and frame rate, and nothing visible is lost. Clips that were only cut are copied exactly",
                    s.export_original,
                    |s, on| s.editor.export_original = on,
                )];
                if !s.export_original {
                    rows.push(choose(
                        "height",
                        "Resolution",
                        "",
                        vec![
                            (720, "720p"),
                            (1080, "1080p"),
                            (1440, "1440p"),
                            (2160, "4K"),
                        ],
                        s.export_height,
                        |s, v| s.editor.export_height = v,
                    ));
                    rows.push(choose(
                        "efps",
                        "Pictures per second",
                        "",
                        vec![(30, "30"), (60, "60"), (120, "120")],
                        s.export_fps,
                        |s, v| s.editor.export_fps = v,
                    ));
                    rows.push(slide(
                        "ebit",
                        "Quality",
                        "",
                        (
                            s.export_bitrate as f32,
                            format!("{} Mbit/s", s.export_bitrate),
                        ),
                        4. ..=100.,
                        2.,
                        |s, v| s.editor.export_bitrate = v as u32,
                    ));
                }
                rows
            }),
            section("Copying clips", {
                let mut rows = vec![switch(
                    "limit",
                    "Keep copies below a size limit",
                    "For chats that refuse large files. The picture gets worse, so this is off unless you want it",
                    s.limit_copies,
                    |s, on| s.editor.limit_copies = on,
                )];
                if s.limit_copies {
                    rows.push(choose(
                        "size",
                        "Limit",
                        "Discord takes 20 MB without Nitro and 500 MB with it",
                        vec![
                            (10, "10 MB"),
                            (20, "20 MB"),
                            (50, "50 MB"),
                            (100, "100 MB"),
                            (500, "500 MB"),
                        ],
                        s.copy_size,
                        |s, v| s.editor.copy_size = v,
                    ));
                }
                rows
            }),
            section(
                "While editing",
                vec![
                    switch(
                        "snap",
                        "Snap to edges",
                        "Blocks stick to the playhead, to beats and to each other",
                        s.snapping,
                        |s, on| s.editor.snapping = on,
                    ),
                    choose(
                        "scale",
                        "Preview quality",
                        "Lower is smoother on slow PCs. Exports are not affected",
                        vec![(100, "Full"), (75, "High"), (50, "Half")],
                        (s.preview_scale * 100.) as i32,
                        |s, v| s.editor.preview_scale = v as f32 / 100.,
                    ),
                ],
            ),
        ]
    }

    fn appearance(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let s = prefs(cx).window.clone();
        let colors = theme::ACCENTS.iter().map(|&(hex, name)| {
            let on = s.accent == hex;
            div()
                .id(name)
                .size(px(30.))
                .rounded_full()
                .bg(rgb(hex))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .when(on, |s| s.shadow(theme::ring()))
                .hover(|s| s.opacity(0.85))
                .tooltip(overlay::tip(name))
                .on_click(move |_, _, cx| set_prefs(cx, |s| s.window.accent = hex))
        });
        let colors = div()
            .flex()
            .gap(px(10.))
            .children(colors.collect::<Vec<_>>());
        vec![
            section(
                "Look",
                vec![
                    row(
                        "Color",
                        "For main buttons and whatever is switched on",
                        colors,
                    ),
                    switch("moving", "Animations", "", s.animations, |s, on| {
                        s.window.animations = on;
                        theme::set_still(!on);
                    }),
                    switch(
                        "hover",
                        "Play clips under the mouse",
                        "Without sound, in the library",
                        s.hover_play,
                        |s, on| s.window.hover_play = on,
                    ),
                ],
            ),
            section(
                "Window",
                vec![
                    switch(
                        "startup",
                        "Start with Windows",
                        "Only the recorder. This window stays closed",
                        s.start_with_windows,
                        |s, on| {
                            s.window.start_with_windows = on;
                            recorder::start_with_windows(on);
                        },
                    ),
                    switch(
                        "games",
                        "Close when a game starts",
                        "So the window costs nothing while you play",
                        s.close_for_games,
                        |s, on| s.window.close_for_games = on,
                    ),
                ],
            ),
        ]
    }

    fn performance(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let status = recorder::status(cx);
        let tile = |picture: &'static str, value: String, name: &'static str| {
            div()
                .w(px(246.))
                .p(px(18.))
                .rounded(theme::PANEL_CORNER)
                .bg(theme::panel())
                .child(icon(picture, 20., theme::accent()))
                .child(div().mt(px(10.)).child(heading(value).text_size(px(20.))))
                .child(div().text_color(theme::text_muted()).child(name))
        };
        let tiles: Vec<_> = status
            .numbers()
            .into_iter()
            .map(|(picture, value, name)| tile(picture, value, name))
            .collect();
        let off = tiles.is_empty().then(|| {
            div()
                .rounded(theme::PANEL_CORNER)
                .bg(theme::panel())
                .child(row(
                    "It is off",
                    "While it runs, this shows how much memory and processor time it needs",
                    Button::new("recorder on", "Turn on")
                        .icon("power")
                        .on_click(|_, _, cx| recorder::turn_on(cx)),
                ))
        });
        vec![
            div()
                .mt(px(26.))
                .child(heading("The recorder right now").mb(px(10.)))
                .child(div().flex().flex_wrap().gap(px(12.)).children(tiles))
                .children(off),
            cost::section(cx),
            section("Other recorders", others::rows()),
            section(
                "How it stays light",
                vec![
                    row(
                        "Pictures stay on the graphics card",
                        "They go from the game straight to the video chip",
                        icon("check-circle-fill", 20., theme::green()),
                    ),
                    row(
                        "Nothing is put into your games",
                        "The recorder only looks from the outside and never reads a game's memory",
                        icon("check-circle-fill", 20., theme::green()),
                    ),
                    row(
                        "Heavy work waits",
                        "Clips are cut, mixed and searched after the match",
                        icon("check-circle-fill", 20., theme::green()),
                    ),
                ],
            ),
        ]
    }

    fn about(&self, cx: &App) -> Vec<Div> {
        let link = |id: &'static str, url: &'static str| {
            Button::new(id, "Open")
                .after("arrow-square-out-bold")
                .on_click(move |_, _, cx| cx.open_url(url))
        };
        vec![
            section(
                "This program",
                vec![
                    news::line(cx),
                    switch(
                        "updates",
                        "Tell me about new versions",
                        "Asks GitHub for the latest one now and then, but never while you play",
                        prefs(cx).window.updates == Some(true),
                        |s, on| s.window.updates = Some(on),
                    ),
                    row(
                        "Project page",
                        "The source code, and what is new",
                        link("project", "https://github.com/crckndev/haymaker"),
                    ),
                    row(
                        "Report a problem",
                        "Or suggest something",
                        link("problem", "https://github.com/crckndev/haymaker/issues"),
                    ),
                    row(
                        "License",
                        "Free software under the GNU General Public License 3.0",
                        link("gpl", "https://www.gnu.org/licenses/gpl-3.0.html"),
                    ),
                    row(
                        "Privacy",
                        "No accounts, no telemetry. Clips never leave this PC unless you share them",
                        icon("shield-check-fill", 22., theme::green()),
                    ),
                ],
            ),
            section(
                "Made with",
                vec![
                    row(
                        "Phosphor Icons",
                        "MIT License",
                        link("phosphor", "https://phosphoricons.com"),
                    ),
                    row(
                        "GPUI",
                        "Apache License 2.0",
                        link("gpui", "https://www.gpui.rs"),
                    ),
                    row(
                        "SQLite",
                        "Public domain",
                        link("sqlite", "https://sqlite.org"),
                    ),
                ],
            ),
        ]
    }

    fn mouse(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let (Some(index), Some(hotkey)) = (self.listening, mouse_key(event)) {
            cx.stop_propagation();
            self.listening = None;
            set_prefs(cx, |s| *KEYS[index].2(s) = Some(hotkey));
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.pad_listening.take().is_some() {
            cx.stop_propagation();
            return cx.notify();
        }
        let Some(index) = self.listening else {
            return;
        };
        cx.stop_propagation();
        if event.keystroke.key == "escape" {
            self.listening = None;
        } else if let Some(hotkey) = hotkey_of(&event.keystroke) {
            self.listening = None;
            set_prefs(cx, |s| *KEYS[index].2(s) = Some(hotkey));
        }
        cx.notify();
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let place = PAGES
            .iter()
            .position(|page| page.0 == self.page)
            .unwrap_or(0);
        let slide = motion::slide("pages", window, cx);
        let highlight = slide.highlight(Some(place), |place, strength, window| {
            let color = theme::control().opacity(strength);
            window.paint_quad(fill(place, color).corner_radii(px(10.)));
        });
        let list = PAGES.iter().enumerate().map(|(index, &(name, picture))| {
            let on = self.page == name;
            let touch = motion::touch(&name.into(), window, cx);
            let hover = touch.hover;
            let bright = if on { 1. } else { hover };
            let color = theme::mix(theme::text_muted(), theme::text(), bright);
            let picture = if on {
                format!("{picture}-fill")
            } else {
                picture.to_owned()
            };
            let line = div()
                .id(name)
                .role(Role::Tab)
                .aria_selected(on)
                .tab_index(0)
                .relative()
                .h(px(40.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .cursor_pointer()
                .when(!on && hover > 0.01, |s| {
                    s.bg(theme::control().opacity(0.6 * hover))
                })
                .focus_visible(|s| s.shadow(theme::ring()))
                .child(slide.mark(index))
                .child(scaled(
                    icon(picture, 19., color),
                    1. + 0.1 * hover - 0.18 * touch.press,
                ))
                .child(div().relative().left(px(3. * hover)).child(name))
                .on_click(cx.listener(move |page, _, _, cx| page.show(name, cx)));
            touch.attach(line)
        });
        let list: Vec<_> = list.collect();
        let sections = match self.page {
            "Sound" => self.sound(cx),
            "Keys and voice" => self.keys(window, cx),
            "Auto clips" => self.auto_clips(cx),
            "Overlay" => self.overlay(cx),
            "Storage" => self.storage(cx),
            "Editor" => self.editor(cx),
            "Appearance" => self.appearance(cx),
            "Performance" => self.performance(cx),
            "About" => self.about(cx),
            _ => self.recording(window, cx),
        };
        let sections = sections.into_iter().enumerate();
        let sections = sections.map(|(index, part)| part.arrive(1 + index, window, cx));
        let sections: Vec<_> = sections.collect();
        let content = div()
            .max_w(px(820.))
            .mx_auto()
            .px(px(theme::GUTTER))
            .pt(px(18.))
            .pb(px(60.))
            .child(title(self.page))
            .children(sections);
        div()
            .id("settings")
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_any_mouse_down(cx.listener(Self::mouse))
            .child(
                div()
                    .w(px(212.))
                    .flex_none()
                    .h_full()
                    .p(px(14.))
                    .pt(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .border_r_1()
                    .border_color(theme::line())
                    .relative()
                    .child(highlight)
                    .children(list),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .child(Scroller::new("settings", content).key(place as u64)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::hotkey_of;
    use gpui::Keystroke;

    #[test]
    fn understands_pressed_keys() {
        for (pressed, name) in [
            ("f9", "F9"),
            ("ctrl-shift-s", "Ctrl+Shift+S"),
            ("alt-pageup", "Alt+Page Up"),
            ("home", "Home"),
        ] {
            let hotkey = hotkey_of(&Keystroke::parse(pressed).unwrap());
            assert_eq!(hotkey.map(|h| h.to_string()).as_deref(), Some(name));
        }
        assert!(hotkey_of(&Keystroke::parse("shift-shift").unwrap()).is_none());
    }
}
