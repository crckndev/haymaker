//! A text field with one line or several.
//!
//! Adapted from GPUI's `input` example, which is Copyright Zed Industries, Inc. and licensed
//! under the Apache License 2.0.

use crate::theme;
use gpui::*;
use std::ops::Range;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    text_field,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        Paste,
        Cut,
        Copy,
        Leave,
        Enter,
        Up,
        Down,
        Done,
        BackspaceWord
    ]
);

const CONTEXT: &str = "TextField";

pub fn bind_keys(cx: &mut App) {
    let on = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, on),
        KeyBinding::new("ctrl-backspace", BackspaceWord, on),
        KeyBinding::new("delete", Delete, on),
        KeyBinding::new("left", Left, on),
        KeyBinding::new("right", Right, on),
        KeyBinding::new("shift-left", SelectLeft, on),
        KeyBinding::new("shift-right", SelectRight, on),
        KeyBinding::new("ctrl-a", SelectAll, on),
        KeyBinding::new("home", Home, on),
        KeyBinding::new("end", End, on),
        KeyBinding::new("ctrl-v", Paste, on),
        KeyBinding::new("ctrl-x", Cut, on),
        KeyBinding::new("ctrl-c", Copy, on),
        KeyBinding::new("escape", Leave, on),
        KeyBinding::new("enter", Enter, on),
        KeyBinding::new("up", Up, on),
        KeyBinding::new("down", Down, on),
    ]);
}

/// Sent whenever the text changes.
pub struct Changed;

pub struct TextField {
    focus: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    /// The lines as last drawn, with where each starts in the text and how far down it is.
    lines: Vec<(usize, Pixels, WrappedLine)>,
    bounds: Option<Bounds<Pixels>>,
    several: bool,
    selecting: bool,
    /// The caret is visible right after every change, and then blinks.
    changed: Instant,
    blink: Option<Task<()>>,
}

const BLINK: Duration = Duration::from_millis(530);
const LINE: Pixels = px(18.);

impl EventEmitter<Changed> for TextField {}

