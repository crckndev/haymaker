//! Builds a montage out of clips: only the moments around kills, cut to the beat of a song.

use crate::model::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// Hard cuts and nothing else.
    Clean,
    /// Zooms, flashes and quick transitions.
    Punchy,
    /// Soft transitions, dark bars and slow motion.
    Cinematic,
}

impl Pace {
    pub const ALL: [Self; 3] = [Self::Clean, Self::Punchy, Self::Cinematic];

    pub fn name(self) -> &'static str {
        match self {
            Self::Clean => "Clean",
            Self::Punchy => "Punchy",
            Self::Cinematic => "Cinematic",
        }
    }
}

pub struct MontageOptions {
    pub name: String,
    pub size: (u32, u32),
    pub pace: Pace,
    pub longest: Time,
    pub song: Option<SoundClip>,
    /// Whether voices stay in, for when there is a song.
    pub voices: bool,
}

/// How much is shown before the first and after the last kill, at least.
const LEAD: Time = 1_100_000;
const TAIL: Time = 700_000;

struct Moment {
    clip: usize,
    /// First and last kill, in the time of the clip's file.
    first: Time,
    last: Time,
    kills: usize,
}

/// `clips` are videos, in the order in which they should appear.
pub fn montage(clips: &[Item], options: &MontageOptions) -> Project {
    let mut project = Project {
        name: options.name.clone(),
        width: options.size.0,
        height: options.size.1,
        ..Default::default()
    };
    let vertical = options.size.1 > options.size.0;
    if vertical {
        project.background = Background::Blur(0.6);
    }
    let mut moments: Vec<Moment> = clips
        .iter()
        .enumerate()
        .flat_map(|(n, item)| find_moments(n, item))
        .collect();
    shorten(&mut moments, options.longest);

    let beats = options.song.as_ref().map_or(&[][..], |song| &song.beats);
    let from = options.song.as_ref().map_or(0, |song| song.from);
    let beat_from = |time: Time| {
        let after = beats.partition_point(|&b| b - from < time);
        beats.get(after).map_or(time, |b| b - from)
    };
    let mut at = 0;
    let mut hits: Vec<(Time, usize)> = Vec::new();
    let count = moments.len();
    for (n, moment) in moments.iter().enumerate() {
        let Content::Video(source) = &clips[moment.clip].content else {
            continue;
        };
        // The first kill lands on a beat, and so does the cut to the next moment.
        let hit = beat_from(at + LEAD);
        let end = beat_from(hit + (moment.last - moment.first) + TAIL).max(hit + SECOND / 5);
        let mut lead = hit - at;
        let mut start = moment.first - lead;
        if start < 0 {
            // The clip begins too late for that. It starts with the first picture standing still.
            (start, lead) = (0, moment.first);
        }
        let mut item = clips[moment.clip].clone();
        item.length = end - at;
        item.start = at;
        let span = item.length.min(source.full - start);
        item.length = span;
        if let Content::Video(video) = &mut item.content {
            (video.from, video.span, video.speed) = (start, span, Speed::default());
            for stream in &mut video.streams {
                let voice = matches!(stream.role, Role::Voice | Role::Mic);
                stream.muted |= voice && !options.voices;
                if options.song.is_some() && !voice {
                    stream.volume *= 0.65;
                }
            }
            // The last kill in slow motion.
            if n + 1 == count && options.pace != Pace::Clean {
                let place = (moment.last - start) as f32 / span as f32;
                let near = |by: f32| (place + by).clamp(0.02, 0.98);
                let slow = 0.35;
                video.speed.curve = vec![
                    (0., 1.),
                    (near(-0.06), 1.),
                    (near(0.), slow),
                    (near(0.14), slow),
                    (near(0.22), 1.),
                    (1., 1.),
                ];
                video.speed.curve.dedup_by(|b, a| b.0 <= a.0);
                item.length = video.speed.length(span);
            }
        }
        if vertical {
            item.place.scale = Value::fixed(1.9);
        }
        if options.pace == Pace::Cinematic {
            item.look = Look {
                filter: Some(Filter::Cinema),
                filter_amount: 0.75,
                contrast: 0.08,
                ..Default::default()
            };
        }
        if n > 0 {
            item.transition = transition(options.pace, n);
        } else if options.pace != Pace::Clean {
            item.enter = Some(Motion {
                kind: MotionKind::Fade,
                length: SECOND / 3,
            });
        }
        if n + 1 == count && options.pace != Pace::Clean {
            item.leave = Some(Motion {
                kind: MotionKind::Fade,
                length: SECOND / 2,
            });
        }
        let length = item.length;
        hits.push((at + lead, moment.kills));
        project.append(item, 0);
        at += length;
    }
    if options.pace == Pace::Punchy {
        for (time, _) in &hits {
            let mut add = |kind: EffectKind, start: Time, length: Time, amount: f32| {
                let mut effect = Effect::new(kind);
                effect.amount = Value::fixed(amount);
                let length = length.min(at - start);
                if length > 0 {
                    project.add(
                        Item {
                            start,
                            length,
                            content: Content::Effect(effect),
                            ..Default::default()
                        },
                        None,
                    );
                }
            };
            add(EffectKind::Zoom, *time, 450_000, 0.32);
            add(EffectKind::Flash, *time, 180_000, 0.4);
            add(EffectKind::Shake, *time, 300_000, 0.35);
        }
    }
    if options.pace == Pace::Cinematic && !vertical && at > 0 {
        let mut bars = Effect::new(EffectKind::Bars);
        bars.amount = Value::fixed(0.5);
        project.add(
            Item {
                length: at,
                content: Content::Effect(bars),
                ..Default::default()
            },
            None,
        );
    }
    if let Some(song) = options.song.clone().filter(|_| at > 0) {
        let length = at.min(song.full - song.from);
        let song = SoundClip {
            span: length,
            role: Role::Music,
            ..song
        };
        let sound = Sound {
            fade_out: length.min(3 * SECOND / 2),
            volume: Value::fixed(0.85),
            ..Default::default()
        };
        project.add(
            Item {
                length,
                content: Content::Sound(song),
                sound,
                ..Default::default()
            },
            None,
        );
        project.master.duck = if options.voices { 0.6 } else { 0. };
    }
    project
}

