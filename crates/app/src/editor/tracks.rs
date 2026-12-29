//! The timeline: a ruler, and tracks with blocks that can be moved, trimmed and joined.

use super::files::{self, Strip};
use super::shelf::Load;
use super::*;
use crate::cards::Dragged;
use crate::controls::{Button, icon};
use crate::overlay::{Entry, menu};
use crate::theme::steady_digits;
use edit::SHORTEST;

/// Width of the names beside the tracks.
pub const HEAD: f32 = 150.;
const RULER: f32 = 30.;
const GAP: f32 = 4.;
/// Blocks and the playhead stick to things this many pixels away.
const REACH: f32 = 8.;
const SLOWEST: f32 = 1.;
const FASTEST: f32 = 1800.;

fn track_height(track: &Track) -> f32 {
    match track.items.first().map(|i| &i.content) {
        Some(Content::Video(_)) => 72.,
        Some(Content::Image(_)) => 54.,
        Some(Content::Sound(_)) => 50.,
        _ => 34.,
    }
}

/// Icon, name and color of a kind of block.
pub fn block_look(item: &Item) -> (&'static str, SharedString, Hsla) {
    match &item.content {
        Content::Video(v) if v.freeze => ("snowflake-bold", "Still".into(), theme::block_video()),
        Content::Video(v) => (
            "film-strip-bold",
            file_label(&v.name, &v.file),
            theme::block_video(),
        ),
        Content::Image(p) => (
            "image-bold",
            file_label(&p.name, &p.file),
            theme::block_video(),
        ),
        Content::Text(t) if !t.words.is_empty() => (
            "closed-captioning-bold",
            t.text.replace('\n', " ").into(),
            theme::block_caption(),
        ),
        Content::Text(t) => (
            "text-t-bold",
            t.text.replace('\n', " ").into(),
            theme::block_text(),
        ),
        Content::Shape(s) => match &s.kind {
            ShapeKind::Icon(_) => ("sticker-bold", "Sticker".into(), theme::block_shape()),
            _ => ("shapes-bold", "Shape".into(), theme::block_shape()),
        },
        Content::Area(a) => {
            let (icon, name) = area_look(a.kind);
            (icon, name.into(), theme::block_shape())
        }
        Content::Sound(s) if s.role == Role::Music => (
            "music-notes-bold",
            s.name.clone().into(),
            theme::block_music(),
        ),
        Content::Sound(s) => (
            "speaker-high-bold",
            s.name.clone().into(),
            theme::block_sound(),
        ),
        Content::Effect(e) => ("sparkle-bold", e.kind.name().into(), theme::block_effect()),
    }
}

fn file_label(name: &str, file: &std::path::Path) -> SharedString {
    if name.is_empty() {
        let stem = file.file_stem().unwrap_or_default();
        return stem.to_string_lossy().into_owned().into();
    }
    name.to_owned().into()
}

pub fn area_look(kind: AreaKind) -> (&'static str, &'static str) {
    match kind {
        AreaKind::Blur => ("drop-half-bold", "Blur"),
        AreaKind::Pixelate => ("grid-four-bold", "Pixels"),
        AreaKind::Spotlight => ("aperture-bold", "Spotlight"),
        AreaKind::Magnify => ("magnifying-glass-plus-bold", "Magnifier"),
    }
}

pub fn role_color(role: Role) -> Hsla {
    match role {
        Role::Game => rgb(0x5cc8ff).into(),
        Role::Voice => rgb(0x9d8cff).into(),
        Role::Mic => rgb(0x4fe0a0).into(),
        Role::Music => rgb(0xd0a6ff).into(),
        Role::Effect => rgb(0x6fe3bd).into(),
    }
}

/// Minutes, seconds and pictures, as editors write them.
pub fn clock_text(time: Time, fps: u32) -> String {
    let fps = i64::from(fps.max(1));
    let frames = (time.max(0) * fps + SECOND / 2) / SECOND;
    let seconds = frames / fps;
    format!(
        "{:02}:{:02}.{:02}",
        seconds / 60,
        seconds % 60,
        frames % fps
    )
}

impl Editor {
    /// Top and height of every track, from the top of the first one.
    fn rows(project: &Project) -> Vec<(f32, f32)> {
        let mut top = 10.;
        let rows = project.tracks.iter().map(|track| {
            let height = track_height(track);
            let row = (top, height);
            top += height + GAP;
            row
        });
        rows.collect()
    }

    pub(super) fn x(&self, time: Time) -> f32 {
        (time as f64 / SECOND as f64 * f64::from(self.zoom)) as f32 - self.left
    }

    /// The time under a place in the window.
    fn time_at(&self, x: Pixels) -> Time {
        let inside = f64::from(f32::from(x - self.area.get().left()) + self.left);
        (inside / f64::from(self.zoom) * SECOND as f64) as Time
    }

    fn duration(&self, pixels: f32) -> Time {
        (f64::from(pixels) / f64::from(self.zoom) * SECOND as f64) as Time
    }

    fn view_width(&self) -> f32 {
        (self.width - HEAD).max(100.)
    }

    /// The track under a place in the window: -1 above the first one, and one too many below.
    fn row_at(project: &Project, area: Bounds<Pixels>, top: f32, y: Pixels) -> isize {
        let y = f32::from(y - area.top()) - RULER + top;
        let rows = Self::rows(project);
        if rows.first().is_none_or(|row| y < row.0 - GAP) {
            return -1;
        }
        rows.iter()
            .position(|row| y < row.0 + row.1 + GAP)
            .unwrap_or(rows.len()) as isize
    }

    fn scroll_to(&mut self, left: f32, top: f32, cx: &mut Context<Self>) {
        let end = self.project.length() as f32 / SECOND as f32 * self.zoom;
        let rows = Self::rows(&self.project);
        let tall = rows.last().map_or(0., |row| row.0 + row.1 + 40.);
        let view = f32::from(self.area.get().size.height) - RULER;
        self.left = left.clamp(0., (end - self.view_width() * 0.5).max(0.));
        self.top = top.clamp(0., (tall - view).max(0.));
        cx.notify();
    }

    pub(super) fn zoom_by(&mut self, by: f32, around: Option<Pixels>, cx: &mut Context<Self>) {
        let now = self.now();
        let x = self.x(now);
        let still = match around {
            Some(x) => f32::from(x - self.area.get().left()),
            None if (0. ..=self.view_width()).contains(&x) => x,
            None => self.view_width() / 2.,
        };
        let time = f64::from(still + self.left) / f64::from(self.zoom);
        self.zoom = (self.zoom * by).clamp(SLOWEST, FASTEST);
        let left = (time * f64::from(self.zoom)) as f32 - still;
        self.scroll_to(left, self.top, cx);
    }

    pub(super) fn show_all(&mut self, cx: &mut Context<Self>) {
        let seconds = self.project.length() as f32 / SECOND as f32;
        self.zoom = ((self.view_width() - 90.) / seconds.max(1.)).clamp(SLOWEST, 240.);
        self.left = 0.;
        cx.notify();
    }

    /// Turns the page when playback leaves the visible part.
    pub(super) fn follow_playhead(&mut self, cx: &mut Context<Self>) {
        if self.playing && self.drag.is_none() {
            let x = self.x(self.now());
            if x > self.view_width() - 30. || x < 0. {
                self.scroll_to(x + self.left - self.view_width() * 0.12, self.top, cx);
            }
        }
    }

    pub(super) fn reveal_playhead(&mut self, cx: &mut Context<Self>) {
        let x = self.x(self.now());
        if x < 0. || x > self.view_width() - 20. {
            self.scroll_to(x + self.left - self.view_width() / 2., self.top, cx);
        }
    }

