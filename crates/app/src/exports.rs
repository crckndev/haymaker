//! Making video files from clips and edits, one after the other in the background.

use crate::controls::{Button, Segments, Select, Slider, heading, icon, nothing, progress_bar};
use crate::edits::Finished;
use crate::overlay::{self, Entry};
use crate::store::{prefs, store, unix_time};
use crate::text_field::{Changed, TextField, boxed};
use crate::{editor, format, graphics, pictures, theme};
use edit::model::*;
use edit::{ExportSettings, Limit};
use gpui::prelude::*;
use gpui::*;
use library::{Export, Game, Kind, NewClip, NewMatch, Track, TrackKind};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;
use windows::Win32::Foundation::{HANDLE, POINT};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{CF_HDROP, DROPEFFECT_COPY};
use windows::Win32::UI::Shell::DROPFILES;
use windows::core::w;

/// Heights to choose from. For upright videos it is the width.
const HEIGHTS: [u32; 6] = [2160, 1440, 1080, 720, 540, 480];
const RATES: [u32; 3] = [30, 60, 120];
/// Size limits in megabytes.
const SIZES: [(u32, &str); 6] = [
    (10, "10 MB"),
    (20, "20 MB"),
    (50, "50 MB"),
    (100, "100 MB"),
    (200, "200 MB"),
    (500, "500 MB"),
];

#[derive(Default)]
struct Progress {
    /// Parts of a thousand.
    done: AtomicU32,
    stop: AtomicBool,
}

enum State {
    Waiting,
    Running,
    Done,
    Failed(String),
}

struct Job {
    id: u64,
    name: String,
    project: Arc<Project>,
    settings: ExportSettings,
    /// Puts the finished file on the clipboard.
    copy: bool,
    progress: Arc<Progress>,
    state: State,
}

/// Everything that is being exported, and what was since the window opened.
#[derive(Default)]
pub struct Exports {
    jobs: Vec<Job>,
    next: u64,
}

struct Handle(Entity<Exports>);

impl Global for Handle {}

pub fn install(cx: &mut App) -> Entity<Exports> {
    let exports = cx.new(|_| Exports::default());
    cx.set_global(Handle(exports.clone()));
    exports
}

pub fn exports(cx: &App) -> Entity<Exports> {
    cx.global::<Handle>().0.clone()
}

/// Whether closing the window would cut an export off.
pub fn is_busy(cx: &App) -> bool {
    exports(cx).read(cx).open().next().is_some()
}

/// A name that Windows accepts for a file.
pub fn file_name(name: &str) -> String {
    let clean = |c: char| {
        if c.is_control() || "\\/:*?\"<>|".contains(c) {
            ' '
        } else {
            c
        }
    };
    let name: String = name.chars().map(clean).take(90).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name.trim_matches(['.', ' ']);
    // Windows keeps these for devices, and all of COM1 to COM9 and LPT1 to LPT9.
    let small = name.to_lowercase();
    let port = small.strip_prefix("com").or(small.strip_prefix("lpt"));
    let port = port.is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    if name.is_empty() || port || ["con", "prn", "aux", "nul"].contains(&small.as_str()) {
        "Video".into()
    } else {
        name.into()
    }
}

/// The same name with a number, if there is a file with it already.
fn free_file(folder: &Path, name: &str, end: &str) -> PathBuf {
    let numbered = (2..).map(|n| folder.join(format!("{name} ({n}).{end}")));
    let mut all = std::iter::once(folder.join(format!("{name}.{end}"))).chain(numbered);
    all.find(|file| !file.exists()).unwrap_or_default()
}

fn folder(cx: &App) -> PathBuf {
    store(cx)
        .read(cx)
        .folder()
        .map(|f| f.join("Exports"))
        .unwrap_or_default()
}

impl Exports {
    fn open(&self) -> impl Iterator<Item = &Job> {
        self.jobs
            .iter()
            .filter(|job| matches!(job.state, State::Waiting | State::Running))
    }

    fn add(
        &mut self,
        name: String,
        project: Arc<Project>,
        settings: ExportSettings,
        copy: bool,
        cx: &mut Context<Self>,
    ) {
        let id = self.next;
        self.next += 1;
        self.jobs.push(Job {
            id,
            name,
            project,
            settings,
            copy,
            progress: Arc::default(),
            state: State::Waiting,
        });
        self.go_on(cx);
        cx.notify();
    }

