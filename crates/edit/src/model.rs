//! What an edit is made of. The editor changes it, the renderer draws it, and it is saved as
//! JSON.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Microseconds.
pub type Time = i64;
pub const SECOND: Time = 1_000_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub version: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub background: Background,
    /// The first track is drawn on top of the ones after it.
    pub tracks: Vec<Track>,
    /// Points marked on the ruler.
    pub markers: Vec<Time>,
    pub master: Master,
    /// The next free id for tracks, items and groups.
    pub next: u64,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            version: 1,
            name: "Untitled edit".into(),
            width: 1920,
            height: 1080,
            fps: 60,
            background: Background::Color(Color::BLACK),
            tracks: Vec::new(),
            markers: Vec::new(),
            master: Master::default(),
            next: 1,
        }
    }
}

impl Project {
    /// When the last item ends.
    pub fn length(&self) -> Time {
        let items = self.tracks.iter().flat_map(|t| &t.items);
        items.map(Item::end).max().unwrap_or(0)
    }

    pub fn new_id(&mut self) -> u64 {
        self.next += 1;
        self.next - 1
    }

    pub fn item(&self, id: u64) -> Option<&Item> {
        self.tracks
            .iter()
            .flat_map(|t| &t.items)
            .find(|i| i.id == id)
    }

    pub fn item_mut(&mut self, id: u64) -> Option<&mut Item> {
        let mut items = self.tracks.iter_mut().flat_map(|t| &mut t.items);
        items.find(|i| i.id == id)
    }

    /// The length of one picture.
    pub fn frame(&self) -> Time {
        SECOND / Time::from(self.fps.max(1))
    }
}

/// What shows where nothing covers the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Background {
    Color(Color),
    /// The lowest visible video, enlarged to cover the canvas and blurred by this much (0 to 1).
    Blur(f32),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    pub id: u64,
    pub name: String,
    pub hidden: bool,
    pub muted: bool,
    pub locked: bool,
    /// Sorted by start. Items on one track never overlap.
    pub items: Vec<Item>,
}

/// One block on the timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: u64,
    pub start: Time,
    pub length: Time,
    pub content: Content,
    pub place: Place,
    pub look: Look,
    /// Applied one after the other, to this item only.
    pub effects: Vec<Effect>,
    pub blend: Blend,
    pub enter: Option<Motion>,
    pub leave: Option<Motion>,
    /// Repeats all the time. Its length is the length of one round.
    pub always: Option<Motion>,
    /// How this item takes over from the one that ends where it starts. Half of it plays before
    /// the cut and half after. Sources continue past their edges, or stand still when there is
    /// nothing more.
    pub transition: Option<Transition>,
    pub sound: Sound,
    /// Items with the same number are selected and moved together.
    pub group: Option<u64>,
}

impl Default for Item {
    fn default() -> Self {
        Self {
            id: 0,
            start: 0,
            length: 5 * SECOND,
            content: Content::Effect(Effect::default()),
            place: Place::default(),
            look: Look::default(),
            effects: Vec::new(),
            blend: Blend::Normal,
            enter: None,
            leave: None,
            always: None,
            transition: None,
            sound: Sound::default(),
            group: None,
        }
    }
}

impl Item {
    pub fn end(&self) -> Time {
        self.start + self.length
    }

    pub fn contains(&self, time: Time) -> bool {
        (self.start..self.end()).contains(&time)
    }

    pub fn is_visual(&self) -> bool {
        !matches!(self.content, Content::Sound(_))
    }