    pub(super) fn jump(&mut self, by: Time, cx: &mut Context<Self>) {
        self.seek(self.now().saturating_add(by), cx);
        self.reveal_playhead(cx);
    }

    /// Moves a time onto something close by. `edges` are the times that may stick, and what
    /// comes back is by how much to move.
    fn snap(&self, edges: &[Time], without: &[u64], cx: &App) -> Option<(Time, Time)> {
        if !prefs(cx).editor.snapping {
            return None;
        }
        let project = self.before.as_ref().unwrap_or(&self.project);
        let mut points = project.snap_points(without);
        points.push(self.now());
        let reach = self.duration(REACH);
        let pairs = edges
            .iter()
            .flat_map(|&edge| points.iter().map(move |&point| (point - edge, point)));
        pairs
            .filter(|(by, _)| by.abs() <= reach)
            .min_by_key(|(by, _)| by.abs())
    }

    // ------------------------------------------------------------ dragging

    pub(super) fn pull_timeline(
        &mut self,
        drag: Drag,
        mouse: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let area = self.area.get();
        let free = window.modifiers().alt;
        // Near the edges the timeline moves along.
        if !matches!(drag, Drag::Pan { .. } | Drag::Bar { .. } | Drag::Box { .. }) {
            let over = f32::from(mouse.x - area.right()) + 24.;
            let under = f32::from(area.left() - mouse.x) + 8.;
            if over > 0. || under > 0. {
                let by = if over > 0. {
                    over.min(40.)
                } else {
                    -under.min(40.)
                };
                self.scroll_to(self.left + by * 0.6, self.top, cx);
            }
        }
        let time = self.time_at(mouse.x);
        match drag {
            Drag::Scrub { .. } => {
                let near = self.project.snap_points(&[]);
                let reach = self.duration(5.);
                let close = near.into_iter().min_by_key(|p| (p - time).abs());
                let sticks = prefs(cx).editor.snapping && !free;
                let to = close
                    .filter(|p| sticks && (p - time).abs() < reach)
                    .unwrap_or(time);
                self.seek(to, cx);
            }
            Drag::Move {
                ids,
                lead,
                at,
                moved,
            } => {
                let (dx, dy) = (f32::from(mouse.x - at.x), f32::from(mouse.y - at.y));
                if !moved && dx.abs() < 4. && dy.abs() < 6. {
                    return;
                }
                self.drag = Some(Drag::Move {
                    ids: ids.clone(),
                    lead,
                    at,
                    moved: true,
                });
                let before = self
                    .before
                    .get_or_insert_with(|| self.project.clone())
                    .clone();
                let mut by = self.duration(dx);
                let moving = before
                    .tracks
                    .iter()
                    .flat_map(|t| &t.items)
                    .filter(|i| ids.contains(&i.id));
                let edges: Vec<Time> = moving.flat_map(|i| [i.start + by, i.end() + by]).collect();
                self.snapped = None;
                if let Some((more, point)) = self.snap(&edges, &ids, cx).filter(|_| !free) {
                    (by, self.snapped) = (by + more, Some(point));
                }
                let row = |y| Self::row_at(&before, area, self.top, y);
                let rows = if dy.abs() < 10. {
                    0
                } else {
                    row(mouse.y) - row(at.y)
                };
                self.retry(cx, |project| project.shift(&ids, by, rows));
            }
            Drag::Trim { id, start, at } => {
                let before = self
                    .before
                    .get_or_insert_with(|| self.project.clone())
                    .clone();
                let Some(item) = before.item(id) else {
                    return;
                };
                let edge = |item: &Item| if start { item.start } else { item.end() };
                let mut to = edge(item) + self.duration(f32::from(mouse.x - at));
                // Blocks that belong together and end together are trimmed together.
                let together = before.with_group(&[id]);
                let ids: Vec<u64> = together
                    .into_iter()
                    .filter(|&other| {
                        before
                            .item(other)
                            .is_some_and(|i| (edge(i) - edge(item)).abs() < 2000)
                    })
                    .collect();
                self.snapped = None;
                if let Some((more, point)) = self.snap(&[to], &ids, cx).filter(|_| !free) {
                    (to, self.snapped) = (to + more, Some(point));
                }
                self.retry(cx, |project| {
                    ids.iter().for_each(|&id| project.trim(id, start, to))
                });
            }
            Drag::Fade { id, start } => self.retry(cx, |project| {
                if let Some(item) = project.item_mut(id) {
                    let length = if start {
                        time - item.start
                    } else {
                        item.end() - time
                    };
                    let length = length.clamp(0, item.length);
                    let other = if start {
                        &mut item.sound.fade_out
                    } else {
                        &mut item.sound.fade_in
                    };
                    *other = (*other).min(item.length - length);
                    *(if start {
                        &mut item.sound.fade_in
                    } else {
                        &mut item.sound.fade_out
                    }) = length;
                }
            }),
            Drag::Transition { id } => self.retry(cx, |project| {
                let start = project.item(id).map_or(0, |i| i.start);
                let most = longest_transition(project, id);
                if let Some(transition) = project.item_mut(id).and_then(|i| i.transition.as_mut()) {
                    transition.length = ((time - start).abs() * 2).clamp(SECOND / 10, most);
                }
            }),
            Drag::Key { id, value, at } => {
                let Some(item) = self.project.item(id) else {
                    return;
                };
                let now = (time - item.start).clamp(0, item.length);
                self.retry(cx, |project| {
                    if let Some(item) = project.item_mut(id)
                        && let Some(value) = item.values_mut().into_iter().nth(value)
                        && let Some(index) = value.keys.iter().position(|key| key.at == at)
                    {
                        let mut key = value.keys.remove(index);
                        key.at = now;
                        value.keys.retain(|other| other.at != now);
                        let place = value.keys.partition_point(|other| other.at < now);
                        value.keys.insert(place, key);
                    }
                });
            }
            Drag::Marker { at } => {
                let now = time.max(0);
                self.retry(cx, |project| {
                    if let Some(marker) = project.markers.iter_mut().find(|m| **m == at) {
                        *marker = now;
                    }
                    project.markers.sort_unstable();
                });
            }
            Drag::Box { from, before, .. } => {
                self.drag = Some(Drag::Box {
                    from,
                    to: mouse,
                    before: before.clone(),
                });
                let (low, high) = (
                    self.time_at(from.x.min(mouse.x)),
                    self.time_at(from.x.max(mouse.x)),
                );
                let y = |y: Pixels| f32::from(y - area.top()) - RULER + self.top;
                let (above, below) = (y(from.y.min(mouse.y)), y(from.y.max(mouse.y)));
                let rows = Self::rows(&self.project);
                let mut found = before;
                for (track, (top, height)) in self.project.tracks.iter().zip(rows) {
                    if !track.locked && above < top + height && below > top {
                        let inside = track
                            .items
                            .iter()
                            .filter(|i| i.start < high && i.end() > low);
                        found.extend(inside.map(|i| i.id));
                    }
                }
                found.dedup();
                self.chosen = found;
                self.cut = None;
                self.show_text(cx);
                cx.notify();
            }
            Drag::Pan { at, left, top } => {
                let (dx, dy) = (f32::from(mouse.x - at.x), f32::from(mouse.y - at.y));
                self.scroll_to(left - dx, top - dy, cx);
            }
            Drag::Bar { at, left, pace } => {
                self.scroll_to(left + f32::from(mouse.x - at) * pace, self.top, cx);
            }
            Drag::Divide { .. } | Drag::Stage(_) => {}
        }
    }