    /// Starts the next export unless one is running.
    fn go_on(&mut self, cx: &mut Context<Self>) {
        if self
            .jobs
            .iter()
            .any(|job| matches!(job.state, State::Running))
        {
            return;
        }
        let gpu = graphics::gpu(cx);
        let Some(job) = self
            .jobs
            .iter_mut()
            .find(|job| matches!(job.state, State::Waiting))
        else {
            return;
        };
        let Some(gpu) = gpu else {
            job.state = State::Failed("The graphics card is not ready".into());
            return;
        };
        job.state = State::Running;
        let (id, project, settings, progress) = (
            job.id,
            job.project.clone(),
            job.settings.clone(),
            job.progress.clone(),
        );
        let (send, mut done) = futures::channel::oneshot::channel();
        // A thread of its own, because this takes far longer than what the shared ones are for.
        std::thread::spawn(move || {
            let result = settings
                .file
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .map_err(|e| e.to_string())
                .and_then(|()| {
                    edit::export(&gpu, &project, &settings, |part| {
                        progress
                            .done
                            .store((part * 1000.) as u32, Ordering::Relaxed);
                        !progress.stop.load(Ordering::Relaxed)
                    })
                    .map_err(|e| e.to_string())
                });
            let _ = send.send(result);
        });
        cx.spawn(async move |exports, cx| {
            let result = loop {
                let tick = cx.background_executor().timer(Duration::from_millis(150));
                match futures::future::select(&mut done, std::pin::pin!(tick)).await {
                    futures::future::Either::Left((result, _)) => {
                        break result.unwrap_or(Err("It stopped".into()));
                    }
                    futures::future::Either::Right(_) => {
                        if exports.update(cx, |_, cx| cx.notify()).is_err() {
                            return;
                        }
                    }
                }
            };
            let _ = exports.update(cx, |exports: &mut Self, cx| {
                exports.finished(id, result, cx)
            });
        })
        .detach();
    }

    fn finished(
        &mut self,
        id: u64,
        result: Result<edit::ExportReport, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.jobs.iter().position(|job| job.id == id) else {
            return;
        };
        let job = &mut self.jobs[place];
        match result {
            Ok(report) => {
                job.state = State::Done;
                let file = job.settings.file.clone();
                let export = Export {
                    id: 0,
                    name: file
                        .file_stem()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                    file: file.clone(),
                    created: unix_time(),
                    length_ms: (report.length / 1000) as u32,
                    bytes: report.bytes,
                };
                store(cx).update(cx, |s, cx| s.add_export(&export, cx));
                if job.copy {
                    copy_file(&file);
                    let text = format!(
                        "Copied, {}. Paste it anywhere.",
                        format::bytes(report.bytes)
                    );
                    overlay::note("check-circle-fill", text, cx);
                } else {
                    let show = move |_: &mut Window, cx: &mut App| cx.reveal_path(&file);
                    overlay::note_with(
                        "check-circle-fill",
                        format!("{} is ready", job.name),
                        "Show in folder",
                        show,
                        cx,
                    );
                }
            }
            Err(_) if job.progress.stop.load(Ordering::Relaxed) => drop(self.jobs.remove(place)),
            Err(problem) => {
                overlay::note(
                    "warning-circle-fill",
                    format!("The export did not work: {problem}"),
                    cx,
                );
                job.state = State::Failed(problem);
            }
        }
        self.go_on(cx);
        cx.notify();
    }

    fn cancel(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(place) = self.jobs.iter().position(|job| job.id == id) {
            self.jobs[place]
                .progress
                .stop
                .store(true, Ordering::Relaxed);
            // The one that is running ends by itself.
            if !matches!(self.jobs[place].state, State::Running) {
                self.jobs.remove(place);
            }
        }
        cx.notify();
    }
}

/// The button in the top bar. Shows how far the current export is.
pub fn button(cx: &App) -> Button {
    let state = exports(cx).read(cx);
    let done = |job: &Job| job.progress.done.load(Ordering::Relaxed);
    let open = state.open().count();
    let running = state.open().map(done).max().unwrap_or(0);
    let button = if open > 0 {
        let more = if open > 1 {
            format!("  +{}", open - 1)
        } else {
            String::new()
        };
        Button::new("exports", format!("{}%{more}", running / 10))
            .icon("export-bold")
            .normal()
    } else {
        Button::icon_only("exports", "tray-arrow-down", "Finished videos")
    };
    button.on_click(|event, window, cx| {
        let view = cx.new(|cx| {
            cx.observe(&exports(cx), |_, _, cx| cx.notify()).detach();
            cx.observe(&store(cx), |_, _, cx| cx.notify()).detach();
            ExportList
        });
        let at = event.position();
        // Its right side stays inside of the window.
        let left = (f32::from(window.viewport_size().width) - 392.).min(f32::from(at.x) - 190.);
        let place = Bounds::new(
            point(px(left), px(theme::TOP_BAR - 10.)),
            size(px(1.), px(1.)),
        );
        overlay::panel_below(place, view.into(), window, cx);
    })
}

