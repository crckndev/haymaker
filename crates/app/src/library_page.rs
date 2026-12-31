//! Every clip, with filters, sorting, and doing something with many at once.

use crate::cards::{self, Options, clip_card};
use crate::controls::{Button, Segments, Select, Slider, icon, nothing, pill, title};
use crate::grid::Grid;
use crate::home::outcome_color;
use crate::motion::{self, Arrive, LIVELY, SMOOTH};
use crate::overlay::{self};
use crate::scroller::{Scroll, bar};
use crate::shell::{self};
use crate::store::{prefs, set_prefs, store, unix_time};
use crate::{editor, exports, format, theme};
use gpui::prelude::*;
use gpui::*;
use library::{Clip, Game, Kind, Match};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::time::Instant;

actions!(
    library,
    [
        Up, Down, Left, Right, First, Last, FarUp, FarDown, Tick, CopyClip, EditClips, Open,
        Favorite, Trash, TakeAll, TakeNone
    ]
);

pub fn bind_keys(cx: &mut App) {
    let on = Some("Library");
    cx.bind_keys([
        KeyBinding::new("up", Up, on),
        KeyBinding::new("down", Down, on),
        KeyBinding::new("left", Left, on),
        KeyBinding::new("right", Right, on),
        KeyBinding::new("home", First, on),
        KeyBinding::new("end", Last, on),
        KeyBinding::new("e", EditClips, on),
        KeyBinding::new("ctrl-c", CopyClip, on),
        KeyBinding::new("space", Tick, on),
        KeyBinding::new("pageup", FarUp, on),
        KeyBinding::new("pagedown", FarDown, on),
        KeyBinding::new("enter", Open, on),
        KeyBinding::new("f", Favorite, on),
        KeyBinding::new("delete", Trash, on),
        KeyBinding::new("ctrl-a", TakeAll, on),
        KeyBinding::new("ctrl-d", TakeNone, on),
    ]);
}

const TOOLS: f32 = 148.;
const LINE: f32 = 64.;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    All,
    Auto,
    Saved,
    Recordings,
    Screenshots,
    Favorites,
    Trash,
}

const TABS: [(Tab, &str, &str); 7] = [
    (Tab::All, "All", "squares-four-bold"),
    (Tab::Auto, "Auto clips", "magic-wand-bold"),
    (Tab::Saved, "Saved", "bookmark-simple-bold"),
    (Tab::Recordings, "Recordings", "record-bold"),
    (Tab::Screenshots, "Screenshots", "camera-bold"),
    (Tab::Favorites, "Favorites", "star-bold"),
    (Tab::Trash, "Trash", "trash-bold"),
];

impl Tab {
    fn takes(self, clip: &Clip) -> bool {
        match self {
            Self::All => true,
            Self::Auto => clip.kind == Kind::Auto,
            Self::Saved => matches!(clip.kind, Kind::Saved | Kind::Imported | Kind::Edited),
            Self::Recordings => matches!(clip.kind, Kind::Recording | Kind::Whole),
            Self::Screenshots => clip.kind == Kind::Screenshot,
            Self::Favorites => clip.favorite,
            Self::Trash => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Order {
    Matches,
    Newest,
    Oldest,
    Best,
    Longest,
    Watched,
}

const ORDERS: [(Order, &str); 6] = [
    (Order::Matches, "By match"),
    (Order::Newest, "Newest first"),
    (Order::Oldest, "Oldest first"),
    (Order::Best, "Best first"),
    (Order::Longest, "Longest first"),
    (Order::Watched, "Most watched"),
];

const TIMES: [(&str, i64); 4] = [
    ("Today", 1),
    ("This week", 7),
    ("This month", 31),
    ("This year", 366),
];

#[derive(Default)]
struct Filters {
    game: Option<String>,
    map: Option<String>,
    moment: Option<String>,
    weapon: Option<String>,
    tag: Option<String>,
    time: Option<usize>,
}

pub struct LibraryPage {
    tab: Tab,
    order: Order,
    filters: Filters,
    text: String,
    list: bool,
    /// What the filters leave.
    shown: Rc<Vec<Match>>,
    ids: Rc<Vec<i64>>,
    /// When other clips were shown the last time, on the clock for movements.
    changed: f64,
    /// The width that the cards were laid out for.
    laid: f32,
    grid: Grid,
    scroll: Scroll,
    chosen: Option<i64>,
    ticked: Rc<HashSet<i64>>,
    /// The last clip that was ticked, for picking a range.
    last: Option<i64>,
    focus: FocusHandle,
}

impl LibraryPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe(&store(cx), |page, _, cx| page.refresh(cx))
            .detach();
        let mut page = Self {
            tab: Tab::All,
            order: Order::Matches,
            filters: Filters::default(),
            text: String::new(),
            list: false,
            shown: Rc::default(),
            ids: Rc::default(),
            changed: motion::now(),
            laid: 0.,
            grid: Grid::new(1., 1., true, std::iter::empty()),
            scroll: Scroll::default(),
            chosen: None,
            ticked: Rc::default(),
            last: None,
            focus: cx.focus_handle(),
        };
        page.refresh(cx);
        page
    }

    pub fn search(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text = text.to_owned();
        self.scroll.jump(0.);
        self.refresh(cx);
    }

    /// Lets go of ticked or chosen clips. Returns whether there were any.
    pub fn let_go(&mut self, cx: &mut Context<Self>) -> bool {
        let any = !self.ticked.is_empty() || self.chosen.is_some();
        (self.ticked, self.chosen) = (Rc::default(), None);
        cx.notify();
        any
    }

    pub fn choose_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.choose(0, window, cx);
    }