    /// Where something that is dropped would go.
    fn ghost_at(
        &self,
        mouse: Point<Pixels>,
        length: Time,
        color: Hsla,
        film: bool,
        cx: &App,
    ) -> Ghost {
        let row = Self::row_at(&self.project, self.area.get(), self.top, mouse.y);
        let mut time = self.time_at(mouse.x).max(0);
        if let Some((by, _)) = self.snap(&[time, time + length], &[], cx) {
            time = (time + by).max(0);
        }
        let track = usize::try_from(row)
            .ok()
            .filter(|&n| n < self.project.tracks.len());
        // Things go on tracks of their own kind.
        let track = track.filter(|&n| {
            let track = &self.project.tracks[n];
            let kind = track
                .items
                .first()
                .map(|i| matches!(i.content, Content::Video(_) | Content::Image(_)));
            !track.locked && kind.is_none_or(|kind| kind == film)
        });
        if let Some(n) = track {
            time = self.project.tracks[n].free_spot(time, length, &[]);
        }
        Ghost {
            track,
            time,
            length,
            color,
        }
    }

    fn drop_on_timeline(&mut self, item: Item, cx: &mut Context<Self>) {
        let at = self.ghost.take().map(|ghost| (ghost.track, ghost.time));
        let song = matches!(&item.content, Content::Sound(s) if s.role == Role::Music);
        let id = self.insert(item, at, cx);
        if song {
            self.find_beats(id, cx);
        }
    }

    // ------------------------------------------------------------ menus

    fn block_menu(
        &mut self,
        id: u64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.project.item(id).cloned() else {
            return;
        };
        let me = cx.entity();
        let entry =
            |label: &'static str, picture: &'static str, act: fn(&mut Self, &mut Context<Self>)| {
                let me = me.clone();
                Entry::new(label, move |_, cx| me.update(cx, |e, cx| act(e, cx))).icon(picture)
            };
        let film = matches!(&item.content, Content::Video(v) if !v.freeze);
        let mut entries = vec![
            entry("Split", "scissors", |e, cx| e.split(false, cx)).keys("S"),
            entry("Copy", "copy", |e, cx| e.copy(cx)).keys("Ctrl C"),
            entry("Duplicate", "copy-simple", |e, cx| e.duplicate_chosen(cx)).keys("Ctrl D"),
        ];
        if film {
            entries.push(Entry::heading(""));
            entries.push(entry("Hold this picture", "snowflake", |e, cx| {
                e.hold_picture(cx)
            }));
            entries.push(entry("Detach sound", "link-break", |e, cx| {
                e.detach_sound(cx)
            }));
            entries.push(
                entry("Play backwards", "rewind", |e, cx| {
                    e.change_chosen(true, cx, |item| {
                        if let Content::Video(video) = &mut item.content {
                            video.reverse = !video.reverse;
                        }
                    })
                })
                .checked(matches!(&item.content, Content::Video(v) if v.reverse)),
            );
        }
        if self.chosen.len() > 1 {
            let grouped = item.group.is_some();
            entries.push(Entry::heading(""));
            entries.push(if grouped {
                entry("Ungroup", "link-break", |e, cx| e.group_chosen(false, cx))
            } else {
                entry("Group", "link", |e, cx| e.group_chosen(true, cx))
            });
        }
        if item.is_visual() {
            entries.push(Entry::heading(""));
            entries.push(entry("Move to front", "stack-plus", |e, cx| {
                e.move_to_front(cx)
            }));
            entries.push(entry(
                "Reset size and position",
                "arrow-counter-clockwise",
                |e, cx| {
                    e.change_chosen(true, cx, |item| {
                        item.place = Place {
                            fit: item.place.fit,
                            ..Place::default()
                        }
                    })
                },
            ));
        }
        entries.push(Entry::heading(""));
        entries.push(
            entry("Delete", "trash", |e, cx| e.remove_chosen(false, cx))
                .keys("Del")
                .danger(),
        );
        entries.push(
            entry("Delete and close the gap", "arrows-in", |e, cx| {
                e.remove_chosen(true, cx)
            })
            .keys("Shift Del")
            .danger(),
        );
        menu(at, entries, window, cx);
    }

    pub(super) fn hold_picture(&mut self, cx: &mut Context<Self>) {
        let now = self.now();
        let here = |item: &&Item| {
            let still = matches!(&item.content, Content::Video(video) if !video.freeze);
            still && item.start <= now && now < item.end()
        };
        // What is chosen, or else what can be seen right now.
        let on_top = || {
            let tracks = self.project.tracks.iter().rev().filter(|t| !t.hidden);
            tracks.flat_map(|t| &t.items).find(here)
        };
        let Some(id) = self.lead().filter(here).or_else(on_top).map(|i| i.id) else {
            return overlay::note("snowflake", "There is no video at the playhead", cx);
        };
        let mut made = None;
        self.change(cx, |project| made = project.freeze(id, now, 2 * SECOND));
        if let Some(id) = made {
            self.choose(vec![id], cx);
        }
    }

    pub(super) fn detach_sound(&mut self, cx: &mut Context<Self>) {
        let ids = self.chosen.clone();
        let mut made = Vec::new();
        self.change(cx, |project| {
            ids.iter()
                .for_each(|&id| made.extend(project.detach_sound(id)))
        });
        if made.is_empty() {
            overlay::note("speaker-slash", "This clip has no sound of its own", cx);
        }
    }

    fn group_chosen(&mut self, on: bool, cx: &mut Context<Self>) {
        let ids = self.chosen.clone();
        self.change(cx, |project| {
            let group = on.then(|| project.new_id());
            ids.iter().for_each(|&id| {
                if let Some(item) = project.item_mut(id) {
                    item.group = group;
                }
            });
        });
    }

    pub(super) fn move_to_front(&mut self, cx: &mut Context<Self>) {
        let ids = self.chosen.clone();
        self.change(cx, |project| {
            project.add_track(0);
            for id in ids {
                let from = project.track_of(id).unwrap_or(0);
                project.shift(&[id], 0, -(from as isize));
                if project.tracks.first().is_none_or(|t| !t.items.is_empty()) {
                    project.add_track(0);
                }
            }
            project.tidy();
        });
    }

    fn track_menu(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let me = cx.entity();
        let entry = |label: &'static str, picture: &'static str, act: Box<dyn Fn(&mut Project)>| {
            let me = me.clone();
            Entry::new(label, move |_, cx| {
                me.update(cx, |e, cx| e.change(cx, |project| act(project)))
            })
            .icon(picture)
        };
        let swap = |by: isize| {
            Box::new(move |project: &mut Project| {
                let to = index as isize + by;
                if (0..project.tracks.len() as isize).contains(&to) {
                    project.tracks.swap(index, to as usize);
                }
            })
        };
        let (name, rename) = (self.track_name(index), me.clone());
        let entries = vec![
            Entry::new("Rename…", move |window, cx| {
                let me = rename.clone();
                let done = move |name: String, _: &mut Window, cx: &mut App| {
                    me.update(cx, |e, cx| {
                        e.change(cx, |project| {
                            if let Some(track) = project.tracks.get_mut(index) {
                                track.name = name.trim().to_owned();
                            }
                        })
                    });
                };
                overlay::ask("Rename track", &name, "Rename", done, window, cx);
            })
            .icon("pencil-simple"),
            entry("Move up", "arrow-up", swap(-1)),
            entry("Move down", "arrow-down", swap(1)),
            Entry::heading(""),
            entry(
                "Delete track",
                "trash",
                Box::new(move |project| {
                    if index < project.tracks.len() {
                        project.tracks.remove(index);
                    }
                }),
            )
            .danger(),
        ];
        menu(at, entries, window, cx);
    }