struct ExportList;

impl Render for ExportList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = exports(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        for job in state
            .read(cx)
            .jobs
            .iter()
            .filter(|job| !matches!(job.state, State::Done))
        {
            let id = job.id;
            let done = job.progress.done.load(Ordering::Relaxed);
            let text: SharedString = match &job.state {
                State::Waiting => "Waiting".into(),
                State::Failed(problem) => problem.clone().into(),
                _ => format!("{}%", done / 10).into(),
            };
            let failed = matches!(job.state, State::Failed(_));
            let state = state.clone();
            rows.push(
                div()
                    .p(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(icon(
                                if failed {
                                    "warning-circle-fill"
                                } else {
                                    "film-strip-fill"
                                },
                                18.,
                                if failed {
                                    theme::red()
                                } else {
                                    theme::accent()
                                },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(job.name.clone()),
                            )
                            .child(
                                div()
                                    .max_w(px(150.))
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(theme::text_muted())
                                    .child(text),
                            )
                            .child(
                                Button::icon_only(
                                    ("cancel", id),
                                    "x-bold",
                                    if failed { "Remove" } else { "Cancel" },
                                )
                                .small()
                                .on_click(move |_, _, cx| {
                                    state.update(cx, |s, cx| s.cancel(id, cx))
                                }),
                            ),
                    )
                    .when(!failed, |s| {
                        s.child(progress_bar(done as f32 / 1000.).mt(px(8.)))
                    })
                    .into_any_element(),
            );
        }
        let finished: Vec<Export> = store(cx)
            .read(cx)
            .exports
            .iter()
            .take(12)
            .cloned()
            .collect();
        for export in finished {
            rows.push(finished_row(&export, window, cx).into_any_element());
        }
        let none = rows.is_empty();
        let where_to = folder(cx);
        div()
            .w(px(380.))
            .p(px(8.))
            .rounded(theme::PANEL_CORNER)
            .bg(theme::panel())
            .border_1()
            .border_color(theme::line_strong())
            .shadow(theme::shadow())
            .child(
                div()
                    .h(px(38.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(heading("Finished videos").text_size(px(14.)))
                    .child(
                        Button::new("folder", "Open folder")
                            .icon("folder-open")
                            .small()
                            .off(!where_to.is_dir())
                            .on_click(move |_, _, cx| cx.open_with_system(&where_to)),
                    ),
            )
            .map(|s| {
                if none {
                    s.child(div().h(px(230.)).child(nothing(
                        "export-fill",
                        "Nothing yet",
                        "Videos that you export are listed here, ready to drag into any chat.",
                    )))
                } else {
                    s.child(
                        div()
                            .id("exports list")
                            .max_h(px(430.))
                            .overflow_y_scroll()
                            .children(rows),
                    )
                }
            })
    }
}

fn finished_row(export: &Export, _: &mut Window, _: &mut App) -> impl IntoElement + use<> {
    let id = export.id;
    let gone = !export.file.is_file();
    let (open, copy, show) = (
        export.file.clone(),
        export.file.clone(),
        export.file.clone(),
    );
    let dragged = Finished::new(export);
    div()
        .id(("export", id as u64))
        .group("export")
        .p(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(9.))
        .when(gone, |s| s.opacity(0.45))
        .when(!gone, |s| {
            s.cursor_pointer()
                .hover(|s| s.bg(theme::control()))
                .on_click(move |event: &ClickEvent, _, cx| {
                    if event.click_count() == 2 {
                        cx.open_with_system(&open);
                    }
                })
        })
        .child(icon("video-fill", 18., theme::text_muted()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(export.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::text_muted())
                        .child(if gone {
                            "The file is gone".to_owned()
                        } else {
                            format!(
                                "{}, {}, {}",
                                format::length(export.length_ms),
                                format::bytes(export.bytes),
                                format::when(export.created, unix_time())
                            )
                        }),
                ),
        )
        .child(
            Button::icon_only(("copy", id as u64), "copy-bold", "Copy the file")
                .small()
                .off(gone)
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    copy_file(&copy);
                    overlay::note("check-circle-fill", "Copied. Paste it anywhere.", cx);
                }),
        )
        .child(
            Button::icon_only(("show", id as u64), "folder-open-bold", "Show in folder")
                .small()
                .off(gone)
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cx.reveal_path(&show);
                }),
        )
        .when(!gone, |s| {
            s.on_drag(dragged, |file, _, _, cx| cx.new(|_| file.clone()))
                .external_drag_payload(|file: &Finished, _, _| file.payload())
        })
}