    /// Works out what to show after anything changed.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.changed = motion::now();
        let store = store(cx);
        let found = library::filter(&store.read(cx).matches, &self.text);
        let since = self.filters.time.map(|n| unix_time() - TIMES[n].1 * 86_400);
        let (tab, filters) = (self.tab, &self.filters);
        let same = |wanted: &Option<String>, value: Option<&str>| {
            wanted.as_deref().is_none_or(|w| value == Some(w))
        };
        let mut shown: Vec<Match> = found
            .into_iter()
            .filter(|m| {
                same(&filters.game, Some(m.game.name())) && same(&filters.map, m.map.as_deref())
            })
            .map(|mut m| {
                m.clips.retain(|c| {
                    let tagged = |tag: &String| c.tags.iter().any(|t| t == tag);
                    tab.takes(c)
                        && same(&filters.moment, Some(&c.title))
                        && same(&filters.weapon, c.weapon.as_deref())
                        && filters.tag.as_ref().is_none_or(tagged)
                        && since.is_none_or(|since| c.created >= since)
                });
                m
            })
            .filter(|m| !m.clips.is_empty())
            .collect();
        if self.order != Order::Matches {
            // Every clip becomes a group of its own, so it keeps its match.
            let mut single: Vec<Match> = shown
                .into_iter()
                .flat_map(|m| {
                    let bare = Match {
                        clips: Vec::new(),
                        ..m
                    };
                    m.clips.into_iter().map(move |clip| Match {
                        clips: vec![clip],
                        ..bare.clone()
                    })
                })
                .collect();
            let key = |m: &Match| {
                let clip = &m.clips[0];
                match self.order {
                    Order::Oldest => clip.created,
                    Order::Best => -i64::from(clip.score()),
                    Order::Longest => -i64::from(clip.kept_ms()),
                    Order::Watched => -i64::from(clip.views),
                    _ => -clip.created,
                }
            };
            single.sort_by_key(key);
            shown = single;
        }
        self.ids = Rc::new(shown.iter().flat_map(|m| &m.clips).map(|c| c.id).collect());
        if !self.ticked.is_empty() {
            let there: HashSet<i64> = self.ids.iter().copied().collect();
            let ticked = self.ticked.iter().copied();
            self.ticked = Rc::new(ticked.filter(|id| there.contains(id)).collect());
        }
        self.shown = Rc::new(shown);
        cx.notify();
    }

    fn tick(&mut self, id: i64, range: bool, cx: &mut Context<Self>) {
        let mut ticked = (*self.ticked).clone();
        let place = |id| self.ids.iter().position(|&other| other == id);
        if let Some((from, to)) = self.last.filter(|_| range).and_then(place).zip(place(id)) {
            ticked.extend(&self.ids[from.min(to)..=from.max(to)]);
        } else if !ticked.remove(&id) {
            ticked.insert(id);
        }
        self.last = Some(id);
        self.ticked = Rc::new(ticked);
        cx.notify();
    }

    /// What keys act on: the ticked clips, else the chosen one.
    fn current(&self) -> Vec<i64> {
        if self.ticked.is_empty() {
            self.chosen.into_iter().collect()
        } else {
            self.ids
                .iter()
                .copied()
                .filter(|id| self.ticked.contains(id))
                .collect()
        }
    }

    fn choose(&mut self, index: usize, window: &Window, cx: &mut Context<Self>) {
        let Some(&id) = self.ids.get(index) else {
            return;
        };
        self.chosen = Some(id);
        let view = f32::from(window.viewport_size().height) - theme::TOP_BAR - TOOLS;
        let (group, number) = self.position(index);
        let (top, bottom) = if self.list {
            (index as f32 * LINE, (index + 1) as f32 * LINE)
        } else {
            let card = self.grid.card(group, number);
            (card.y - 60., card.y + card.h)
        };
        self.scroll.reveal(top.max(0.), bottom + 30., view);
        cx.notify();
    }

    /// The group a clip is in, and its number there.
    fn position(&self, mut index: usize) -> (usize, usize) {
        if self.order != Order::Matches {
            return (0, index);
        }
        for (group, found) in self.shown.iter().enumerate() {
            if index < found.clips.len() {
                return (group, index);
            }
            index -= found.clips.len();
        }
        (0, 0)
    }

    fn step(&mut self, by: i32, rows: bool, window: &Window, cx: &mut Context<Self>) {
        let now = self
            .chosen
            .and_then(|id| self.ids.iter().position(|&other| other == id));
        let Some(now) = now else {
            return self.choose(0, window, cx);
        };
        let by = if rows && !self.list {
            by * self.grid.columns() as i32
        } else {
            by
        };
        let to = (now as i32 + by).clamp(0, self.ids.len() as i32 - 1);
        self.choose(to as usize, window, cx);
    }

    fn filter_bar(&self, cx: &mut Context<Self>) -> Div {
        let store = store(cx);
        let matches = &store.read(cx).matches;
        let clips = || matches.iter().flat_map(|m| &m.clips);
        let sorted = |values: BTreeSet<String>| values.into_iter().collect::<Vec<_>>();
        let games = sorted(matches.iter().map(|m| m.game.name().to_owned()).collect());
        let maps = sorted(matches.iter().filter_map(|m| m.map.clone()).collect());
        let moments = sorted(clips().map(|c| c.title.clone()).collect());
        let weapons = sorted(clips().filter_map(|c| c.weapon.clone()).collect());
        let tags = sorted(clips().flat_map(|c| c.tags.clone()).collect());
        type Part = fn(&mut Filters) -> &mut Option<String>;
        let choice = |name: &'static str,
                      picture: &'static str,
                      values: Vec<String>,
                      now: &Option<String>,
                      part: Part| {
            let current = now
                .as_ref()
                .and_then(|now| values.iter().position(|v| v == now));
            let labels =
                std::iter::once(format!("Any {}", name.to_lowercase())).chain(values.clone());
            let label = current.map_or(name.to_owned(), |n| values[n].clone());
            let page = cx.entity();
            let on = current.is_some();
            (!values.is_empty()).then(|| {
                div()
                    .rounded(theme::CONTROL_CORNER)
                    .when(on, |s| s.border_1().border_color(theme::accent()))
                    .child(
                        Select::new(name, labels, current.map(|n| n + 1), move |index, _, cx| {
                            let value = index.checked_sub(1).map(|n| values[n].clone());
                            page.update(cx, |page, cx| {
                                *part(&mut page.filters) = value;
                                page.scroll.jump(0.);
                                page.refresh(cx);
                            });
                        })
                        .title(label)
                        .icon(picture)
                        .small(),
                    )
            })
        };
        let f = &self.filters;
        let any = [&f.game, &f.map, &f.moment, &f.weapon, &f.tag]
            .iter()
            .any(|v| v.is_some());
        let page = cx.entity();
        let times = std::iter::once("Any time").chain(TIMES.map(|time| time.0));
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .children(choice(
                "Game",
                "game-controller-bold",
                games,
                &f.game,
                |f| &mut f.game,
            ))
            .children(choice("Map", "map-trifold-bold", maps, &f.map, |f| {
                &mut f.map
            }))
            .children(choice(
                "Moment",
                "lightning-bold",
                moments,
                &f.moment,
                |f| &mut f.moment,
            ))
            .children(choice(
                "Weapon",
                "crosshair-bold",
                weapons,
                &f.weapon,
                |f| &mut f.weapon,
            ))
            .children(choice("Tag", "tag-bold", tags, &f.tag, |f| &mut f.tag))
            .child(
                Select::new(
                    "time",
                    times,
                    Some(f.time.map_or(0, |n| n + 1)),
                    move |index, _, cx| {
                        page.update(cx, |page, cx| {
                            page.filters.time = index.checked_sub(1);
                            page.refresh(cx);
                        });
                    },
                )
                .icon("calendar-blank-bold")
                .small(),
            )
            .when(any || f.time.is_some(), |s| {
                s.child(
                    Button::new("clear", "Clear")
                        .small()
                        .quiet()
                        .icon("x-bold")
                        .on_click(cx.listener(|page, _, _, cx| {
                            page.filters = Filters::default();
                            page.refresh(cx);
                        })),
                )
            })
    }

    fn tools(&self, cx: &mut Context<Self>) -> Div {
        let tabs = TABS.iter().map(|&(_, name, picture)| (name, Some(picture)));
        let tab = TABS.iter().position(|tab| tab.0 == self.tab).unwrap_or(0);
        let order = ORDERS.iter().position(|order| order.0 == self.order);
        let (page, view, sort) = (cx.entity(), cx.entity(), cx.entity());
        let count = self.ids.len();
        let count = if self.tab == Tab::Trash {
            store(cx).read(cx).trashed.len()
        } else {
            count
        };
        div()
            .h(px(TOOLS))
            .px(px(theme::GUTTER))
            .pt(px(18.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(title("Library"))
                    .child(pill(format::count(count, "clip"), theme::text_muted()))
                    .child(div().flex_1())
                    .child(
                        Button::new("import", "Import")
                            .icon("download-simple-bold")
                            .on_click(|_, _, cx| exports::import_files(cx)),
                    )
                    .child(
                        Button::new("new", "New edit")
                            .icon("plus-bold")
                            .main()
                            .on_click(|_, window, cx| shell::edit_clips(&[], window, cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(Segments::new("tabs", tabs, tab, move |index, _, cx| {
                        page.update(cx, |page, cx| {
                            page.tab = TABS[index].0;
                            page.scroll.jump(0.);
                            page.let_go(cx);
                            page.refresh(cx);
                        });
                    }))
                    .child(div().flex_1())
                    .when(!self.list, |s| {
                        s.child(icon("squares-four-bold", 14., theme::text_faint()))
                            .child(div().w(px(90.)).child(Slider::new(
                                "size",
                                prefs(cx).window.card_width,
                                200. ..=420.,
                                |width, _, _, cx| set_prefs(cx, |s| s.window.card_width = width),
                            )))
                    })
                    .child(
                        Select::new("order", ORDERS.map(|o| o.1), order, move |index, _, cx| {
                            sort.update(cx, |page, cx| {
                                page.order = ORDERS[index].0;
                                page.refresh(cx);
                            });
                        })
                        .icon("sort-ascending-bold")
                        .small(),
                    )
                    .child(Segments::new(
                        "view",
                        [("", Some("squares-four-bold")), ("", Some("list-bold"))],
                        usize::from(self.list),
                        move |index, _, cx| {
                            view.update(cx, |page, cx| {
                                page.list = index == 1;
                                page.scroll.jump(0.);
                                motion::enter(cx.entity_id(), (0., 22.), cx);
                                cx.notify();
                            });
                        },
                    )),
            )
            .child(self.filter_bar(cx))
    }

    fn group_heading(&self, found: &Match, now: i64) -> Div {
        let ids: Rc<Vec<i64>> = Rc::new(found.clips.iter().map(|c| c.id).collect());
        let (all, montage) = (ids.clone(), ids);
        let game = match found.map {
            Some(_) => format!("{} · ", found.game.name()),
            None => String::new(),
        };
        let id = found.id as usize;
        div()
            .absolute()
            .left(px(theme::BLEED))
            .h(px(34.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(icon(game_symbol(&found.game), 20., theme::text_muted()))
            .child(
                div()
                    .text_size(px(18.))
                    .line_height(px(24.))
                    .font_weight(FontWeight::BOLD)
                    .child(found.heading().to_owned()),
            )
            .children(
                found
                    .result()
                    .zip(found.outcome)
                    .map(|(text, outcome)| pill(text, outcome_color(outcome))),
            )
            .child(
                div()
                    .text_color(theme::text_muted())
                    .child(game + &format::when(found.started, now)),
            )
            .child(div().flex_1())
            .child(
                Button::new(("play", id), "Play all")
                    .small()
                    .quiet()
                    .icon("play-fill")
                    .on_click(move |_, window, cx| {
                        if let Some(&first) = all.first() {
                            shell::open_clip(first, all.clone(), None, window, cx);
                        }
                    }),
            )
            .child(
                Button::new(("montage", id), "Montage")
                    .small()
                    .quiet()
                    .icon("magic-wand-fill")
                    .on_click(move |_, window, cx| editor::montage(&montage, window, cx)),
            )
    }

    fn options(&self, id: i64, cx: &mut Context<Self>) -> Options {
        let page = cx.entity();
        Options {
            scope: "library",
            list: self.ids.clone(),
            chosen: self.chosen == Some(id),
            ticked: (!self.ticked.is_empty()).then(|| self.ticked.contains(&id)),
            album: None,
            tick: Some(Rc::new(move |id, range, cx| {
                page.update(cx, |page, cx| page.tick(id, range, cx));
            })),
        }
    }

    fn cards(&mut self, size: (f32, f32), window: &mut Window, cx: &mut Context<Self>) -> Div {
        let width = size.0 - 2. * theme::GUTTER;
        let shown = self.shown.clone();
        let grouped = self.order == Order::Matches;
        let narrowest = prefs(cx).window.card_width;
        let groups: Vec<Vec<(&Match, &Clip)>> = if grouped {
            shown
                .iter()
                .map(|m| m.clips.iter().map(|c| (m, c)).collect())
                .collect()
        } else {
            vec![shown.iter().map(|m| (m, &m.clips[0])).collect()]
        };
        self.grid = Grid::new(width, narrowest, grouped, groups.iter().map(Vec::len));
        let offset = self.offset(self.grid.height(), size.1, window);
        let now = unix_time();
        // Cards glide to their new places, but stay with the edges of a window that is resized.
        let resized = self.laid != width;
        self.laid = width;
        // What was not there before a change fades in. While scrolling, everything just is there.
        let fresh = motion::now() - self.changed < 0.2 && !motion::is_new(cx);
        let mut before = 0;
        let mut list = div();
        for index in self.grid.visible(-offset, size.1 - offset) {
            if grouped {
                let id = ElementId::from(("group", shown[index].id as usize));
                let top = self.grid.heading(index);
                let top = motion::glide(id, top, resized, SMOOTH, window, cx);
                let part = motion::arrived(1 + before, window, cx);
                list = list.child(
                    self.group_heading(&shown[index], now)
                        .top(px(offset + top + 24. * (1. - part)))
                        .opacity(part)
                        .w(px(width)),
                );
            }
            for (number, (found, clip)) in groups[index].iter().enumerate() {
                let place = self.grid.card(index, number);
                if offset + place.y + place.h > -20. && offset + place.y < size.1 {
                    let options = self.options(clip.id, cx);
                    let own = |name: &'static str| (name, clip.id as usize);
                    let x = motion::glide(own("x"), place.x, resized, SMOOTH, window, cx);
                    let y = motion::glide(own("y"), place.y, resized, SMOOTH, window, cx);
                    let from = if fresh { 0. } else { 1. };
                    let there = motion::follow_from(own("there"), from, 1., SMOOTH, window, cx);
                    let part = motion::arrived(1 + before, window, cx);
                    before += 1;
                    let card = clip_card(found, clip, place.w, options, window, cx)
                        .absolute()
                        .opacity(part * there)
                        .left(px(theme::BLEED + x))
                        .top(px(offset + y + 26. * (1. - part)));
                    list = list.child(card);
                }
            }
        }
        list
    }

    /// Moves the scroll position on, and returns where the content starts.
    fn offset(&mut self, content: f32, view: f32, window: &mut Window) -> f32 {
        const TOP: f32 = 8.;
        if self.scroll.step(Instant::now(), TOP + content + 60. - view) {
            window.request_animation_frame();
        }
        let scale = window.scale_factor();
        TOP - (self.scroll.at() * scale).round() / scale
    }

    fn lines(&mut self, size: (f32, f32), window: &mut Window, cx: &mut Context<Self>) -> Div {
        let shown = self.shown.clone();
        let clips: Vec<_> = shown
            .iter()
            .flat_map(|m| m.clips.iter().map(move |c| (m, c)))
            .collect();
        let offset = self.offset(clips.len() as f32 * LINE, size.1, window);
        let first = (-offset / LINE).max(0.) as usize;
        let last = ((size.1 - offset) / LINE).ceil().max(0.) as usize;
        let now = unix_time();
        let width = size.0 - 2. * theme::GUTTER;
        let mut list = div();
        for (index, (found, clip)) in clips.iter().enumerate().take(last).skip(first) {
            let id = clip.id;
            let (ticked, chosen) = (self.ticked.contains(&id), self.chosen == Some(id));
            let (open, cell) = (self.ids.clone(), |width: f32, text: String| {
                div()
                    .w(px(width))
                    .flex_none()
                    .truncate()
                    .text_color(theme::text_muted())
                    .child(text)
            });
            let file = cards::poster(clip);
            let picture = crate::pictures::cover(
                crate::pictures::Kind::Whole,
                &file,
                theme::SMALL_CORNER,
                (85., 48.),
                window,
                cx,
            );
            let part = motion::arrived(1 + index - first, window, cx);
            let line = div()
                .id(("line", id as u64))
                .absolute()
                .opacity(part)
                .left(px(theme::BLEED))
                .top(px(offset + index as f32 * LINE + 20. * (1. - part)))
                .w(px(width))
                .h(px(LINE - 4.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(14.))
                .rounded(px(10.))
                .cursor_pointer()
                .when(ticked, |s| s.bg(theme::accent().opacity(0.1)))
                .when(chosen, |s| s.bg(theme::control()))
                .hover(|s| s.bg(theme::control()))
                .child(
                    Button::icon_only(
                        "tick",
                        if ticked {
                            "check-square-fill"
                        } else {
                            "square"
                        },
                        "Select",
                    )
                    .small()
                    .on(ticked)
                    .on_click(cx.listener(
                        move |page, event: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            page.tick(id, event.modifiers().shift, cx);
                        },
                    )),
                )
                .child(picture)
                .child(icon(cards::symbol(clip), 17., theme::text_muted()))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(clip.title.clone()),
                )
                .child(cell(230., cards::about(found, clip)))
                .child(cell(150., found.game.name().to_owned()))
                .child(cell(150., format::when(clip.created, now)))
                .child(cell(52., format::length(clip.kept_ms())))
                .child(cell(70., format::bytes(clip.bytes)))
                .child(
                    Button::icon_only(
                        "star",
                        if clip.favorite { "star-fill" } else { "star" },
                        "Favorite",
                    )
                    .small()
                    .on(clip.favorite)
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        store(cx).update(cx, |s, cx| s.toggle_favorite(id, cx));
                    }),
                )
                .on_click(cx.listener(move |page, event: &ClickEvent, window, cx| {
                    if event.modifiers().control || !page.ticked.is_empty() {
                        return page.tick(id, event.modifiers().shift, cx);
                    }
                    shell::open_clip(id, open.clone(), None, window, cx);
                }))
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    overlay::menu(
                        event.position,
                        cards::actions(vec![id], None, cx),
                        window,
                        cx,
                    );
                });
            list = list.child(line);
        }
        list
    }

    fn trash(&mut self, size: (f32, f32), window: &mut Window, cx: &mut Context<Self>) -> Div {
        let store = store(cx);
        let trashed = store.read(cx).trashed.clone();
        if trashed.is_empty() {
            return div().size_full().child(nothing(
                "trash",
                "The trash is empty",
                format!("Clips stay here for {} days.", prefs(cx).storage.trash_days),
            ));
        }
        let card = prefs(cx).window.card_width.min(300.);
        let cards = trashed.iter().map(|trashed| {
            let (clip, id) = (&trashed.clip, trashed.clip.id);
            let place = (card, (card * 9. / 16.).round());
            let kind = crate::pictures::Kind::Whole;
            let file = cards::poster(clip);
            div()
                .w(px(card))
                .child(
                    crate::pictures::cover(kind, &file, theme::CARD_CORNER, place, window, cx)
                        .opacity(0.6),
                )
                .child(
                    div()
                        .pt(px(8.))
                        .flex()
                        .items_center()
                        .child(div().flex_1().truncate().child(clip.title.clone()))
                        .child(
                            Button::new(("restore", id as usize), "Restore")
                                .small()
                                .icon("arrow-counter-clockwise-bold")
                                .on_click(move |_, _, cx| {
                                    crate::store::store(cx)
                                        .update(cx, |s, cx| s.restore(&[id], cx));
                                }),
                        ),
                )
        });
        let cards: Vec<_> = cards.collect();
        let content = div()
            .px(px(theme::BLEED))
            .pb(px(40.))
            .w(px(size.0 - theme::GUTTER))
            .flex()
            .flex_wrap()
            .gap(px(16.))
            .children(cards);
        let empty = Button::new("empty", "Empty trash")
            .icon("trash-bold")
            .danger()
            .on_click(|_, window, cx| {
                overlay::confirm(
                    "Empty the trash?",
                    "The clips in it are deleted for good. This cannot be undone.",
                    "Delete for good",
                    |_, cx| {
                        crate::store::store(cx).update(cx, |s, cx| s.empty_trash(i64::MAX, cx));
                    },
                    window,
                    cx,
                );
            });
        div()
            .size_full()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(crate::scroller::Scroller::new("trash", content)),
            )
            .child(
                div()
                    .absolute()
                    .right(px(theme::GUTTER))
                    .bottom(px(20.))
                    .child(empty),
            )
    }

    /// What can be done with the ticked clips.
    fn tray(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        if self.ticked.is_empty() {
            return None;
        }
        let below = motion::follow_from("tray", 80., 0., LIVELY, window, cx);
        let ids = self.current();
        let (edit, album, star, trash) = (ids.clone(), ids.clone(), ids.clone(), ids.clone());
        Some(
            div()
                .absolute()
                .bottom(px(20. - below))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .h(px(54.))
                        .pl(px(20.))
                        .pr(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(14.))
                        .bg(theme::control())
                        .border_1()
                        .border_color(theme::line_strong())
                        .shadow(theme::shadow())
                        .occlude()
                        .child(
                            div()
                                .mr(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("{} selected", ids.len())),
                        )
                        .child(
                            Button::new("combine", "Edit together")
                                .icon("scissors-fill")
                                .main()
                                .on_click(move |_, window, cx| {
                                    shell::edit_clips(&edit, window, cx)
                                }),
                        )
                        .child(
                            Button::new("album", "Add to album")
                                .icon("folder-plus-bold")
                                .on_click(move |event, window, cx| {
                                    let entries = cards::albums(album.clone(), cx);
                                    overlay::menu(event.position(), entries, window, cx);
                                }),
                        )
                        .child(Button::new("star", "Favorite").icon("star-bold").on_click(
                            move |_, _, cx| {
                                store(cx).update(cx, |s, cx| s.set_favorite(&star, true, cx));
                            },
                        ))
                        .child(Button::new("tag", "Tag").icon("tag-bold").on_click(
                            move |_, window, cx| {
                                let ids = ids.clone();
                                let done = move |tag: String, _: &mut Window, cx: &mut App| {
                                    store(cx).update(cx, |s, cx| s.set_tag(&ids, &tag, true, cx));
                                };
                                overlay::ask("Add a tag", "", "Add", done, window, cx);
                            },
                        ))
                        .child(
                            Button::new("trash", "Trash")
                                .icon("trash-bold")
                                .danger()
                                .on_click(move |_, _, cx| {
                                    store(cx).update(cx, |s, cx| s.trash(trash.clone(), cx));
                                }),
                        )
                        .child(Button::icon_only("done", "x-bold", "Let go").on_click(
                            cx.listener(|page, _, _, cx| {
                                page.let_go(cx);
                            }),
                        )),
                ),
        )
    }
}