    fn track_name(&self, index: usize) -> String {
        let Some(track) = self.project.tracks.get(index) else {
            return String::new();
        };
        if !track.name.is_empty() {
            return track.name.clone();
        }
        let kind = |track: &Track| match track.items.first().map(|i| &i.content) {
            Some(Content::Video(_) | Content::Image(_)) => "Video",
            Some(Content::Text(t)) if !t.words.is_empty() => "Captions",
            Some(Content::Text(_)) => "Text",
            Some(Content::Shape(_) | Content::Area(_)) => "Elements",
            Some(Content::Sound(s)) if s.role == Role::Music => "Music",
            Some(Content::Sound(_)) => "Sound",
            Some(Content::Effect(_)) => "Effects",
            None => "Empty",
        };
        let name = kind(track);
        // Counted from the bottom, because the main track is the lowest.
        let same = self.project.tracks[index..]
            .iter()
            .filter(|t| kind(t) == name && t.name.is_empty())
            .count();
        let several = self
            .project
            .tracks
            .iter()
            .filter(|t| kind(t) == name && t.name.is_empty())
            .count()
            > 1;
        if several {
            format!("{name} {same}")
        } else {
            name.to_owned()
        }
    }

    // ------------------------------------------------------------ drawing

    pub(super) fn timeline(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rows = Self::rows(&self.project);
        let measure = self.area.clone();
        let heads: Vec<_> = (0..rows.len())
            .map(|n| self.track_head(n, rows[n], cx))
            .collect();
        let project = self.project.clone();
        let mut blocks = Vec::new();
        let width = self.view_width();
        for (track, row) in project.tracks.iter().zip(&rows) {
            for (index, item) in track.items.iter().enumerate() {
                let (from, to) = (self.x(item.start), self.x(item.end()));
                if to < -20. || from > width + 20. {
                    continue;
                }
                blocks.push(self.block(item, track, *row, window, cx).into_any_element());
                let before = index.checked_sub(1).map(|n| &track.items[n]);
                if before
                    .is_some_and(|b| b.end() == item.start && b.is_visual() && item.is_visual())
                {
                    blocks.push(self.joint(item, *row, cx).into_any_element());
                }
            }
        }
        let lanes = rows.iter().zip(&project.tracks).map(|(row, track)| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(row.0 - self.top))
                .h(px(row.1))
                .bg(if track.locked {
                    white().opacity(0.012)
                } else {
                    white().opacity(0.028)
                })
        });
        let ghost = self.ghost.as_ref().map(|ghost| {
            let row = ghost.track.and_then(|n| rows.get(n)).copied();
            let row = row.unwrap_or((rows.first().map_or(10., |_| -2.), 6.));
            div()
                .absolute()
                .left(px(self.x(ghost.time)))
                .top(px(row.0 - self.top))
                .w(px(
                    (self.x(ghost.time + ghost.length) - self.x(ghost.time)).max(4.)
                ))
                .h(px(row.1))
                .rounded(px(6.))
                .bg(ghost.color.opacity(0.55))
                .border_1()
                .border_dashed()
                .border_color(white().opacity(0.85))
        });
        let line = self.snapped.map(|time| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(self.x(time) - 0.5))
                .w(px(1.))
                .bg(theme::accent())
        });
        let area = self.area.get();
        let chosen_box = match &self.drag {
            Some(Drag::Box { from, to, .. }) if from != to => {
                let place = Bounds::from_corners(
                    point(from.x.min(to.x), from.y.min(to.y))
                        - area.origin
                        - point(px(0.), px(RULER)),
                    point(from.x.max(to.x), from.y.max(to.y))
                        - area.origin
                        - point(px(0.), px(RULER)),
                );
                Some(
                    div()
                        .absolute()
                        .left(place.left())
                        .top(place.top())
                        .w(place.size.width)
                        .h(place.size.height)
                        .bg(theme::accent().opacity(0.1))
                        .border_1()
                        .border_color(theme::accent().opacity(0.8)),
                )
            }
            _ => None,
        };
        let empty = project.length() == 0;
        div()
            .size_full()
            .relative()
            .bg(theme::back())
            .border_t_1()
            .border_color(theme::line())
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(RULER))
                    .bottom_0()
                    .w(px(HEAD))
                    .overflow_hidden()
                    .border_r_1()
                    .border_color(theme::line())
                    .children(heads),
            )
            .child(
                div()
                    .id("tracks")
                    .absolute()
                    .left(px(HEAD))
                    .right_0()
                    .top_0()
                    .bottom_0()
                    .overflow_hidden()
                    .child(
                        canvas(move |bounds, _, _| measure.set(bounds), |_, _, _, _| ())
                            .absolute()
                            .size_full(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|editor, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            window.focus(&editor.focus, cx);
                            let more = event.modifiers.shift || event.modifiers.control;
                            let before = if more {
                                editor.chosen.clone()
                            } else {
                                Vec::new()
                            };
                            editor.choose(before.clone(), cx);
                            editor.drag = Some(Drag::Box {
                                from: event.position,
                                to: event.position,
                                before,
                            });
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(|editor, event: &MouseDownEvent, _, cx| {
                            editor.drag = Some(Drag::Pan {
                                at: event.position,
                                left: editor.left,
                                top: editor.top,
                            });
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(|editor, _, _, cx| editor.let_go(cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|editor, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            let me = cx.entity();
                            let entry = |label, picture, act: fn(&mut Self, &mut Context<Self>)| {
                                let me = me.clone();
                                Entry::new(label, move |_: &mut Window, cx: &mut App| {
                                    me.update(cx, |e, cx| act(e, cx))
                                })
                                .icon(picture)
                            };
                            let mut entries = vec![
                                entry("Mark this moment", "bookmark-simple", |e, cx| {
                                    e.add_marker(cx)
                                })
                                .keys("M"),
                                entry("Show everything", "arrows-out", |e, cx| e.show_all(cx))
                                    .keys("Shift Z"),
                            ];
                            let row = Self::row_at(
                                &editor.project,
                                editor.area.get(),
                                editor.top,
                                event.position.y,
                            );
                            let time = editor.time_at(event.position.x);
                            let after = usize::try_from(row)
                                .ok()
                                .and_then(|n| editor.project.tracks.get(n));
                            if after.is_some_and(|t| {
                                !t.locked && t.items.iter().any(|i| i.start > time)
                            }) {
                                let me = me.clone();
                                entries.insert(
                                    0,
                                    Entry::new("Close this gap", move |_, cx| {
                                        me.update(cx, |e, cx| {
                                            e.change(cx, |project| {
                                                project.close_gap(row as usize, time)
                                            })
                                        });
                                    })
                                    .icon("arrows-in"),
                                );
                            }
                            if !editor.copied.is_empty() {
                                entries.insert(
                                    0,
                                    entry("Paste", "clipboard-text", |e, cx| e.paste(cx))
                                        .icon("copy")
                                        .keys("Ctrl V"),
                                );
                            }
                            menu(event.position, entries, window, cx);
                        }),
                    )
                    .on_scroll(cx.listener(|editor, event: &ScrollEvent, _, cx| {
                        cx.stop_propagation();
                        let by = event.delta.pixel_delta(px(48.));
                        let (dx, dy) = (f32::from(by.x), f32::from(by.y));
                        if event.modifiers.control {
                            editor.zoom_by(1.0018f32.powf(dy * 1.6), Some(event.position.x), cx);
                        } else if event.modifiers.shift || dx != 0. {
                            editor.scroll_to(editor.left - dx - dy, editor.top, cx);
                        } else {
                            // Without anything to scroll up and down, the wheel moves through time.
                            let before = editor.top;
                            editor.scroll_to(editor.left, editor.top - dy, cx);
                            if editor.top == before {
                                editor.scroll_to(editor.left - dy * 1.5, editor.top, cx);
                            }
                        }
                    }))
                    .on_drag_move(
                        cx.listener(|editor, event: &DragMoveEvent<Dragged>, _, cx| {
                            let clip = event.drag(cx).clip;
                            if !event.bounds.contains(&event.event.position) {
                                return editor.no_ghost(cx);
                            }
                            let length = store(cx)
                                .read(cx)
                                .find(clip)
                                .map_or(0, |(_, c)| Time::from(c.kept_ms()) * 1000);
                            let ghost = editor.ghost_at(
                                event.event.position,
                                length,
                                theme::blue(),
                                true,
                                cx,
                            );
                            editor.show_ghost(ghost, cx);
                        }),
                    )
                    .on_drop(cx.listener(|editor, dragged: &Dragged, _, cx| {
                        let item = store(cx)
                            .read(cx)
                            .find(dragged.clip)
                            .map(|(_, clip)| clip_item(clip));
                        if let Some(item) = item {
                            editor.drop_on_timeline(item, cx);
                        }
                    }))
                    .on_drag_move(cx.listener(|editor, event: &DragMoveEvent<Load>, _, cx| {
                        if !event.bounds.contains(&event.event.position) {
                            return editor.no_ghost(cx);
                        }
                        let Load { item, .. } = event.drag(cx).clone();
                        let film = matches!(item.content, Content::Video(_) | Content::Image(_));
                        let ghost = editor.ghost_at(
                            event.event.position,
                            item.length,
                            block_look(&item).2,
                            film,
                            cx,
                        );
                        editor.show_ghost(ghost, cx);
                    }))
                    .on_drop(cx.listener(|editor, load: &Load, _, cx| {
                        let mut load = load.clone();
                        // An effect or filter that is dropped onto a clip belongs to it.
                        if let Some(effect) = load.effect.take()
                            && let Some(id) =
                                editor.ghost.as_ref().and_then(|g| editor.item_under(g))
                        {
                            editor.ghost = None;
                            editor.choose(vec![id], cx);
                            return editor.change_chosen(true, cx, |item| effect.put_on(item));
                        }
                        editor.drop_on_timeline(load.item, cx);
                    }))
                    .on_drag_move(cx.listener(
                        |editor, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                            if event.bounds.contains(&event.event.position) {
                                let ghost = editor.ghost_at(
                                    event.event.position,
                                    5 * SECOND,
                                    theme::blue(),
                                    true,
                                    cx,
                                );
                                editor.show_ghost(ghost, cx);
                            }
                        },
                    ))
                    .on_drop(cx.listener(|editor, files: &ExternalPaths, _, cx| {
                        let at = editor.ghost.take().map(|ghost| (ghost.track, ghost.time));
                        editor.add_files(files.paths().to_vec(), at, cx);
                    }))
                    .child(self.ruler(cx))
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(RULER))
                            .bottom_0()
                            .overflow_hidden()
                            .children(lanes)
                            .children(blocks)
                            .children(ghost)
                            .children(line)
                            .children(chosen_box)
                            .when(empty, |s| s.child(self.hint())),
                    )
                    .child(self.scroll_bar(cx)),
            )
    }

    fn item_under(&self, ghost: &Ghost) -> Option<u64> {
        // The ghost has moved to a free place, so the mouse is what counts.
        let track = ghost.track.and_then(|n| self.project.tracks.get(n))?;
        track
            .items
            .iter()
            .find(|i| i.start <= ghost.time && ghost.time <= i.end())
            .map(|i| i.id)
    }

    fn show_ghost(&mut self, ghost: Ghost, cx: &mut Context<Self>) {
        if self.ghost.as_ref() != Some(&ghost) {
            self.ghost = Some(ghost);
            cx.notify();
        }
    }

    fn no_ghost(&mut self, cx: &mut Context<Self>) {
        if self.ghost.take().is_some() {
            cx.notify();
        }
    }

    fn hint(&self) -> Div {
        div()
            .absolute()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .text_color(theme::text_muted())
            .child(icon("film-strip", 22., theme::text_faint()))
            .child("Drag clips, music or files here")
    }

    fn scroll_bar(&self, cx: &mut Context<Self>) -> Div {
        let view = self.view_width();
        let end = (self.project.length() as f32 / SECOND as f32 * self.zoom + view * 0.5).max(view);
        let long = (view * view / end).max(40.);
        let pace = (end - view).max(0.) / (view - long).max(1.);
        let left = if pace > 0. { self.left / pace } else { 0. };
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(2.))
            .h(px(8.))
            .when(end > view + 1., |s| {
                s.child(
                    div()
                        .id("scroll bar")
                        .absolute()
                        .left(px(left))
                        .w(px(long))
                        .h(px(6.))
                        .rounded_full()
                        .bg(theme::control_hover())
                        .hover(|s| s.bg(theme::line_strong()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |editor, event: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                editor.drag = Some(Drag::Bar {
                                    at: event.position.x,
                                    left: editor.left,
                                    pace,
                                });
                                cx.notify();
                            }),
                        ),
                )
            })
    }

    fn track_head(
        &self,
        index: usize,
        (top, height): (f32, f32),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let track = &self.project.tracks[index];
        let (mut visual, mut sound) = (false, false);
        for item in &track.items {
            visual |= item.is_visual();
            sound |= item.has_sound();
        }
        let look = track.items.first().map(block_look);
        let (picture, color) = look.map_or(("stack-bold", theme::text_muted()), |l| (l.0, l.2));
        let button = |name: &'static str,
                      picture: &'static str,
                      on: bool,
                      tip: &'static str,
                      act: fn(&mut Track)| {
            Button::icon_only((name, index), picture, tip)
                .small()
                .quiet()
                .on(on)
                .on_click(cx.listener(move |editor, _, _, cx| {
                    editor.change(cx, |project| {
                        if let Some(track) = project.tracks.get_mut(index) {
                            act(track);
                        }
                    });
                }))
        };
        // What is switched on stays visible. The rest appears under the mouse.
        let shy = |on: bool, button: Button| {
            div()
                .when(!on, |s| {
                    s.opacity(0.).group_hover("head", |s| s.opacity(1.))
                })
                .child(button)
        };
        let eye = if track.hidden { "eye-slash" } else { "eye" };
        let speaker = if track.muted {
            "speaker-slash"
        } else {
            "speaker-high"
        };
        let lock = if track.locked {
            "lock-fill"
        } else {
            "lock-open"
        };
        div()
            .id(("track", index))
            .group("head")
            .absolute()
            .left_0()
            .right_0()
            .top(px(top - self.top))
            .h(px(height))
            .pl(px(12.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(8.))
            .hover(|s| s.bg(theme::panel()))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |editor, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    editor.track_menu(index, event.position, window, cx);
                }),
            )
            .child(
                div()
                    .w(px(3.))
                    .h(px((height - 14.).min(30.)))
                    .rounded_full()
                    .bg(color),
            )
            .child(icon(picture, 15., theme::text_muted()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_muted())
                    .child(self.track_name(index)),
            )
            // Above the name, which would have to be cut off otherwise.
            .child(
                div()
                    .absolute()
                    .right(px(4.))
                    .rounded(px(7.))
                    .group_hover("head", |s| s.bg(theme::panel()))
                    .flex()
                    .when(height > 60., |s| s.flex_col())
                    .when(visual && height < 60., |s| {
                        s.child(shy(
                            track.hidden,
                            button("hide", eye, track.hidden, "Hide or show", |t| {
                                t.hidden = !t.hidden
                            }),
                        ))
                    })
                    .when(sound, |s| {
                        s.child(shy(
                            track.muted,
                            button("mute", speaker, track.muted, "Mute", |t| t.muted = !t.muted),
                        ))
                    })
                    .child(shy(
                        track.locked,
                        button("lock", lock, track.locked, "Lock", |t| t.locked = !t.locked),
                    )),
            )
    }

    fn ruler(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let (zoom, left, fps) = (self.zoom, self.left, self.project.fps);
        let length = self.x(self.project.length());
        let around = self.repeat.then(|| {
            let chosen = self
                .project
                .tracks
                .iter()
                .flat_map(|t| &t.items)
                .filter(|i| self.chosen.contains(&i.id));
            let (from, to) =
                chosen.fold((Time::MAX, 0), |(a, b), i| (a.min(i.start), b.max(i.end())));
            if to > 0 {
                (self.x(from), self.x(to))
            } else {
                (self.x(0), length)
            }
        });
        let drawn = canvas(
            |_, _, _| (),
            move |area, _, window, cx| {
                // Steps that are easy to count, and labels far enough apart to read.
                let steps = [
                    0.1, 0.2, 0.5, 1., 2., 5., 10., 15., 30., 60., 120., 300., 600., 1800.,
                ];
                let step = steps.into_iter().find(|s| s * zoom >= 76.).unwrap_or(3600.);
                let small = step / if step == 15. || step == 30. { 3. } else { 5. };
                let width = f32::from(area.size.width);
                window.paint_quad(fill(
                    Bounds::new(
                        area.origin,
                        size(px(length.clamp(0., width)), area.size.height),
                    ),
                    white().opacity(0.022),
                ));
                if let Some((from, to)) = around {
                    let (from, to) = (from.clamp(0., width), to.clamp(0., width));
                    let place = Bounds::new(
                        area.origin + point(px(from), px(RULER - 4.)),
                        size(px(to - from), px(3.)),
                    );
                    window.paint_quad(fill(place, theme::accent()).corner_radii(px(2.)));
                }
                let first = (left / zoom / small).floor() as i64;
                let last = ((left + width) / zoom / small).ceil() as i64;
                let every = (step / small).round() as i64;
                for n in first.max(0)..=last {
                    let time = n as f32 * small;
                    let x = time * zoom - left;
                    let large = n % every == 0;
                    let tall = if large { 9. } else { 5. };
                    let place = Bounds::new(
                        area.origin + point(px(x.round()), px(RULER - tall)),
                        size(px(1.), px(tall)),
                    );
                    window.paint_quad(fill(place, white().opacity(if large { 0.3 } else { 0.14 })));
                    if large {
                        let text = if step < 1. {
                            clock_text((f64::from(time) * 1e6).round() as Time, fps)
                        } else {
                            let seconds = time.round() as i64;
                            format!("{}:{:02}", seconds / 60, seconds % 60)
                        };
                        write_text(
                            text.into(),
                            10.5,
                            theme::text_faint(),
                            area.origin + point(px(x + 5.), px(8.)),
                            window,
                            cx,
                        );
                    }
                }
            },
        )
        .absolute()
        .size_full();
        let markers = self.project.markers.iter().map(|&at| {
            div()
                .id(("marker", at as u64))
                .absolute()
                .left(px(self.x(at) - 7.))
                .bottom(px(1.))
                .size(px(14.))
                .cursor_pointer()
                .child(icon("bookmark-simple-fill", 14., theme::accent()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |editor, _, _, cx| {
                        cx.stop_propagation();
                        editor.drag = Some(Drag::Marker { at });
                        editor.seek(at, cx);
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |editor, _, _, cx| {
                        cx.stop_propagation();
                        editor.change(cx, |project| project.markers.retain(|&m| m != at));
                    }),
                )
                .tooltip(overlay::tip("Drag to move, right-click to remove"))
        });
        div()
            .id("ruler")
            .absolute()
            .left_0()
            .right_0()
            .top_0()
            .h(px(RULER))
            .border_b_1()
            .border_color(theme::line())
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|editor, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&editor.focus, cx);
                    let resume = editor.playing;
                    if resume {
                        editor.set_playing(false, cx);
                    }
                    let drag = Drag::Scrub { resume };
                    editor.drag = Some(drag.clone());
                    editor.pull_timeline(drag, event.position, window, cx);
                    cx.notify();
                }),
            )
            .child(drawn)
            .children(markers.collect::<Vec<_>>())
    }

    /// The line at the current moment. Only paints, so the mouse reaches what is below.
    pub(super) fn playhead(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let x = self.x(self.now());
        canvas(
            |_, _, _| (),
            move |area, _, window, _| {
                if x < -8. || x > f32::from(area.size.width) + 8. {
                    return;
                }
                let color = theme::text();
                let middle = area.left() + px(x);
                let line = Bounds::new(
                    point(middle - px(1.), area.top() + px(14.)),
                    size(px(2.), area.size.height),
                );
                window.paint_quad(fill(line, color));
                let mut head = PathBuilder::fill();
                let at = |dx: f32, dy: f32| point(middle + px(dx), area.top() + px(dy));
                head.move_to(at(-6.5, 5.));
                head.line_to(at(6.5, 5.));
                head.line_to(at(6.5, 13.));
                head.line_to(at(0., 20.));
                head.line_to(at(-6.5, 13.));
                head.close();
                if let Ok(path) = head.build() {
                    window.paint_path(path, color);
                }
            },
        )
        .size_full()
    }

    fn block(
        &mut self,
        item: &Item,
        track: &Track,
        (top, height): (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = item.id;
        let (from, to) = (self.x(item.start), self.x(item.end()));
        let width = (to - from - 1.).max(2.);
        let chosen = self.chosen.contains(&id);
        let (picture, name, color) = block_look(item);
        let locked = track.locked;
        let off = track.hidden
            || (track.muted && !item.is_visual())
            || (item.sound.muted && !item.is_visual());
        let drawing = self.drawing(item, height, window, cx);
        let keys: Vec<_> = if chosen {
            self.key_marks(item, cx)
        } else {
            Vec::new()
        };
        let edge = |start: bool| {
            let grip = (width / 4.).clamp(2., 8.);
            div()
                .id(if start { "from" } else { "to" })
                .absolute()
                .top_0()
                .bottom_0()
                .map(|s| if start { s.left_0() } else { s.right_0() })
                .w(px(grip))
                .cursor(CursorStyle::ResizeLeftRight)
                .when(chosen, |s| {
                    s.bg(white()).flex().items_center().justify_center().child(
                        div()
                            .w(px(1.5))
                            .h(px(10.))
                            .rounded_full()
                            .bg(black().opacity(0.55)),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |editor, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&editor.focus, cx);
                        if !editor.chosen.contains(&id) {
                            editor.choose(vec![id], cx);
                        }
                        editor.drag = Some(Drag::Trim {
                            id,
                            start,
                            at: event.position.x,
                        });
                        cx.notify();
                    }),
                )
        };
        let fades = item.has_sound() && height > 40. && width > 40.;
        let fade = |start: bool| {
            let length = if start {
                item.sound.fade_in
            } else {
                item.sound.fade_out
            };
            // Not on top of the handles for trimming.
            let beside = if chosen { 11. } else { 4. };
            let x = (length as f32 / SECOND as f32 * self.zoom).min((width - 34.).max(0.));
            div()
                .id(if start { "fade in" } else { "fade out" })
                .absolute()
                .bottom(px(match item.content {
                    Content::Video(_) => 16.,
                    _ => height - 24.,
                }))
                .map(|s| {
                    if start {
                        s.left(px(x + beside))
                    } else {
                        s.right(px(x + beside))
                    }
                })
                .size(px(10.))
                .rounded_full()
                .bg(white())
                .border_2()
                .border_color(color)
                .cursor(CursorStyle::ResizeLeftRight)
                .when(length == 0 && !chosen, |s| {
                    s.opacity(0.).group_hover("block", |s| s.opacity(1.))
                })
                .tooltip(overlay::tip(if start { "Fade in" } else { "Fade out" }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |editor, _, _, cx| {
                        cx.stop_propagation();
                        editor.drag = Some(Drag::Fade { id, start });
                        cx.notify();
                    }),
                )
        };
        let speed = item
            .speed()
            .filter(|s| (s.factor - 1.).abs() > 0.001 || !s.curve.is_empty())
            .map(|speed| {
                if speed.curve.is_empty() {
                    format!("{}×", trim_zeros(speed.factor))
                } else {
                    "Curve".into()
                }
            });
        let reverse = matches!(&item.content, Content::Video(v) if v.reverse);
        let effects = item.effects.iter().filter(|e| e.on).count();
        let tag = |picture: Option<&'static str>, text: SharedString| {
            div()
                .flex_none()
                .h(px(14.))
                .px(px(4.))
                .flex()
                .items_center()
                .gap(px(3.))
                .rounded(px(4.))
                .bg(black().opacity(0.35))
                .text_size(px(10.))
                .children(picture.map(|p| icon(p, 9., white())))
                .when(!text.is_empty(), |s| s.child(text))
        };
        let label = (width > 26.).then(|| {
            div()
                .absolute()
                .left(px(if chosen { 12. } else { 7. }))
                .right(px(4.))
                .top(px(if height > 40. { 1. } else { 0. }))
                .h(px(if height > 40. { 17. } else { height - 2. }))
                .flex()
                .items_center()
                .gap(px(5.))
                .overflow_hidden()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(white().opacity(0.92))
                .child(icon(picture, 12., white().opacity(0.92)))
                .child(div().truncate().child(name))
                .children(speed.map(|text| tag(Some("speedometer-bold"), text.into())))
                .when(reverse, |s| s.child(tag(Some("rewind-bold"), "".into())))
                .when(effects > 0, |s| {
                    s.child(tag(Some("sparkle-bold"), effects.to_string().into()))
                })
                .when(item.look != Look::default(), |s| {
                    s.child(tag(Some("palette-bold"), "".into()))
                })
                .when(item.group.is_some(), |s| {
                    s.child(tag(Some("link-bold"), "".into()))
                })
        });
        let text = matches!(item.content, Content::Text(_));
        div()
            .id(("block", id))
            .group("block")
            .absolute()
            .left(px(from))
            .top(px(top - self.top))
            .w(px(width))
            .h(px(height))
            .rounded(px(6.))
            .overflow_hidden()
            .bg(color)
            .when(off, |s| s.opacity(0.4))
            .when(locked, |s| s.opacity(0.6))
            .cursor(if locked {
                CursorStyle::Arrow
            } else {
                CursorStyle::OpenHand
            })
            .child(drawing)
            .children(label)
            .child(div().absolute().size_full().rounded(px(6.)).map(|s| {
                if chosen {
                    s.border_2().border_color(white())
                } else {
                    s.border_1()
                        .border_color(white().opacity(0.1))
                        .group_hover("block", |s| s.border_color(white().opacity(0.45)))
                }
            }))
            .children(keys)
            .when(!locked, |s| {
                s.child(edge(true))
                    .child(edge(false))
                    .when(fades, |s| s.child(fade(true)).child(fade(false)))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |editor, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&editor.focus, cx);
                    let group = editor.project.with_group(&[id]);
                    if event.modifiers.control || event.modifiers.shift {
                        let mut chosen = editor.chosen.clone();
                        if chosen.contains(&id) {
                            chosen.retain(|c| !group.contains(c));
                        } else {
                            chosen.extend(group);
                        }
                        return editor.choose(chosen, cx);
                    }
                    if !editor.chosen.contains(&id) || editor.cut.is_some() {
                        editor.choose(group, cx);
                    }
                    // The item that was clicked is the one whose properties are shown.
                    if let Some(place) = editor.chosen.iter().position(|&c| c == id) {
                        editor.chosen.swap(0, place);
                        editor.show_text(cx);
                    }
                    if event.click_count == 2 && text {
                        editor.tab = Tab::Main;
                        let field = editor.text.focus_handle(cx);
                        window.focus(&field, cx);
                        return editor
                            .text
                            .update(cx, |field, cx| field.select_everything(cx));
                    }
                    if !locked {
                        let ids = editor.unlocked(&editor.chosen);
                        editor.drag = Some(Drag::Move {
                            ids,
                            lead: id,
                            at: event.position,
                            moved: false,
                        });
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |editor, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if !editor.chosen.contains(&id) {
                        let group = editor.project.with_group(&[id]);
                        editor.choose(group, cx);
                    }
                    editor.block_menu(id, event.position, window, cx);
                }),
            )
    }

    /// The keys of a chosen block, which can be dragged along it.
    fn key_marks(&self, item: &Item, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let id = item.id;
        let mut copy = item.clone();
        let values: Vec<Value> = copy.values_mut().into_iter().map(|v| v.clone()).collect();
        let mut marks = Vec::new();
        for (value, keys) in values.iter().enumerate().filter(|(_, v)| v.is_animated()) {
            for key in &keys.keys {
                let at = key.at;
                let x = at as f32 / SECOND as f32 * self.zoom;
                let mark = div()
                    .id(ElementId::from((("key", value).into(), at.to_string())))
                    .absolute()
                    .left(px(x - 7.))
                    .bottom(px(1.))
                    .size(px(14.))
                    .cursor_pointer()
                    .child(icon("diamond-fill", 13., theme::accent()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |editor, _, _, cx| {
                            cx.stop_propagation();
                            let start = editor.project.item(id).map_or(0, |i| i.start);
                            editor.seek(start + at, cx);
                            editor.drag = Some(Drag::Key { id, value, at });
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |editor, _, _, cx| {
                            cx.stop_propagation();
                            editor.change(cx, |project| {
                                if let Some(value) = project
                                    .item_mut(id)
                                    .and_then(|i| i.values_mut().into_iter().nth(value))
                                {
                                    value.remove_key(at, 0);
                                }
                            });
                        }),
                    );
                marks.push(mark.into_any_element());
            }
        }
        marks
    }

    /// The place where two clips meet: a transition, or room for one.
    fn joint(
        &self,
        item: &Item,
        (top, height): (f32, f32),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = item.id;
        let x = self.x(item.start);
        let chosen = self.cut == Some(id);
        let middle = top - self.top + height / 2.;
        let Some(transition) = item.transition else {
            return div()
                .id(("joint", id))
                .group("joint")
                .absolute()
                .left(px(x - 11.))
                .top(px(middle - 11.))
                .size(px(22.))
                .child(
                    div()
                        .size_full()
                        .rounded(px(6.))
                        .bg(white())
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(0.)
                        .cursor_pointer()
                        .group_hover("joint", |s| s.opacity(1.))
                        .child(icon("plus-bold", 12., black())),
                )
                .tooltip(overlay::tip("Add a transition"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |editor, _, _, cx| {
                        cx.stop_propagation();
                        editor.add_transition(id, TransitionKind::Dissolve, cx);
                    }),
                );
        };
        let wide = (transition.length as f32 / SECOND as f32 * self.zoom).max(20.);
        let grip = |start: bool| {
            div()
                .id(if start { "earlier" } else { "later" })
                .absolute()
                .top_0()
                .bottom_0()
                .map(|s| if start { s.left_0() } else { s.right_0() })
                .w(px(5.))
                .cursor(CursorStyle::ResizeLeftRight)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |editor, _, _, cx| {
                        cx.stop_propagation();
                        editor.cut = Some(id);
                        editor.drag = Some(Drag::Transition { id });
                        cx.notify();
                    }),
                )
        };
        div()
            .id(("joint", id))
            .absolute()
            .left(px(x - wide / 2.))
            .top(px(middle - 13.))
            .w(px(wide))
            .h(px(26.))
            .rounded(px(6.))
            .bg(if chosen {
                theme::accent()
            } else {
                rgba(0xf2f3f5e6).into()
            })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon(
                "arrows-left-right-bold",
                13.,
                if chosen { theme::on_accent() } else { black() },
            ))
            .child(grip(true))
            .child(grip(false))
            .tooltip(overlay::tip(transition.kind.name()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |editor, _, window, cx| {
                    cx.stop_propagation();
                    window.focus(&editor.focus, cx);
                    editor.choose(Vec::new(), cx);
                    editor.cut = Some(id);
                    cx.notify();
                }),
            )
    }

    pub(super) fn add_transition(&mut self, id: u64, kind: TransitionKind, cx: &mut Context<Self>) {
        self.change(cx, |project| {
            let most = longest_transition(project, id);
            if let Some(item) = project.item_mut(id) {
                let length = item.transition.map_or(SECOND / 2, |t| t.length).min(most);
                item.transition = Some(Transition { kind, length });
            }
        });
        self.chosen.clear();
        self.cut = Some(id);
        if let Some(start) = self
            .project
            .item(id)
            .map(|i| i.start)
            .filter(|_| !self.playing)
        {
            self.seek(start, cx);
        }
        cx.notify();
    }

    /// Pictures, waveforms and marks inside of a block.
    fn drawing(
        &self,
        item: &Item,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = window.current_view();
        let zoom = self.zoom;
        // Only what is on screen gets painted. Blocks can be very wide.
        let shown = (
            (-self.x(item.start)).max(0.),
            self.view_width() - self.x(item.start),
        );
        let mut waves: Vec<(Arc<Vec<u8>>, Hsla)> = Vec::new();
        let mut strip: Option<Strip> = None;
        match &item.content {
            Content::Video(v) => {
                strip = files::strip(&v.file, v.full, view, cx);
                if !v.freeze {
                    for stream in v.streams.iter().filter(|s| !s.muted) {
                        if let Some(wave) = files::wave(&v.file, stream.index, view, cx) {
                            waves.push((wave, role_color(stream.role)));
                        }
                    }
                }
            }
            Content::Image(p) => strip = files::strip(&p.file, 0, view, cx),
            Content::Sound(s) => {
                let wave = match &s.source {
                    SoundSource::File(file, stream) => files::wave(file, *stream, view, cx),
                    SoundSource::Effect(name) => files::effect_wave(name, cx),
                };
                waves.extend(wave.map(|wave| (wave, role_color(s.role))));
            }
            _ => return div().into_any_element(),
        }
        let marks: Vec<(f32, bool)> = item
            .moments()
            .iter()
            .map(|(at, label)| {
                (
                    ((at - item.start) as f32 / SECOND as f32) * zoom,
                    label.is_empty(),
                )
            })
            .collect();
        let item = item.clone();
        canvas(
            |_, _, _| (),
            move |area, _, window, cx| {
                let film = matches!(item.content, Content::Video(_));
                let place = |x: f32, y: f32, w: f32, h: f32| {
                    Bounds::new(area.origin + point(px(x), px(y)), size(px(w), px(h)))
                };
                let width = f32::from(area.size.width);
                let (low, high) = (shown.0.min(width), shown.1.min(width));
                let time = |x: f32| (f64::from(x) / f64::from(zoom) * SECOND as f64) as Time;
                if let Some(strip) = &strip {
                    let tall = if film {
                        height - 18. - 17.
                    } else {
                        height - 19.
                    };
                    let wide = (tall * strip.aspect).max(8.);
                    let first = (low / wide).floor() as i64;
                    for n in first..=(high / wide).ceil() as i64 {
                        let x = n as f32 * wide;
                        let frame = match &item.content {
                            Content::Video(v) => {
                                let at = v.file_time(time((x + wide / 2.).min(width)));
                                (at as f64 / v.full.max(1) as f64 * strip.count as f64) as usize
                            }
                            _ => 0,
                        };
                        let frame = frame.min(strip.count - 1);
                        let tile = place(x, 18., wide + 0.5, tall);
                        let _ = window.paint_image(
                            tile,
                            tile,
                            Corners::default(),
                            strip.frames.clone(),
                            frame,
                            false,
                        );
                    }
                }
                let (from, span, speed, reverse) = match &item.content {
                    Content::Video(v) => (v.from, v.span, &v.speed, v.reverse),
                    Content::Sound(s) => (s.from, s.span, &s.speed, false),
                    _ => return,
                };
                let (floor, tall) = if film {
                    (height - 1., 16.)
                } else {
                    (height - 3., height - 21.)
                };
                let per_second = media::WAVE_RATE as f32;
                let step = 3.;
                let mut x = (low / step).floor() * step;
                while x < high {
                    let file = |x: f32| {
                        let covered = speed.covered(time(x), span);
                        let at = if reverse {
                            from + span - covered
                        } else {
                            from + covered
                        };
                        (at as f32 / SECOND as f32 * per_second) as usize
                    };
                    let (a, b) = (file(x), file(x + step));
                    let (a, b) = (a.min(b), a.max(b).max(a.min(b) + 1));
                    let fade = item.sound.fade_in.max(1) as f32;
                    let out = item.sound.fade_out.max(1) as f32;
                    let t = time(x) as f32;
                    let shape = (t / fade).min((item.length as f32 - t) / out).clamp(0., 1.);
                    let volume = if item.sound.muted {
                        0.05
                    } else {
                        item.sound.volume.at(time(x)).clamp(0., 1.6) * shape
                    };
                    for (wave, color) in &waves {
                        let loud = wave
                            .get(a.min(wave.len())..b.min(wave.len()))
                            .and_then(|part| part.iter().max())
                            .copied()
                            .unwrap_or(0);
                        let h = (f32::from(loud) / 255. * volume * tall).clamp(1., tall);
                        // Several tracks lie on top of each other.
                        let color = color.opacity(if waves.len() > 1 { 0.6 } else { 0.85 });
                        window.paint_quad(fill(place(x, floor - h, step - 1., h), color));
                    }
                    x += step;
                }
                for &(x, beat) in marks.iter().filter(|m| m.0 >= low && m.0 <= high) {
                    if beat {
                        window.paint_quad(fill(
                            place(x - 0.5, height - 6., 1., 5.),
                            white().opacity(0.75),
                        ));
                    } else {
                        let spot = place(x - 4.5, height - 26., 9., 9.);
                        window.paint_quad(fill(
                            place(x - 0.5, 18., 1., height - 18.),
                            theme::accent().opacity(0.8),
                        ));
                        window.paint_quad(
                            fill(spot, theme::accent())
                                .corner_radii(px(4.5))
                                .border_widths(px(1.5))
                                .border_color(black().opacity(0.7)),
                        );
                    }
                }
                let _ = cx;
            },
        )
        .absolute()
        .size_full()
        .into_any_element()
    }
}

/// A transition may not be longer than the shorter of its two clips.
pub fn longest_transition(project: &Project, id: u64) -> Time {
    let Some(track) = project.track_of(id).map(|n| &project.tracks[n]) else {
        return SECOND;
    };
    let index = track.items.iter().position(|i| i.id == id).unwrap_or(0);
    let before = index.checked_sub(1).map_or(0, |n| track.items[n].length);
    track.items[index]
        .length
        .min(before)
        .clamp(SHORTEST * 3, 3 * SECOND)
}

/// Writes a short line directly, for places that are painted.
pub fn write_text(
    text: SharedString,
    size: f32,
    color: Hsla,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let mut font = window.text_style().font();
    font.features = steady_digits();
    let run = TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text, px(size), &[run], None);
    let _ = line.paint(at, px(size * 1.3), TextAlign::Left, None, window, cx);
}

/// 1.5 instead of 1.50, and 2 instead of 2.00.
pub fn trim_zeros(value: f32) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}