/// Width and height of a video whose short side has this many pixels.
fn sized(project: &Project, height: u32) -> (u32, u32) {
    let (w, h) = (project.width.max(2), project.height.max(2));
    let scale = f64::from(height) / f64::from(w.min(h));
    let even = |length: u32| (((f64::from(length) * scale / 2.).round() as u32) * 2).max(2);
    (even(w), even(h))
}

/// A clip as an edit with nothing but itself, in its own shape.
fn clip_project(id: i64, cx: &App) -> Option<Project> {
    let clip = store(cx).read(cx).find(id).map(|(_, clip)| clip.clone())?;
    let mut project = Project {
        name: clip.title.clone(),
        width: clip.size.0,
        height: clip.size.1,
        fps: clip.fps.clamp(24, 120),
        ..Default::default()
    };
    project.append(editor::clip_item(&clip), 0);
    Some(project)
}

/// Makes a file with one sound track and puts it on the clipboard. Without a limit, the picture
/// stays exactly as it was recorded.
fn copy_with(id: i64, megabytes: Option<u32>, cx: &mut App) {
    let Some(project) = clip_project(id, cx) else {
        return;
    };
    let source = project.width.min(project.height);
    let (mut height, mut fps, mut limit) = (source, project.fps, Limit::Original);
    let mut name = project.name.clone();
    if let Some(megabytes) = megabytes {
        let bytes = u64::from(megabytes) * 1_000_000;
        (height, fps, _) = edit::fitting(bytes, project.length(), source, project.fps);
        limit = Limit::Size(bytes);
        name = format!("{name} {megabytes} MB");
        overlay::note(
            "copy",
            format!("Making a {height}p file under {megabytes} MB…"),
            cx,
        );
    }
    let settings = ExportSettings {
        file: free_file(&folder(cx), &file_name(&name), "mp4"),
        size: sized(&project, height),
        fps,
        limit,
        hevc: false,
        range: None,
    };
    let title = project.name.clone();
    exports(cx).update(cx, |s, cx| {
        s.add(title, Arc::new(project), settings, true, cx)
    });
}

pub fn copy_clip(id: i64, _: &mut Window, cx: &mut App) {
    let known = &prefs(cx).editor;
    let limit = known.limit_copies.then_some(known.copy_size);
    copy_with(id, limit, cx);
}

/// Other ways to copy a clip, for the arrow next to the button.
pub fn sizes(id: i64) -> Vec<Entry> {
    let mut entries = vec![
        Entry::new("Full quality", move |_, cx| copy_with(id, None, cx)).icon("medal"),
        Entry::heading("Smaller, with less quality"),
    ];
    entries.extend(SIZES.iter().map(|&(megabytes, name)| {
        Entry::new(name, move |_, cx| copy_with(id, Some(megabytes), cx))
    }));
    entries
}

pub fn ask_for_clip(id: i64, window: &mut Window, cx: &mut App) {
    if let Some(project) = clip_project(id, cx) {
        ask_for_project(Arc::new(project), window, cx);
    }
}

pub fn ask_for_project(project: Arc<Project>, window: &mut Window, cx: &mut App) {
    if project.length() == 0 {
        return overlay::note("export", "There is nothing to export yet", cx);
    }
    let known = prefs(cx).editor.clone();
    let view = cx.new(|cx| {
        let name = cx.new(|cx| {
            let mut field = TextField::new("Name", cx);
            field.set_text(&project.name, cx);
            field
        });
        cx.subscribe(&name, |_, _, _: &Changed, cx| cx.notify())
            .detach();
        let mut dialog = Dialog {
            preset: if known.export_original { 0 } else { 3 },
            aim: if known.export_original {
                Aim::Original
            } else {
                Aim::Quality
            },
            height: known.export_height,
            fps: known.export_fps,
            bitrate: known.export_bitrate.clamp(2, 100),
            megabytes: known.copy_size,
            hevc: false,
            folder: folder(cx),
            name,
            picture: None,
            project,
        };
        dialog.draw_picture(cx);
        dialog
    });
    overlay::dialog(view.into(), window, cx);
}

/// Ready-made settings: name, icon, what it is for.
const PRESETS: [(&str, &str, &str); 5] = [
    ("Original", "medal", "Nothing visible is lost"),
    ("YouTube", "youtube-logo", "1440p, looks sharper there"),
    ("Shorts, TikTok", "tiktok-logo", "1080p, 60 fps"),
    ("My settings", "sliders-horizontal", "From the settings"),
    ("Smaller file", "file-arrow-down", "Stays below a limit"),
];

/// What decides how good the picture gets.
#[derive(Clone, Copy, PartialEq)]
enum Aim {
    Original,
    Quality,
    Size,
}