fn transition(pace: Pace, index: usize) -> Option<Transition> {
    let (kinds, length): (&[TransitionKind], Time) = match pace {
        Pace::Clean => return None,
        Pace::Punchy => (
            &[
                TransitionKind::ZoomIn,
                TransitionKind::WhipLeft,
                TransitionKind::Spin,
                TransitionKind::WhipRight,
            ],
            300_000,
        ),
        Pace::Cinematic => (
            &[TransitionKind::Dissolve, TransitionKind::ToBlack],
            700_000,
        ),
    };
    Some(Transition {
        kind: kinds[index % kinds.len()],
        length,
    })
}

/// Kills that follow each other quickly are one moment. A clip without any shows its middle.
fn find_moments(clip: usize, item: &Item) -> Vec<Moment> {
    let Content::Video(video) = &item.content else {
        return Vec::new();
    };
    let kept = video.from..=video.from + video.span;
    let kills = video
        .marks
        .iter()
        .filter(|m| kept.contains(&m.at) && !m.label.to_lowercase().contains("death"));
    let mut found: Vec<Moment> = Vec::new();
    for mark in kills {
        match found.last_mut() {
            Some(last) if mark.at - last.last < LEAD + TAIL => {
                (last.last, last.kills) = (mark.at, last.kills + 1)
            }
            _ => found.push(Moment {
                clip,
                first: mark.at,
                last: mark.at,
                kills: 1,
            }),
        }
    }
    if found.is_empty() && video.span > 0 {
        let middle = video.from + video.span / 2;
        found.push(Moment {
            clip,
            first: middle,
            last: middle,
            kills: 0,
        });
    }
    found
}

/// Leaves out the weakest moments until the rest fits.
fn shorten(moments: &mut Vec<Moment>, longest: Time) {
    let length = |m: &Moment| m.last - m.first + LEAD + TAIL;
    while moments.len() > 1 && moments.iter().map(length).sum::<Time>() > longest {
        let weakest = (0..moments.len()).min_by_key(|&n| (moments[n].kills, n));
        moments.remove(weakest.unwrap_or(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(kills: &[Time]) -> Item {
        let video = Video {
            full: 30 * SECOND,
            span: 30 * SECOND,
            marks: kills
                .iter()
                .map(|&at| Mark {
                    at,
                    label: "Kill".into(),
                })
                .collect(),
            streams: vec![
                Stream {
                    role: Role::Game,
                    ..Default::default()
                },
                Stream {
                    index: 1,
                    role: Role::Voice,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        Item {
            length: 30 * SECOND,
            content: Content::Video(video),
            ..Default::default()
        }
    }

    fn options(pace: Pace) -> MontageOptions {
        let beats = (0..400).map(|n| n * 468_750 + 90_000).collect();
        let song = SoundClip {
            full: 180 * SECOND,
            span: 180 * SECOND,
            beats,
            ..Default::default()
        };
        MontageOptions {
            name: "Best".into(),
            size: (1920, 1080),
            pace,
            longest: 60 * SECOND,
            song: Some(song),
            voices: false,
        }
    }

    #[test]
    fn kills_land_on_beats() {
        let clips = [
            clip(&[5 * SECOND, 6 * SECOND, 20 * SECOND]),
            clip(&[9 * SECOND]),
        ];
        let project = montage(&clips, &options(Pace::Clean));
        let track = &project.tracks[0].items;
        assert_eq!(
            track.len(),
            3,
            "two kills right after each other are one moment"
        );
        for (index, kill) in [5 * SECOND, 20 * SECOND, 9 * SECOND]
            .into_iter()
            .enumerate()
        {
            let Content::Video(v) = &track[index].content else {
                panic!()
            };
            let shown = track[index].start + kill - v.from;
            assert_eq!((shown - 90_000) % 468_750, 0, "kill {index}");
            assert!(v.streams[1].muted && !v.streams[0].muted);
        }
        assert!(track.windows(2).all(|w| w[0].end() == w[1].start));
        assert_eq!(
            project.length(),
            track[2].end(),
            "the song ends with the pictures"
        );
    }

    #[test]
    fn stays_short_and_uses_effects() {
        let clips: Vec<Item> = (0..30).map(|_| clip(&[5 * SECOND, 15 * SECOND])).collect();
        let long = MontageOptions {
            longest: 20 * SECOND,
            ..options(Pace::Punchy)
        };
        let project = montage(&clips, &long);
        assert!((12 * SECOND..28 * SECOND).contains(&project.length()));
        let effects = project
            .tracks
            .iter()
            .flat_map(|t| &t.items)
            .filter(|i| matches!(i.content, Content::Effect(_)));
        assert!(effects.count() >= 20);
        for track in &project.tracks {
            assert!(
                track.items.windows(2).all(|w| w[0].end() <= w[1].start),
                "nothing overlaps"
            );
        }
        let without = MontageOptions {
            song: None,
            voices: true,
            ..options(Pace::Cinematic)
        };
        let project = montage(&[clip(&[]), clip(&[SECOND / 2])], &without);
        assert_eq!(project.tracks.iter().map(|t| t.items.len()).max(), Some(2));
        assert_eq!(montage(&[], &without).length(), 0);
    }
}