/// An icon for a game. The three known ones get their own.
pub fn game_symbol(game: &Game) -> &'static str {
    match game {
        Game::CounterStrike2 => "crosshair-fill",
        Game::RainbowSixSiege => "shield-fill",
        Game::Fortnite => "lightning-fill",
        Game::Other(name) if name == "Desktop" => "monitor-fill",
        Game::Other(_) => "game-controller-fill",
    }
}

impl Render for LibraryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = window.viewport_size();
        let size = (
            f32::from(view.width) - theme::RAIL,
            f32::from(view.height) - theme::TOP_BAR - TOOLS,
        );
        let content = if self.tab == Tab::Trash {
            self.trash(size, window, cx)
        } else if self.ids.is_empty() {
            let (title, text) = if store(cx).read(cx).matches.is_empty() {
                (
                    "No clips yet",
                    "Press your clip key in a game, or import video files.",
                )
            } else {
                ("Nothing found", "Try fewer filters or another word.")
            };
            div().size_full().child(nothing("film-strip", title, text))
        } else if self.list {
            self.lines(size, window, cx)
        } else {
            self.cards(size, window, cx)
        };
        let end = if self.tab == Tab::Trash || self.ids.is_empty() {
            0.
        } else if self.list {
            self.ids.len() as f32 * LINE + 68. - size.1
        } else {
            self.grid.height() + 68. - size.1
        };
        let page = cx.entity();
        let handle = (end > 1.).then(|| {
            bar(size.1, end, self.scroll.at(), move |at, cx| {
                page.update(cx, |page, cx| {
                    page.scroll.jump(at);
                    cx.notify();
                });
            })
        });
        div()
            .id("library")
            .key_context("Library")
            .track_focus(&self.focus)
            .size_full()
            .on_action(cx.listener(|p, _: &Up, window, cx| p.step(-1, true, window, cx)))
            .on_action(cx.listener(|p, _: &Down, window, cx| p.step(1, true, window, cx)))
            .on_action(cx.listener(|p, _: &Left, window, cx| p.step(-1, false, window, cx)))
            .on_action(cx.listener(|p, _: &Right, window, cx| p.step(1, false, window, cx)))
            .on_action(cx.listener(|p, _: &First, window, cx| p.choose(0, window, cx)))
            .on_action(cx.listener(|p, _: &Last, window, cx| {
                p.choose(p.ids.len().saturating_sub(1), window, cx)
            }))
            .on_action(cx.listener(|p, _: &EditClips, window, cx| {
                let ids = p.current();
                if !ids.is_empty() {
                    shell::edit_clips(&ids, window, cx);
                }
            }))
            .on_action(cx.listener(|p, _: &CopyClip, window, cx| {
                if let Some(id) = p.chosen {
                    exports::copy_clip(id, window, cx);
                }
            }))
            .on_action(cx.listener(|p, _: &Tick, _, cx| {
                if let Some(id) = p.chosen {
                    p.tick(id, false, cx);
                }
            }))
            .on_action(cx.listener(|p, _: &FarUp, window, cx| p.step(-3, true, window, cx)))
            .on_action(cx.listener(|p, _: &FarDown, window, cx| p.step(3, true, window, cx)))
            .on_action(cx.listener(|p, _: &Open, window, cx| {
                if let Some(id) = p.chosen {
                    shell::open_clip(id, p.ids.clone(), None, window, cx);
                }
            }))
            .on_action(cx.listener(|p, _: &Favorite, _, cx| {
                for id in p.current() {
                    store(cx).update(cx, |s, cx| s.toggle_favorite(id, cx));
                }
            }))
            .on_action(cx.listener(|p, _: &Trash, _, cx| {
                let ids = p.current();
                if !ids.is_empty() {
                    store(cx).update(cx, |s, cx| s.trash(ids, cx));
                }
            }))
            .on_action(cx.listener(|p, _: &TakeNone, _, cx| {
                p.let_go(cx);
            }))
            .on_action(cx.listener(|p, _: &TakeAll, _, cx| {
                p.ticked = Rc::new(p.ids.iter().copied().collect());
                cx.notify();
            }))
            .child(self.tools(cx).arrive(0, window, cx))
            .child(
                div()
                    .id("clips")
                    .absolute()
                    .left(px(theme::GUTTER - theme::BLEED))
                    .top(px(TOOLS))
                    .w(px(size.0 - theme::GUTTER + theme::BLEED))
                    .h(px(size.1))
                    .overflow_hidden()
                    .on_scroll(cx.listener(|page, event: &ScrollEvent, _, cx| {
                        let distance = f32::from(event.delta.pixel_delta(px(40.)).y);
                        page.scroll.by(-distance);
                        cx.notify();
                    }))
                    .child(content)
                    .children(handle),
            )
            .children(self.tray(window, cx))
            .on_drop(cx.listener(|_, paths: &ExternalPaths, _, cx| {
                exports::import(paths.paths().to_vec(), cx);
            }))
    }
}