struct Dialog {
    project: Arc<Project>,
    preset: usize,
    aim: Aim,
    height: u32,
    fps: u32,
    /// Megabits a second.
    bitrate: u32,
    megabytes: u32,
    hevc: bool,
    folder: PathBuf,
    name: Entity<TextField>,
    picture: Option<Arc<RenderImage>>,
}

impl Dialog {
    fn use_preset(&mut self, preset: usize, cx: &mut Context<Self>) {
        self.preset = preset;
        let known = prefs(cx).editor.clone();
        (self.aim, self.hevc) = (Aim::Quality, false);
        match preset {
            0 => self.aim = Aim::Original,
            1 => (self.height, self.fps, self.bitrate) = (1440, self.project.fps.max(60), 60),
            2 => (self.height, self.fps, self.bitrate) = (1080, 60, 30),
            4 => (self.aim, self.megabytes) = (Aim::Size, known.copy_size),
            _ => {
                (self.height, self.fps, self.bitrate) =
                    (known.export_height, known.export_fps, known.export_bitrate)
            }
        }
        cx.notify();
    }

    /// Short side of the largest footage in the edit.
    fn source_height(&self) -> u32 {
        let items = self.project.tracks.iter().flat_map(|t| &t.items);
        let sizes = items.filter_map(|i| match &i.content {
            Content::Video(v) => Some(v.size.0.min(v.size.1)),
            _ => None,
        });
        sizes.max().unwrap_or(1080)
    }

    fn settings(&self, cx: &App) -> ExportSettings {
        let source = self.source_height();
        let (height, fps, limit) = match self.aim {
            Aim::Original => (source, self.project.fps, Limit::Original),
            Aim::Quality => (
                self.height,
                self.fps,
                Limit::Bitrate(self.bitrate * 1_000_000),
            ),
            Aim::Size => {
                let bytes = u64::from(self.megabytes) * 1_000_000;
                let (height, fps, _) =
                    edit::fitting(bytes, self.project.length(), source, self.project.fps);
                (height, fps, Limit::Size(bytes))
            }
        };
        let name = file_name(&self.name.read(cx).text());
        let hevc = self.hevc && self.aim != Aim::Original;
        ExportSettings {
            file: free_file(&self.folder, &name, "mp4"),
            size: sized(&self.project, height),
            fps,
            limit,
            hevc,
            range: None,
        }
    }

    /// Bytes that the file will have, more or less.
    fn estimate(&self, settings: &ExportSettings) -> u64 {
        let seconds = self.project.length() as f64 / 1e6;
        let with = |rate: f64| (seconds * (rate + 192_000.) / 8.) as u64;
        match settings.limit {
            Limit::Size(bytes) => bytes.min(with(60e6)),
            Limit::Bitrate(rate) => with(f64::from(rate)),
            Limit::Original => {
                // An exact copy is as large as its part of the clip.
                let part = edit::untouched(&self.project).and_then(|item| match &item.content {
                    Content::Video(v) => {
                        let bytes = std::fs::metadata(&v.file).ok()?.len();
                        Some((bytes as f64 * v.span as f64 / v.full.max(1) as f64) as u64)
                    }
                    _ => None,
                });
                part.unwrap_or_else(|| {
                    with(f64::from(edit::original_rate(
                        &self.project,
                        settings.size,
                        settings.fps,
                    )))
                })
            }
        }
    }