    /// Whether it can be heard at all.
    pub fn has_sound(&self) -> bool {
        match &self.content {
            Content::Sound(_) => true,
            Content::Video(video) => !video.freeze && !video.streams.is_empty(),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Content {
    Video(Video),
    Image(Picture),
    Text(Text),
    Shape(Shape),
    /// Changes a part of everything below it.
    Area(Area),
    Sound(SoundClip),
    /// Changes everything below it while it lasts.
    Effect(Effect),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Video {
    /// What people call it, for example "Ace".
    pub name: String,
    pub file: PathBuf,
    pub size: (u32, u32),
    /// Length of the whole file.
    pub full: Time,
    /// Where in the file the item starts, and how much of the file it covers.
    pub from: Time,
    pub span: Time,
    pub speed: Speed,
    pub reverse: bool,
    /// Only the picture at `from`, for as long as the item lasts. Silent.
    pub freeze: bool,
    /// Keep voices at their normal pitch when the speed changes.
    pub keep_pitch: bool,
    /// The file's sound tracks that are used.
    pub streams: Vec<Stream>,
    /// Things that happened, in file time.
    pub marks: Vec<Mark>,
}

impl Video {
    /// The file time shown `time` after the item's start. Goes on past both ends of the item,
    /// which transitions need, but never past the file.
    pub fn file_time(&self, time: Time) -> Time {
        if self.freeze {
            return self.from;
        }
        let inside = self.speed.covered(time, self.span);
        let at = if self.reverse {
            self.from + self.span - inside
        } else {
            self.from + inside
        };
        at.clamp(0, (self.full - 1).max(0))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stream {
    /// Position among the file's sound tracks.
    pub index: u32,
    pub name: String,
    pub role: Role,
    pub volume: f32,
    pub muted: bool,
}

impl Default for Stream {
    fn default() -> Self {
        Self {
            index: 0,
            name: String::new(),
            role: Role::Game,
            volume: 1.,
            muted: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub at: Time,
    pub label: String,
}

/// How fast a file plays: evenly, or following a curve.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Speed {
    pub factor: f32,
    /// Places in the covered part of the file (0 to 1) and the speed there, multiplied with
    /// `factor`. Straight lines connect them. Empty means an even speed.
    pub curve: Vec<(f32, f32)>,
}

impl Default for Speed {
    fn default() -> Self {
        Self {
            factor: 1.,
            curve: Vec::new(),
        }
    }
}

impl Speed {
    pub const SLOWEST: f32 = 0.1;
    pub const FASTEST: f32 = 10.;
    /// The curve is followed in this many even steps.
    const STEPS: usize = 128;

    pub fn even(factor: f32) -> Self {
        Self {
            factor,
            curve: Vec::new(),
        }
    }

    fn limited(factor: f32) -> f64 {
        f64::from(factor.clamp(Self::SLOWEST, Self::FASTEST))
    }

    /// Speed at a place in the covered part of the file, from 0 to 1.
    pub fn at(&self, place: f32) -> f64 {
        let Some(first) = self.curve.first() else {
            return Self::limited(self.factor);
        };
        let mut before = *first;
        for &point in &self.curve {
            if point.0 >= place {
                let gap = point.0 - before.0;
                let part = if gap > 0. {
                    (place - before.0) / gap
                } else {
                    1.
                };
                let speed = before.1 + (point.1 - before.1) * part.clamp(0., 1.);
                return Self::limited(self.factor * speed);
            }
            before = point;
        }
        Self::limited(self.factor * before.1)
    }

    /// How long a stretch of the file lasts on the timeline.
    pub fn length(&self, span: Time) -> Time {
        if self.curve.is_empty() {
            return (span as f64 / Self::limited(self.factor)).round() as Time;
        }
        let step = span as f64 / Self::STEPS as f64;
        let middle = |n: usize| (n as f32 + 0.5) / Self::STEPS as f32;
        (0..Self::STEPS)
            .map(|n| step / self.at(middle(n)))
            .sum::<f64>()
            .round() as Time
    }

    /// How much of the file has played after `time` on the timeline.
    pub fn covered(&self, time: Time, span: Time) -> Time {
        if self.curve.is_empty() || span <= 0 {
            return (time as f64 * Self::limited(self.factor)).round() as Time;
        }
        if time < 0 {
            return (time as f64 * self.at(0.)).round() as Time;
        }
        let step = span as f64 / Self::STEPS as f64;
        let mut left = time as f64;
        for n in 0..Self::STEPS {
            let speed = self.at((n as f32 + 0.5) / Self::STEPS as f32);
            if left < step / speed {
                return (n as f64 * step + left * speed).round() as Time;
            }
            left -= step / speed;
        }
        span + (left * self.at(1.)).round() as Time
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Picture {
    pub name: String,
    pub file: PathBuf,
    pub size: (u32, u32),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Text {
    pub text: String,
    /// When each word is spoken, from the start of the item, for captions.
    pub words: Vec<Word>,
    pub style: TextStyle,
}

impl Default for Text {
    fn default() -> Self {
        Self {
            text: "Text".into(),
            words: Vec::new(),
            style: TextStyle::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub from: Time,
    pub to: Time,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub font: String,
    /// 100 to 900.
    pub weight: u16,
    pub italic: bool,
    pub caps: bool,
    /// Height of the letters as a part of the canvas height.
    pub size: f32,
    pub fill: Fill,
    pub outline: Option<Outline>,
    pub shadow: Option<Shadow>,
    pub glow: Option<Glow>,
    pub plate: Option<Plate>,
    pub align: Align,
    /// Extra space between letters, in letter heights.
    pub spacing: f32,
    /// Distance between lines, in letter heights.
    pub line: f32,
    /// Lines break at this part of the canvas width.
    pub width: f32,
    /// How the word that is being spoken stands out.
    pub spoken: Option<Spoken>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font: "Segoe UI".into(),
            weight: 700,
            italic: false,
            caps: false,
            size: 0.09,
            fill: Fill::Color(Color::WHITE),
            outline: None,
            shadow: Some(Shadow::default()),
            glow: None,
            plate: None,
            align: Align::Center,
            spacing: 0.,
            line: 1.15,
            width: 0.86,
            spoken: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Fill {
    Color(Color),
    /// From the first to the second color, along an angle in degrees. 90 goes downwards.
    Gradient(Color, Color, f32),
}

/// Sizes are in letter heights.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Outline {
    pub color: Color,
    pub width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shadow {
    pub color: Color,
    pub blur: f32,
    pub x: f32,
    pub y: f32,
}

impl Default for Shadow {
    fn default() -> Self {
        Self {
            color: Color::rgba(0, 0, 0, 160),
            blur: 0.12,
            x: 0.,
            y: 0.05,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Glow {
    pub color: Color,
    pub size: f32,
}

/// A filled box behind the text.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plate {
    pub color: Color,
    pub padding: f32,
    pub corner: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spoken {
    pub color: Color,
    /// A box behind only this word.
    pub plate: Option<Color>,
    /// Size of the word while it is spoken, 1 is normal.
    pub grow: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

/// A sticker or a simple shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shape {
    pub kind: ShapeKind,
    pub fill: Option<Fill>,
    pub outline: Option<Outline>,
    pub shadow: Option<Shadow>,
    pub glow: Option<Glow>,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            kind: ShapeKind::Rectangle,
            fill: Some(Fill::Color(Color::WHITE)),
            outline: None,
            shadow: None,
            glow: None,
        }
    }
}

/// `Place::scale` 1 makes a shape a quarter of the canvas height tall.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ShapeKind {
    Rectangle,
    Rounded,
    Ellipse,
    Ring,
    Line,
    Arrow,
    /// One of the solid pictures in the `icons` crate, by name.
    Icon(String),
}

/// `Place::scale` 1 makes an area a third of the canvas height tall.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Area {
    pub kind: AreaKind,
    /// How strong, from 0 to 1.
    pub amount: f32,
    pub round: bool,
    /// Width divided by height.
    pub aspect: f32,
}

impl Default for Area {
    fn default() -> Self {
        Self {
            kind: AreaKind::Blur,
            amount: 0.6,
            round: false,
            aspect: 16. / 9.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AreaKind {
    Blur,
    Pixelate,
    /// Darkens everything outside of the area.
    Spotlight,
    /// Shows the middle of the area larger.
    Magnify,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundClip {
    pub source: SoundSource,
    pub name: String,
    pub full: Time,
    pub from: Time,
    pub span: Time,
    pub speed: Speed,
    pub keep_pitch: bool,
    pub role: Role,
    /// Beats of a song, in file time.
    pub beats: Vec<Time>,
}

impl Default for SoundClip {
    fn default() -> Self {
        Self {
            source: SoundSource::Effect(String::new()),
            name: String::new(),
            full: 0,
            from: 0,
            span: 0,
            speed: Speed::default(),
            keep_pitch: true,
            role: Role::Music,
            beats: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SoundSource {
    /// A file, and the position among its sound tracks.
    File(PathBuf, u32),
    /// One of the built-in sounds, by name.
    Effect(String),
}

/// What a sound is, so that music can make way for voices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    #[default]
    Game,
    Voice,
    Mic,
    Music,
    Effect,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    /// 1 is unchanged, 2 is twice as loud.
    pub volume: Value,
    pub fade_in: Time,
    pub fade_out: Time,
    pub muted: bool,
    /// Turns down steady noise between words.
    pub clean: bool,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            volume: Value::fixed(1.),
            fade_in: 0,
            fade_out: 0,
            muted: false,
            clean: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Master {
    pub volume: f32,
    /// How far music goes down while someone talks, from 0 to 1.
    pub duck: f32,
}

impl Default for Master {
    fn default() -> Self {
        Self {
            volume: 1.,
            duck: 0.,
        }
    }
}

/// A number that can change over time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Value {
    /// Used while there are no keys.
    pub base: f32,
    /// Sorted by time, which counts from the item's start.
    pub keys: Vec<Key>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub at: Time,
    pub value: f32,
    /// How the value moves from here to the next key.
    pub ease: Ease,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ease {
    Linear,
    In,
    Out,
    #[default]
    Smooth,
    /// Goes a little too far and comes back.
    Over,
    /// Stays until the next key.
    Hold,
}

impl Ease {
    pub const ALL: [Self; 6] = [
        Self::Smooth,
        Self::Linear,
        Self::In,
        Self::Out,
        Self::Over,
        Self::Hold,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::In => "Speed up",
            Self::Out => "Slow down",
            Self::Smooth => "Smooth",
            Self::Over => "Overshoot",
            Self::Hold => "Hold",
        }
    }

    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0., 1.);
        match self {
            Self::Linear => t,
            Self::In => t * t * t,
            Self::Out => 1. - (1. - t).powi(3),
            Self::Smooth => t * t * (3. - 2. * t),
            Self::Over => {
                let back = t - 1.;
                1. + 2.7 * back.powi(3) + 1.7 * back * back
            }
            Self::Hold => 0.,
        }
    }
}

impl Value {
    pub fn fixed(base: f32) -> Self {
        Self {
            base,
            keys: Vec::new(),
        }
    }

    pub fn at(&self, time: Time) -> f32 {
        let next = self.keys.partition_point(|key| key.at <= time);
        let Some(after) = self.keys.get(next) else {
            return self.keys.last().map_or(self.base, |key| key.value);
        };
        let Some(before) = next.checked_sub(1).map(|n| self.keys[n]) else {
            return after.value;
        };
        let part = (time - before.at) as f32 / (after.at - before.at).max(1) as f32;
        before.value + (after.value - before.value) * before.ease.apply(part)
    }

    pub fn is_animated(&self) -> bool {
        !self.keys.is_empty()
    }

    /// Changes the value at a time: the key there, a new key when there are others, or the
    /// value for good when there are none.
    pub fn set(&mut self, time: Time, value: f32) {
        if self.keys.is_empty() {
            self.base = value;
        } else {
            self.set_key(time, value);
        }
    }

    pub fn set_key(&mut self, time: Time, value: f32) {
        match self.keys.binary_search_by_key(&time, |key| key.at) {
            Ok(index) => self.keys[index].value = value,
            Err(index) => {
                let ease = Ease::default();
                let at = time;
                self.keys.insert(index, Key { at, value, ease });
            }
        }
    }

    /// Removes the key nearest to a time, if one is within `reach`.
    pub fn remove_key(&mut self, time: Time, reach: Time) -> bool {
        let near = |key: &Key| (key.at - time).abs();
        let found = (0..self.keys.len()).min_by_key(|&n| near(&self.keys[n]));
        let Some(index) = found.filter(|&n| near(&self.keys[n]) <= reach) else {
            return false;
        };
        let removed = self.keys.remove(index);
        if self.keys.is_empty() {
            self.base = removed.value;
        }
        true
    }
}

/// Where a visible item is on the canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// Middle of the item, from the middle of the canvas, in canvas widths and heights.
    pub x: Value,
    pub y: Value,
    /// 1 is the size that `fit` gives a video or image. Text, shapes and areas have sizes of
    /// their own.
    pub scale: Value,
    /// Degrees, clockwise.
    pub rotation: Value,
    pub opacity: Value,
    pub fit: Fit,
    pub crop: Crop,
    pub flip_x: bool,
    pub flip_y: bool,
    /// Stretches the width without the height.
    pub stretch: f32,
    /// Rounds the corners, from 0 to 1.
    pub corner: f32,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            x: Value::fixed(0.),
            y: Value::fixed(0.),
            scale: Value::fixed(1.),
            rotation: Value::fixed(0.),
            opacity: Value::fixed(1.),
            fit: Fit::Inside,
            crop: Crop::default(),
            flip_x: false,
            flip_y: false,
            stretch: 1.,
            corner: 0.,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fit {
    /// All of it is visible.
    #[default]
    Inside,
    /// It covers the whole canvas.
    Cover,
}

/// Parts cut off at each side, from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Crop {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Blend {
    #[default]
    Normal,
    Add,
    Screen,
    Multiply,
    Overlay,
    Lighten,
    Darken,
    Difference,
}

impl Blend {
    pub const ALL: [Self; 8] = [
        Self::Normal,
        Self::Add,
        Self::Screen,
        Self::Multiply,
        Self::Overlay,
        Self::Lighten,
        Self::Darken,
        Self::Difference,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Add => "Add",
            Self::Screen => "Screen",
            Self::Multiply => "Multiply",
            Self::Overlay => "Overlay",
            Self::Lighten => "Lighten",
            Self::Darken => "Darken",
            Self::Difference => "Difference",
        }
    }
}

/// Color changes. Everything goes from -1 to 1, and 0 changes nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub temperature: f32,
    pub tint: f32,
    /// Lifts black towards gray.
    pub fade: f32,
    pub sharpness: f32,
    pub filter: Option<Filter>,
    /// How much of the filter is used, from 0 to 1.
    pub filter_amount: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Filter {
    Vivid,
    Crisp,
    Cinema,
    Gold,
    Desert,
    Arctic,
    Neon,
    Night,
    Faded,
    Film,
    Toxic,
    Sunset,
    Noir,
    Mono,
    Duotone,
    Bleach,
}

impl Filter {
    pub const ALL: [Self; 16] = [
        Self::Vivid,
        Self::Crisp,
        Self::Cinema,
        Self::Gold,
        Self::Desert,
        Self::Arctic,
        Self::Neon,
        Self::Night,
        Self::Faded,
        Self::Film,
        Self::Toxic,
        Self::Sunset,
        Self::Noir,
        Self::Mono,
        Self::Duotone,
        Self::Bleach,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Vivid => "Vivid",
            Self::Crisp => "Crisp",
            Self::Cinema => "Cinema",
            Self::Gold => "Gold",
            Self::Desert => "Desert",
            Self::Arctic => "Arctic",
            Self::Neon => "Neon",
            Self::Night => "Night",
            Self::Faded => "Faded",
            Self::Film => "Film",
            Self::Toxic => "Toxic",
            Self::Sunset => "Sunset",
            Self::Noir => "Noir",
            Self::Mono => "Mono",
            Self::Duotone => "Duotone",
            Self::Bleach => "Bleach",
        }
    }
}

/// One effect with its settings. What `amount`, `rate`, `x`, `y` and `color` mean depends on the
/// kind, and `EffectKind::settings` says which of them it uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effect {
    pub kind: EffectKind,
    pub on: bool,
    /// How strong, from 0 to 1.
    pub amount: Value,
    /// How fast, 1 is normal.
    pub rate: f32,
    /// The point it is about, from the middle, in canvas widths and heights.
    pub x: f32,
    pub y: f32,
    pub color: Color,
}

impl Default for Effect {
    fn default() -> Self {
        Self::new(EffectKind::Zoom)
    }
}

impl Effect {
    pub fn new(kind: EffectKind) -> Self {
        let color = match kind {
            EffectKind::ChromaKey => Color::rgba(0, 255, 0, 255),
            EffectKind::OneColor => Color::hex(0xe0_9a_4a),
            EffectKind::Flash => Color::WHITE,
            _ => Color::BLACK,
        };
        Self {
            kind,
            on: true,
            amount: Value::fixed(0.5),
            rate: 1.,
            x: 0.,
            y: 0.,
            color,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EffectKind {
    /// Quickly moves in on the point, stays, and moves back at the end.
    Zoom,
    /// Slowly moves in on the point the whole time.
    SlowZoom,
    /// Short pushes towards the point, once per second at rate 1.
    Pulse,
    Shake,
    Spin,
    Flash,
    Strobe,
    ColorSplit,
    Glitch,
    Tape,
    Scanlines,
    Grain,
    Vignette,
    Bars,
    Blur,
    ZoomBlur,
    Glow,
    Sharpen,
    Pixelate,
    Posterize,
    Invert,
    Mirror,
    Kaleidoscope,
    Fisheye,
    Wave,
    Edges,
    /// Leaves only one color, `color`, and turns the rest gray.
    OneColor,
    /// Makes one color, `color`, transparent. Only on items.
    ChromaKey,
}

/// Which settings an effect uses besides how strong it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EffectSettings {
    pub rate: bool,
    pub point: bool,
    pub color: bool,
}

impl EffectKind {
    pub const ALL: [Self; 28] = [
        Self::Zoom,
        Self::SlowZoom,
        Self::Pulse,
        Self::Shake,
        Self::Spin,
        Self::Flash,
        Self::Strobe,
        Self::ColorSplit,
        Self::Glitch,
        Self::Tape,
        Self::Scanlines,
        Self::Grain,
        Self::Vignette,
        Self::Bars,
        Self::Blur,
        Self::ZoomBlur,
        Self::Glow,
        Self::Sharpen,
        Self::Pixelate,
        Self::Posterize,
        Self::Invert,
        Self::Mirror,
        Self::Kaleidoscope,
        Self::Fisheye,
        Self::Wave,
        Self::Edges,
        Self::OneColor,
        Self::ChromaKey,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Zoom => "Zoom",
            Self::SlowZoom => "Slow zoom",
            Self::Pulse => "Pulse",
            Self::Shake => "Shake",
            Self::Spin => "Spin",
            Self::Flash => "Flash",
            Self::Strobe => "Strobe",
            Self::ColorSplit => "Color split",
            Self::Glitch => "Glitch",
            Self::Tape => "Tape",
            Self::Scanlines => "Scanlines",
            Self::Grain => "Film grain",
            Self::Vignette => "Vignette",
            Self::Bars => "Cinema bars",
            Self::Blur => "Blur",
            Self::ZoomBlur => "Zoom blur",
            Self::Glow => "Glow",
            Self::Sharpen => "Sharpen",
            Self::Pixelate => "Pixelate",
            Self::Posterize => "Posterize",
            Self::Invert => "Invert",
            Self::Mirror => "Mirror",
            Self::Kaleidoscope => "Kaleidoscope",
            Self::Fisheye => "Fisheye",
            Self::Wave => "Wave",
            Self::Edges => "Neon edges",
            Self::OneColor => "One color",
            Self::ChromaKey => "Chroma key",
        }
    }

    pub fn group(self) -> &'static str {
        match self {
            Self::Zoom | Self::SlowZoom | Self::Pulse | Self::Shake | Self::Spin => "Movement",
            Self::Flash | Self::Strobe | Self::Glow | Self::Vignette | Self::Bars => "Light",
            Self::ColorSplit | Self::Glitch | Self::Tape | Self::Scanlines | Self::Grain => "Retro",
            Self::Blur | Self::ZoomBlur | Self::Sharpen | Self::Pixelate => "Focus",
            Self::Mirror | Self::Kaleidoscope | Self::Fisheye | Self::Wave => "Shape",
            Self::Posterize | Self::Invert | Self::Edges | Self::OneColor | Self::ChromaKey => {
                "Color"
            }
        }
    }

    pub fn settings(self) -> EffectSettings {
        EffectSettings {
            rate: matches!(
                self,
                Self::Pulse
                    | Self::Shake
                    | Self::Spin
                    | Self::Strobe
                    | Self::Glitch
                    | Self::Tape
                    | Self::Grain
                    | Self::Wave
            ),
            point: matches!(
                self,
                Self::Zoom
                    | Self::SlowZoom
                    | Self::Pulse
                    | Self::ZoomBlur
                    | Self::Vignette
                    | Self::Fisheye
                    | Self::Kaleidoscope
            ),
            color: matches!(
                self,
                Self::Flash | Self::OneColor | Self::ChromaKey | Self::Bars
            ),
        }
    }
}

/// How an item appears, disappears, or keeps moving.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    pub kind: MotionKind,
    pub length: Time,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MotionKind {
    // For appearing and disappearing.
    Fade,
    Pop,
    Zoom,
    Drop,
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    Spin,
    Blur,
    Stretch,
    /// One letter after the other. Other items use `Fade` instead.
    Type,
    /// One word after the other. Other items use `Fade` instead.
    Words,
    // For all the time.
    Beat,
    Float,
    Wiggle,
    Swing,
    Blink,
    Turn,
}

impl MotionKind {
    pub const ENTER: [Self; 13] = [
        Self::Fade,
        Self::Pop,
        Self::Zoom,
        Self::Drop,
        Self::SlideLeft,
        Self::SlideRight,
        Self::SlideUp,
        Self::SlideDown,
        Self::Spin,
        Self::Blur,
        Self::Stretch,
        Self::Type,
        Self::Words,
    ];
    pub const ALWAYS: [Self; 6] = [
        Self::Beat,
        Self::Float,
        Self::Wiggle,
        Self::Swing,
        Self::Blink,
        Self::Turn,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Fade => "Fade",
            Self::Pop => "Pop",
            Self::Zoom => "Zoom",
            Self::Drop => "Drop",
            Self::SlideLeft => "Slide left",
            Self::SlideRight => "Slide right",
            Self::SlideUp => "Slide up",
            Self::SlideDown => "Slide down",
            Self::Spin => "Spin",
            Self::Blur => "Blur",
            Self::Stretch => "Stretch",
            Self::Type => "Typewriter",
            Self::Words => "Word by word",
            Self::Beat => "Heartbeat",
            Self::Float => "Float",
            Self::Wiggle => "Wiggle",
            Self::Swing => "Swing",
            Self::Blink => "Blink",
            Self::Turn => "Turn",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransitionKind,
    pub length: Time,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TransitionKind {
    Dissolve,
    ToBlack,
    ToWhite,
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    PushLeft,
    PushRight,
    WhipLeft,
    WhipRight,
    ZoomIn,
    ZoomOut,
    Spin,
    Blur,
    Glitch,
    Circle,
    Diamond,
    Blinds,
    Pixelate,
    Burn,
}

impl TransitionKind {
    pub const ALL: [Self; 21] = [
        Self::Dissolve,
        Self::ToBlack,
        Self::ToWhite,
        Self::SlideLeft,
        Self::SlideRight,
        Self::SlideUp,
        Self::SlideDown,
        Self::PushLeft,
        Self::PushRight,
        Self::WhipLeft,
        Self::WhipRight,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::Spin,
        Self::Blur,
        Self::Glitch,
        Self::Circle,
        Self::Diamond,
        Self::Blinds,
        Self::Pixelate,
        Self::Burn,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Dissolve => "Dissolve",
            Self::ToBlack => "Dip to black",
            Self::ToWhite => "Dip to white",
            Self::SlideLeft => "Slide left",
            Self::SlideRight => "Slide right",
            Self::SlideUp => "Slide up",
            Self::SlideDown => "Slide down",
            Self::PushLeft => "Push left",
            Self::PushRight => "Push right",
            Self::WhipLeft => "Whip left",
            Self::WhipRight => "Whip right",
            Self::ZoomIn => "Zoom in",
            Self::ZoomOut => "Zoom out",
            Self::Spin => "Spin",
            Self::Blur => "Blur",
            Self::Glitch => "Glitch",
            Self::Circle => "Circle",
            Self::Diamond => "Diamond",
            Self::Blinds => "Blinds",
            Self::Pixelate => "Pixelate",
            Self::Burn => "Light burn",
        }
    }
}

/// Red, green, blue and opacity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color(pub [u8; 4]);

impl Color {
    pub const BLACK: Self = Self([0, 0, 0, 255]);
    pub const WHITE: Self = Self([255, 255, 255, 255]);

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self([r, g, b, a])
    }

    /// From `0xRRGGBB`.
    pub const fn hex(rgb: u32) -> Self {
        Self([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255])
    }

    pub fn to_floats(self) -> [f32; 4] {
        self.0.map(|part| f32::from(part) / 255.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_follow_their_keys() {
        let mut value = Value::fixed(2.);
        assert_eq!(value.at(500), 2.);
        value.set(0, 3.);
        assert_eq!((value.base, value.keys.len()), (3., 0));
        value.set_key(1000, 1.);
        value.set_key(3000, 5.);
        value.keys[0].ease = Ease::Linear;
        assert_eq!([value.at(0), value.at(2000), value.at(9000)], [1., 3., 5.]);
        value.keys[0].ease = Ease::Hold;
        assert_eq!(value.at(2999), 1.);
        assert!(!value.remove_key(2000, 500));
        assert!(value.remove_key(3100, 500) && value.remove_key(1000, 0));
        assert_eq!((value.base, value.is_animated()), (1., false));
    }

    #[test]
    fn eases_start_and_end_in_place() {
        for ease in Ease::ALL {
            assert_eq!(ease.apply(0.), 0., "{ease:?}");
            assert!(
                (ease.apply(1.) - 1.).abs() < 1e-5 || ease == Ease::Hold,
                "{ease:?}"
            );
        }
    }

    #[test]
    fn speed_and_length_agree() {
        let even = Speed::even(2.);
        assert_eq!(even.length(8 * SECOND), 4 * SECOND);
        assert_eq!(even.covered(SECOND, 8 * SECOND), 2 * SECOND);
        let curved = Speed {
            factor: 1.,
            curve: vec![(0., 3.), (0.5, 0.4), (1., 3.)],
        };
        let span = 10 * SECOND;
        let length = curved.length(span);
        assert!((curved.covered(length, span) - span).abs() < SECOND / 1000);
        let mut last = -1;
        for n in 0..=100 {
            let covered = curved.covered(length * n / 100, span);
            assert!(covered > last, "never goes back");
            last = covered;
        }
        assert!(curved.covered(length / 2, span) - span / 2 < SECOND / 100);
    }

    #[test]
    fn finds_file_times() {
        let mut video = Video {
            full: 20 * SECOND,
            from: 5 * SECOND,
            span: 4 * SECOND,
            speed: Speed::even(2.),
            ..Default::default()
        };
        assert_eq!(video.file_time(SECOND), 7 * SECOND);
        assert_eq!(
            video.file_time(-SECOND),
            3 * SECOND,
            "transitions look ahead"
        );
        video.reverse = true;
        assert_eq!(video.file_time(SECOND), 7 * SECOND);
        assert_eq!(video.file_time(0), 9 * SECOND);
        video.freeze = true;
        assert_eq!(video.file_time(3 * SECOND), 5 * SECOND);
    }

    #[test]
    fn survives_being_saved() {
        let mut project = Project::default();
        let id = project.new_id();
        let mut item = Item {
            id,
            content: Content::Text(Text::default()),
            ..Default::default()
        };
        item.place.x.set_key(5, 0.5);
        let items = vec![item];
        project.tracks.push(Track {
            items,
            ..Default::default()
        });
        let text = serde_json::to_string(&project).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&text).unwrap(), project);
        // Files from older versions lack whatever was added later.
        assert_eq!(
            serde_json::from_str::<Project>("{}").unwrap(),
            Project::default()
        );
    }
}