impl TextField {
    pub fn new(placeholder: &'static str, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true).tab_index(1),
            content: "".into(),
            placeholder: placeholder.into(),
            selected: 0..0,
            reversed: false,
            marked: None,
            lines: Vec::new(),
            bounds: None,
            several: false,
            selecting: false,
            changed: Instant::now(),
            blink: None,
        }
    }

    /// Lets the enter key start new lines.
    pub fn several(mut self) -> Self {
        self.several = true;
        self
    }

    pub fn select_everything(&mut self, cx: &mut Context<Self>) {
        self.reversed = false;
        self.selected = 0..self.content.len();
        cx.notify();
    }

    fn caret_visible(&self) -> bool {
        (self.changed.elapsed().as_millis() / BLINK.as_millis()).is_multiple_of(2)
    }

    /// Asks for one more frame when the caret should appear or disappear.
    fn keep_blinking(&mut self, cx: &mut Context<Self>) {
        let passed = self.changed.elapsed().as_millis() % BLINK.as_millis();
        let rest = BLINK - Duration::from_millis(passed as u64);
        let timer = cx
            .background_executor()
            .timer(rest + Duration::from_millis(2));
        self.blink = Some(cx.spawn(async move |field, cx| {
            timer.await;
            let _ = field.update(cx, |_, cx| cx.notify());
        }));
    }

    pub fn text(&self) -> SharedString {
        self.content.clone()
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.content = text.to_owned().into();
        self.selected = self.content.len()..self.content.len();
        self.marked = None;
        self.changed = Instant::now();
        cx.emit(Changed);
        cx.notify();
    }

    fn cursor(&self) -> usize {
        if self.reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.changed = Instant::now();
        self.selected = offset..offset;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = offset;
        } else {
            self.selected.end = offset;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        cx.notify();
    }

    fn before(&self, offset: usize) -> usize {
        let mut all = self.content.grapheme_indices(true).rev();
        all.find_map(|(at, _)| (at < offset).then_some(at))
            .unwrap_or(0)
    }

    fn after(&self, offset: usize) -> usize {
        let mut all = self.content.grapheme_indices(true);
        all.find_map(|(at, _)| (at > offset).then_some(at))
            .unwrap_or(self.content.len())
    }

    fn at(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.bounds.filter(|_| !self.content.is_empty()) else {
            return 0;
        };
        let y = position.y - bounds.top();
        let line = self.lines.iter().rev().find(|line| line.1 <= y);
        let Some((start, top, line)) = line.or(self.lines.first()) else {
            return 0;
        };
        let spot = point(position.x - bounds.left(), (y - *top).max(px(0.)));
        match line.closest_index_for_position(spot, LINE) {
            Ok(index) | Err(index) => start + index.min(line.len()),
        }
    }

    /// Where the caret goes for a place in the text, from the top left of the field.
    fn spot(&self, index: usize) -> Point<Pixels> {
        let line = self.lines.iter().rev().find(|line| line.0 <= index);
        line.and_then(|(start, top, line)| {
            let spot = line.position_for_index((index - start).min(line.len()), LINE)?;
            Some(point(spot.x, spot.y + *top))
        })
        .unwrap_or_default()
    }

    fn move_line(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(bounds) = self.bounds else {
            return;
        };
        let by = if down { LINE * 1.5 } else { LINE * -0.5 };
        let target = bounds.origin + self.spot(self.cursor()) + point(px(0.), by);
        let to = if target.y < bounds.top() {
            0
        } else {
            self.at(target)
        };
        self.move_to(to, cx);
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.several {
            self.replace_text_in_range(
                None, "
", window, cx,
            );
        } else {
            window.dispatch_action(Box::new(Done), cx);
        }
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.move_line(false, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        if self.several {
            self.move_line(true, cx);
        } else {
            window.dispatch_action(Box::new(Done), cx);
        }
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() {
            self.before(self.cursor())
        } else {
            self.selected.start
        };
        self.move_to(to, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() {
            self.after(self.cursor())
        } else {
            self.selected.end
        };
        self.move_to(to, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.before(self.cursor()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.after(self.cursor()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.reversed = false;
        self.selected = 0..self.content.len();
        cx.notify();
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.before(self.cursor()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn backspace_word(&mut self, _: &BackspaceWord, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            let before = self.content[..self.cursor()].trim_end();
            let start = before
                .rfind(char::is_whitespace)
                .map_or(0, |space| space + 1);
            self.select_to(start, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.after(self.cursor()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &self.cleaned(&text), window, cx);
        }
    }

    fn cleaned(&self, text: &str) -> String {
        let text = text.replace('\r', "");
        if self.several {
            text
        } else {
            text.replace('\n', " ")
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected.clone()].to_owned(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, window, cx);
        self.replace_text_in_range(None, "", window, cx);
    }

    /// The first press clears the text, the second one leaves the field.
    fn leave(&mut self, _: &Leave, _: &mut Window, cx: &mut Context<Self>) {
        if self.content.is_empty() || self.several || self.placeholder.is_empty() {
            cx.propagate();
        } else {
            self.set_text("", cx);
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Whatever is around the field must not take the keyboard back.
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        self.selecting = true;
        let at = self.at(event.position);
        if event.modifiers.shift {
            self.select_to(at, cx)
        } else {
            self.move_to(at, cx)
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.select_to(self.at(event.position), cx);
        }
    }

    fn byte_at(&self, offset: usize) -> usize {
        let (mut bytes, mut units) = (0, 0);
        for c in self.content.chars() {
            if units >= offset {
                break;
            }
            units += c.len_utf16();
            bytes += c.len_utf8();
        }
        bytes
    }

    fn unit_at(&self, offset: usize) -> usize {
        self.content[..offset].encode_utf16().count()
    }

    fn bytes_of(&self, range: &Range<usize>) -> Range<usize> {
        self.byte_at(range.start)..self.byte_at(range.end)
    }

    fn units_of(&self, range: &Range<usize>) -> Range<usize> {
        self.unit_at(range.start)..self.unit_at(range.end)
    }
}

/// What Windows needs for typing with input methods, such as Japanese or emoji.
impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.bytes_of(&range);
        *actual = Some(self.units_of(&range));
        Some(self.content[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.units_of(&self.selected),
            reversed: self.reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.units_of(range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|r| self.bytes_of(&r));
        let range = range
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        self.content =
            (self.content[..range.start].to_owned() + text + &self.content[range.end..]).into();
        let cursor = range.start + text.len();
        self.selected = cursor..cursor;
        self.reversed = false;
        self.marked = None;
        self.changed = Instant::now();
        cx.emit(Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|r| self.bytes_of(&r));
        let range = range
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        self.content =
            (self.content[..range.start].to_owned() + text + &self.content[range.end..]).into();
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        let inside = selected.map(|r| self.bytes_of(&r));
        self.selected = inside.map_or(range.start + text.len()..range.start + text.len(), |r| {
            r.start + range.start..r.end + range.start
        });
        self.changed = Instant::now();
        cx.emit(Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.bytes_of(&range);
        let (from, to) = (self.spot(range.start), self.spot(range.end));
        Some(Bounds::from_corners(
            bounds.origin + from,
            bounds.origin + to + point(px(0.), LINE),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.unit_at(self.at(point)))
    }
}

/// Selection and caret, painted below the text.
struct Drawn {
    marks: Vec<PaintQuad>,
}

struct TextLines(Entity<TextField>);

impl TextLines {
    /// Shapes the text for a width. One line never wraps.
    fn shape(
        &self,
        width: Option<Pixels>,
        window: &mut Window,
        cx: &App,
    ) -> Vec<(usize, Pixels, WrappedLine)> {
        let field = self.0.read(cx);
        let style = window.text_style();
        let (text, color) = if field.content.is_empty() {
            (field.placeholder.clone(), theme::text_faint())
        } else {
            (field.content.clone(), style.color)
        };
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let underline = Some(UnderlineStyle {
            color: Some(color),
            thickness: px(1.),
            wavy: false,
        });
        let runs = match &field.marked {
            Some(marked) => vec![
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.len(),
                    underline,
                    ..run.clone()
                },
                TextRun {
                    len: text.len() - marked.end,
                    ..run
                },
            ],
            None => vec![run],
        };
        let size = style.font_size.to_pixels(window.rem_size());
        let width = width.filter(|_| field.several);
        let shaped = window
            .text_system()
            .shape_text(text, size, &runs, width, None);
        let (mut start, mut top) = (0, px(0.));
        let place = |line: WrappedLine| {
            let placed = (start, top, line);
            start += placed.2.len() + 1;
            top += placed.2.size(LINE).height;
            placed
        };
        shaped.into_iter().flatten().map(place).collect()
    }
}

impl Element for TextLines {
    type RequestLayoutState = ();
    type PrepaintState = Drawn;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        if !self.0.read(cx).several {
            style.size.height = LINE.into();
            return (window.request_layout(style, [], cx), ());
        }
        let this = Self(self.0.clone());
        let measure = move |known: Size<Option<Pixels>>,
                            space: Size<AvailableSpace>,
                            window: &mut Window,
                            cx: &mut App| {
            let width = known.width.or(match space.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let lines = this.shape(width, window, cx);
            let height = lines.last().map_or(LINE, |l| l.1 + l.2.size(LINE).height);
            size(width.unwrap_or(px(0.)), height.max(LINE * 3.))
        };
        (window.request_measured_layout(style, measure), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Drawn {
        let lines = self.shape(Some(bounds.size.width), window, cx);
        let marks = self.0.update(cx, |field, _| {
            field.lines = lines;
            field.bounds = Some(bounds);
            let origin = bounds.origin;
            if field.selected.is_empty() {
                let caret = field.focus.is_focused(window) && field.caret_visible();
                let spot = origin + field.spot(field.cursor()) + point(px(0.), px(1.));
                let caret =
                    caret.then(|| fill(Bounds::new(spot, size(px(1.), px(16.))), theme::text()));
                return caret.into_iter().collect();
            }
            let (from, to) = (
                field.spot(field.selected.start),
                field.spot(field.selected.end),
            );
            let mut marks = Vec::new();
            let mut y = from.y;
            while y <= to.y {
                let left = if y == from.y { from.x } else { px(0.) };
                let right = if y == to.y { to.x } else { bounds.size.width };
                let area = Bounds::from_corners(point(left, y), point(right, y + LINE));
                marks.push(fill(area + origin, rgba(0xffffff2e)));
                y += LINE;
            }
            marks
        });
        Drawn { marks }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        drawn: &mut Drawn,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.0.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        for mark in drawn.marks.drain(..) {
            window.paint_quad(mark);
        }
        self.0.update(cx, |field, cx| {
            for (_, top, line) in &field.lines {
                let origin = bounds.origin + point(px(0.), *top);
                let _ = line.paint(origin, LINE, TextAlign::Left, None, window, cx);
            }
        });
    }
}

/// A field in a visible box, for dialogs and forms.
pub fn boxed(field: Entity<TextField>) -> Div {
    div()
        .w_full()
        .min_h(px(36.))
        .px(px(11.))
        .py(px(8.))
        .flex()
        .items_center()
        .rounded(theme::CONTROL_CORNER)
        .bg(theme::back())
        .border_1()
        .border_color(theme::line_strong())
        .child(field)
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus.is_focused(window) {
            self.keep_blinking(cx);
        } else {
            (self.blink, self.changed) = (None, Instant::now());
        }
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .flex_1()
            .overflow_hidden()
            .line_height(LINE)
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::backspace_word))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::leave))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|field, _, _, _| field.selecting = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|field, _, _, _| field.selecting = false),
            )
            .on_mouse_move(cx.listener(Self::mouse_move))
            .child(TextLines(cx.entity()))
    }
}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