    fn draw_picture(&mut self, cx: &mut Context<Self>) {
        let Some(gpu) = graphics::gpu(cx) else {
            return;
        };
        let project = self.project.clone();
        let long = 420. / project.width.max(project.height).max(1) as f32;
        let size = (
            ((project.width as f32 * long) as u32).max(2),
            ((project.height as f32 * long) as u32).max(2),
        );
        let drawn = cx
            .background_executor()
            .spawn(async move { edit::still(&gpu, &project, project.length() * 2 / 5, size).ok() });
        cx.spawn(async move |dialog, cx| {
            if let Some(picture) = drawn.await {
                let _ = dialog.update(cx, |dialog: &mut Self, cx| {
                    dialog.picture = Some(editor::drawable(vec![picture]));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Save here".into()),
        };
        let picked = cx.prompt_for_paths(options);
        cx.spawn(async move |dialog, cx| {
            if let Ok(Ok(Some(folders))) = picked.await
                && let Some(folder) = folders.into_iter().next()
            {
                let _ = dialog.update(cx, |dialog: &mut Self, cx| {
                    dialog.folder = folder;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.settings(cx);
        let (project, name) = (
            self.project.clone(),
            self.name.read(cx).text().trim().to_owned(),
        );
        let name = if name.is_empty() {
            project.name.clone()
        } else {
            name
        };
        if let Some(picture) = self.picture.take() {
            pictures::free(picture, cx);
        }
        overlay::close(window, cx);
        exports(cx).update(cx, |s, cx| s.add(name, project, settings, false, cx));
        overlay::note(
            "export-fill",
            "Exporting. You can go on in the meantime.",
            cx,
        );
    }
}

fn field(name: &'static str, control: impl IntoElement) -> Div {
    div()
        .min_h(px(38.))
        .flex()
        .items_center()
        .gap(px(14.))
        .child(
            div()
                .w(px(86.))
                .flex_none()
                .text_color(theme::text_muted())
                .child(name),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(control),
        )
}

impl Render for Dialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let set = |act: fn(&mut Self, usize)| {
            let me = me.clone();
            move |index: usize, _: &mut Window, cx: &mut App| {
                me.update(cx, |dialog, cx| {
                    act(dialog, index);
                    dialog.preset = usize::MAX;
                    cx.notify();
                })
            }
        };
        let settings = self.settings(cx);
        let presets = PRESETS
            .iter()
            .enumerate()
            .map(|(index, &(name, picture, about))| {
                let on = self.preset == index;
                let color = if on { theme::accent() } else { theme::text() };
                div()
                    .id(name)
                    .flex_1()
                    .p(px(10.))
                    .rounded(px(10.))
                    .bg(theme::control())
                    .border_1()
                    .border_color(if on {
                        theme::accent()
                    } else {
                        transparent_black()
                    })
                    .hover(|s| s.bg(theme::control_hover()))
                    .cursor_pointer()
                    .child(icon(format!("{picture}-fill"), 20., color))
                    .child(
                        div()
                            .mt(px(6.))
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(theme::text_muted())
                            .child(about),
                    )
                    .on_click(cx.listener(move |dialog, _, _, cx| dialog.use_preset(index, cx)))
            });
        let presets: Vec<_> = presets.collect();
        let picture = div()
            .w(px(250.))
            .h(px(250.))
            .flex_none()
            .rounded(px(10.))
            .bg(theme::back())
            .flex()
            .items_center()
            .justify_center()
            .children(self.picture.clone().map(|image| {
                let (w, h) = (self.project.width as f32, self.project.height as f32);
                let part = 234. / w.max(h);
                div()
                    .relative()
                    .w(px(w * part))
                    .h(px(h * part))
                    .child(pictures::paint(image, 0, px(6.)))
            }));
        let slider = me.clone();
        let known = SIZES.iter().position(|s| s.0 == self.megabytes);
        let quality = match self.aim {
            Aim::Original => div().text_color(theme::text_muted()).child(
                if edit::untouched(&self.project).is_some() {
                    "The recorded picture is copied exactly"
                } else {
                    "So much data that no difference is visible"
                },
            ),
            Aim::Size => div().child(
                Select::new(
                    "limit",
                    SIZES.map(|s| s.1),
                    known,
                    set(|dialog, n| dialog.megabytes = SIZES[n].0),
                )
                .width(150.),
            ),
            Aim::Quality => div()
                .flex_1()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div().flex_1().child(
                        Slider::new(
                            "bitrate",
                            self.bitrate as f32,
                            2. ..=100.,
                            move |value, _, _, cx| {
                                slider.update(cx, |dialog, cx| {
                                    (dialog.bitrate, dialog.preset) = (value as u32, usize::MAX);
                                    cx.notify();
                                })
                            },
                        )
                        .step(1.),
                    ),
                )
                .child(
                    div()
                        .w(px(72.))
                        .text_size(px(12.))
                        .child(format!("{} Mbit/s", self.bitrate)),
                ),
        };
        let heights = HEIGHTS.map(|h| format!("{h}p"));
        let options = div()
            .flex_1()
            .min_w_0()
            .child(field("Name", boxed(self.name.clone())))
            .child(field(
                "Save in",
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .child(format::short_path(&self.folder)),
                    )
                    .child(
                        Button::new("change", "Change…")
                            .small()
                            .normal()
                            .on_click(cx.listener(|dialog, _, _, cx| dialog.pick_folder(cx))),
                    ),
            ))
            .child(field(
                "Quality",
                Segments::new(
                    "by",
                    [("Original", None), ("Choose", None), ("File size", None)],
                    match self.aim {
                        Aim::Original => 0,
                        Aim::Quality => 1,
                        Aim::Size => 2,
                    },
                    set(|dialog, n| dialog.aim = [Aim::Original, Aim::Quality, Aim::Size][n]),
                ),
            ))
            .child(field(
                if self.aim == Aim::Size { "At most" } else { "" },
                quality,
            ))
            .child(field(
                "Picture",
                if self.aim == Aim::Quality {
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            Select::new(
                                "height",
                                heights,
                                HEIGHTS.iter().position(|h| *h == self.height),
                                set(|dialog, n| dialog.height = HEIGHTS[n]),
                            )
                            .width(104.),
                        )
                        .child(
                            Select::new(
                                "rate",
                                RATES.map(|r| format!("{r} fps")),
                                RATES.iter().position(|r| *r == self.fps),
                                set(|dialog, n| dialog.fps = RATES[n]),
                            )
                            .width(104.),
                        )
                } else {
                    div().child(format!(
                        "{}×{}, {} fps",
                        settings.size.0, settings.size.1, settings.fps
                    ))
                },
            ))
            .when(self.aim != Aim::Original, |s| {
                s.child(field(
                    "Format",
                    Segments::new(
                        "codec",
                        [("H.264, plays everywhere", None), ("H.265, smaller", None)],
                        usize::from(self.hevc),
                        set(|dialog, n| dialog.hevc = n == 1),
                    ),
                ))
            });
        let length = (self.project.length() / 1000) as u32;
        let bytes = format::bytes(self.estimate(&settings));
        let about = format!(
            "{} long, {} {bytes}",
            format::length(length),
            if self.aim == Aim::Size {
                "at most"
            } else {
                "about"
            }
        );
        overlay::dialog_box(760., "Export")
            .child(div().flex().gap(px(8.)).children(presets))
            .child(div().flex().gap(px(22.)).child(picture).child(options))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().text_color(theme::text_muted()).child(about))
                    .child(Button::new("cancel", "Cancel").on_click(|_, window, cx| {
                        overlay::close(window, cx);
                    }))
                    .child(
                        Button::new("start", "Export")
                            .icon("export-bold")
                            .main()
                            .large()
                            .on_click(
                                cx.listener(|dialog, _, window, cx| dialog.start(window, cx)),
                            ),
                    ),
            )
    }
}

// ---------------------------------------------------------------- taking files in

pub fn import_files(cx: &mut App) {
    let options = PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: Some("Add to the library".into()),
    };
    let picked = cx.prompt_for_paths(options);
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(files))) = picked.await {
            cx.update(|cx| import(files, cx));
        }
    })
    .detach();
}

struct Taken {
    file: PathBuf,
    title: String,
    size: (u32, u32),
    fps: u32,
    length_ms: u32,
    sounds: u32,
    bytes: u64,
    created: i64,
}

/// Copies a file into the library and makes its small pictures.
fn take_in(gpu: &gpu::Gpu, file: &Path, folder: &Path) -> Result<Taken, String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let info = edit::probe(file).map_err(|e| text(&e))?;
    let (size, fps) = info.video.ok_or("It is not a video")?;
    let title = file
        .file_stem()
        .map_or_else(|| "Video".into(), |n| n.to_string_lossy().into_owned());
    let end = file
        .extension()
        .map_or_else(|| "mp4".into(), |e| e.to_string_lossy().to_lowercase());
    let place = folder.join("Imported");
    std::fs::create_dir_all(&place).map_err(|e| text(&e))?;
    let new = free_file(&place, &file_name(&title), &end);
    // On the same drive a second name for the file is enough. Deleting one leaves the other.
    std::fs::hard_link(file, &new)
        .or_else(|_| std::fs::copy(file, &new).map(|_| ()))
        .map_err(|e| text(&e))?;
    let made = media::make_preview(gpu, &new, info.length * 10, info.length * 4, info.sounds);
    if let Err(problem) = made {
        let _ = std::fs::remove_file(&new);
        return Err(problem.to_string());
    }
    let known = std::fs::metadata(&new).map_err(|e| text(&e))?;
    let created = known
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    Ok(Taken {
        file: new,
        title,
        size,
        fps: fps.round() as u32,
        length_ms: (info.length / 1000) as u32,
        sounds: info.sounds,
        bytes: known.len(),
        created: created.map_or_else(unix_time, |t| t.as_secs() as i64),
    })
}

pub fn import(files: Vec<PathBuf>, cx: &mut App) {
    let Some((gpu, folder)) = graphics::gpu(cx).zip(store(cx).read(cx).folder().map(PathBuf::from))
    else {
        return overlay::note("warning-circle-fill", "The library is not ready", cx);
    };
    let count = files.len();
    overlay::note(
        "upload-simple",
        format!("Adding {}…", format::count(count, "file")),
        cx,
    );
    let (send, mut taken) = futures::channel::mpsc::unbounded();
    let from = folder.clone();
    std::thread::spawn(move || {
        for file in files {
            if send.unbounded_send(take_in(&gpu, &file, &from)).is_err() {
                break;
            }
        }
    });
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        let (mut added, mut problem) = (0, None);
        while let Some(result) = taken.next().await {
            match result {
                Ok(taken) => {
                    added += 1;
                    cx.update(|cx| add_to_library(&taken, &folder, cx));
                }
                Err(text) => problem = Some(text),
            }
        }
        cx.update(|cx| match problem {
            Some(problem) => {
                let failed = count - added;
                overlay::note(
                    "warning-circle-fill",
                    format!(
                        "{} could not be added: {problem}",
                        format::count(failed, "file")
                    ),
                    cx,
                );
            }
            None => overlay::note(
                "check-circle-fill",
                format!("Added {}", format::count(added, "video")),
                cx,
            ),
        });
    })
    .detach();
}

fn add_to_library(taken: &Taken, folder: &Path, cx: &mut App) {
    let tracks: Vec<Track> = (0..taken.sounds)
        .map(|stream| Track {
            kind: if stream == 0 {
                TrackKind::Mix
            } else {
                TrackKind::Voice
            },
            name: if stream == 0 {
                "Sound".into()
            } else {
                format!("Track {}", stream + 1)
            },
            stream,
            muted: false,
            volume: 1.,
        })
        .collect();
    let found = NewMatch {
        game: Game::Other("Imported".into()),
        map: None,
        outcome: None,
        score: None,
        started: taken.created,
        session: Some("imported"),
    };
    let clip = NewClip {
        title: &taken.title,
        detail: None,
        weapon: None,
        file: taken.file.strip_prefix(folder).unwrap_or(&taken.file),
        length_ms: taken.length_ms,
        size: taken.size,
        markers: &[],
        tracks: &tracks,
        kind: Kind::Imported,
        created: taken.created,
        fps: taken.fps,
        bytes: taken.bytes,
    };
    store(cx).update(cx, |s, cx| s.take_in(&found, &clip, cx));
}

/// Puts a file on the clipboard, as if it had been copied in the Explorer.
pub fn copy_file(file: &Path) {
    use std::os::windows::ffi::OsStrExt;
    // Tests leave the clipboard of whoever is at the PC alone.
    #[cfg(feature = "testing")]
    if crate::testing::is_hidden() {
        return println!("copied {}", file.display());
    }
    let path: Vec<u16> = file.as_os_str().encode_wide().chain([0, 0]).collect();
    let head = DROPFILES {
        pFiles: size_of::<DROPFILES>() as u32,
        pt: POINT::default(),
        fNC: false.into(),
        fWide: true.into(),
    };
    let put = |format: u32, bytes: &[u8]| unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let place = GlobalLock(memory).cast::<u8>();
        if !place.is_null() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), place, bytes.len());
            let _ = GlobalUnlock(memory);
        }
        SetClipboardData(format, Some(HANDLE(memory.0)))
    };
    unsafe {
        // Another program may be using the clipboard for a moment.
        for _ in 0..10 {
            if OpenClipboard(None).is_ok() {
                let _ = EmptyClipboard();
                let mut bytes = std::slice::from_raw_parts(
                    (&raw const head).cast::<u8>(),
                    size_of::<DROPFILES>(),
                )
                .to_vec();
                bytes.extend(path.iter().flat_map(|c| c.to_le_bytes()));
                let _ = put(CF_HDROP.0.into(), &bytes);
                let _ = put(
                    RegisterClipboardFormatW(w!("Preferred DropEffect")),
                    &DROPEFFECT_COPY.0.to_le_bytes(),
                );
                let _ = CloseClipboard();
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Where a control was drawn, for panels that open below it.
#[allow(dead_code)]
pub fn measured(place: &Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    let place = place.clone();
    canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| ())
        .absolute()
        .size_full()
}

#[cfg(test)]
mod tests {
    use super::{file_name, sized};
    use edit::model::Project;

    #[test]
    fn makes_names_that_windows_accepts() {
        assert_eq!(file_name("Ace: 1v5 / \"insane\"?"), "Ace 1v5 insane");
        assert_eq!(file_name("  ..  "), "Video");
        assert_eq!(file_name("CON"), "Video");
        assert_eq!(file_name("lpt9"), "Video");
        assert_eq!(file_name("Compact"), "Compact");
        assert_eq!(file_name("round 14."), "round 14");
    }

    #[test]
    fn keeps_the_shape_and_even_sides() {
        let wide = Project {
            width: 1920,
            height: 1080,
            ..Default::default()
        };
        assert_eq!(sized(&wide, 720), (1280, 720));
        let tall = Project {
            width: 1080,
            height: 1920,
            ..Default::default()
        };
        assert_eq!(sized(&tall, 720), (720, 1280));
        let odd = Project {
            width: 2520,
            height: 1080,
            ..Default::default()
        };
        let (w, h) = sized(&odd, 480);
        assert!(w % 2 == 0 && h == 480);
    }
}
