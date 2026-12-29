//! Changing an edit: cutting, moving, trimming and everything else the timeline does.

use crate::model::*;

/// How far a tiny item can still be grabbed.
pub const SHORTEST: Time = 40_000;

impl Track {
    pub fn new(id: u64, items: Vec<Item>) -> Self {
        Self {
            id,
            items,
            ..Default::default()
        }
    }

    fn sort(&mut self) {
        self.items.sort_by_key(|item| item.start);
    }

    /// The start nearest to `wanted` where something of this length fits between the items,
    /// not counting the ones in `without`.
    pub fn free_spot(&self, wanted: Time, length: Time, without: &[u64]) -> Time {
        let others: Vec<_> = self
            .items
            .iter()
            .filter(|i| !without.contains(&i.id))
            .collect();
        let fits = |start: Time| {
            start >= 0
                && others
                    .iter()
                    .all(|i| start + length <= i.start || start >= i.end())
        };
        if fits(wanted) {
            return wanted;
        }
        let edges = others
            .iter()
            .flat_map(|i| [i.start - length, i.end()])
            .chain([0]);
        edges
            .filter(|&start| fits(start))
            .min_by_key(|start| (start - wanted).abs())
            .unwrap_or(wanted.max(0))
    }

    /// Puts an item at a time. If others are in the way it goes between them, and those after it
    /// make room.
    fn squeeze_in(&mut self, mut item: Item, wanted: Time) {
        self.sort();
        let wanted = wanted.max(0);
        let middle = wanted + item.length / 2;
        let before = |i: &&Item| i.start + i.length / 2 < middle;
        let index = self.items.iter().take_while(before).count();
        let floor = index.checked_sub(1).map_or(0, |n| self.items[n].end());
        item.start = wanted.max(floor);
        let mut end = item.end();
        for later in &mut self.items[index..] {
            if later.start >= end {
                break;
            }
            later.start = end;
            end = later.end();
        }
        self.items.insert(index, item);
    }

    fn is_free(&self, start: Time, end: Time, without: &[u64]) -> bool {
        self.items
            .iter()
            .all(|i| without.contains(&i.id) || end <= i.start || start >= i.end())
    }
}

impl Item {
    /// How much of its file an item could still show before its start and after its end, in
    /// timeline time. `None` is no limit.
    fn spare(&self) -> (Option<Time>, Option<Time>) {
        let of = |from: Time, span: Time, full: Time, speed: &Speed, reverse: bool| {
            let factor = f64::from(speed.factor.clamp(Speed::SLOWEST, Speed::FASTEST));
            let time = |file: Time| Some((file.max(0) as f64 / factor) as Time);
            let (before, after) = (time(from), time(full - from - span));
            if reverse {
                (after, before)
            } else {
                (before, after)
            }
        };
        match &self.content {
            Content::Video(v) if !v.freeze => of(v.from, v.span, v.full, &v.speed, v.reverse),
            Content::Sound(s) => of(s.from, s.span, s.full, &s.speed, false),
            _ => (None, None),
        }
    }

    /// Cuts something off the start (or adds to it when negative), and moves the start along.
    fn cut_start(&mut self, by: Time) {
        self.shift_keys(by);
        match &mut self.content {
            Content::Video(v) if !v.freeze => {
                let file = v.speed.covered(by, v.span);
                if !v.reverse {
                    v.from += file;
                }
                v.span -= file;
            }
            Content::Sound(s) => {
                let file = s.speed.covered(by, s.span);
                (s.from, s.span) = (s.from + file, s.span - file);
            }
            Content::Text(text) => {
                for word in &mut text.words {
                    (word.from, word.to) = (word.from - by, word.to - by);
                }
            }
            _ => {}
        }
        self.start += by;
        self.length -= by;
    }

    /// Cuts something off the end, or adds to it when negative.
    fn cut_end(&mut self, by: Time) {
        let left = self.length - by;
        match &mut self.content {
            Content::Video(v) if !v.freeze => {
                let span = v.speed.covered(left, v.span);
                if v.reverse {
                    v.from += v.span - span;
                }
                v.span = span;
            }
            Content::Sound(s) => s.span = s.speed.covered(left, s.span),
            _ => {}
        }
        self.length = left;
    }

    /// Every number of this item that can have keys.
    pub fn values_mut(&mut self) -> Vec<&mut Value> {
        let place = &mut self.place;
        let mut all = vec![
            &mut place.x,
            &mut place.y,
            &mut place.scale,
            &mut place.rotation,
            &mut place.opacity,
            &mut self.sound.volume,
        ];
        all.extend(self.effects.iter_mut().map(|effect| &mut effect.amount));
        if let Content::Effect(effect) = &mut self.content {
            all.push(&mut effect.amount);
        }
        all
    }

    fn shift_keys(&mut self, by: Time) {
        for value in self.values_mut() {
            value.keys.iter_mut().for_each(|key| key.at -= by);
        }
    }

    /// Divides the item at a time inside of it. The second half has no id yet.
    fn split_at(&mut self, time: Time) -> Item {
        let mut second = self.clone();
        // A speed curve belongs to the whole and cannot be divided, so both halves get an even
        // speed that keeps their length.
        let (first_length, second_length) = (time - self.start, self.end() - time);
        second.cut_start(first_length);
        self.cut_end(second_length);
        for (item, length) in [(&mut *self, first_length), (&mut second, second_length)] {
            let even = |span: Time, speed: &mut Speed| {
                if !speed.curve.is_empty() {
                    *speed = Speed::even(span as f32 / length.max(1) as f32);
                }
            };
            match &mut item.content {
                Content::Video(v) if !v.freeze => even(v.span, &mut v.speed),
                Content::Sound(s) => even(s.span, &mut s.speed),
                _ => {}
            }
        }
        (self.leave, self.sound.fade_out) = (None, 0);
        (
            second.enter,
            second.sound.fade_in,
            second.transition,
            second.id,
        ) = (None, 0, None, 0);
        second
    }

    pub fn speed(&self) -> Option<&Speed> {
        match &self.content {
            Content::Video(v) if !v.freeze => Some(&v.speed),
            Content::Sound(s) => Some(&s.speed),
            _ => None,
        }
    }
}

impl Project {
    pub fn track_of(&self, item: u64) -> Option<usize> {
        self.tracks
            .iter()
            .position(|t| t.items.iter().any(|i| i.id == item))
    }

    /// The item together with everything grouped with it.
    pub fn with_group(&self, ids: &[u64]) -> Vec<u64> {
        let groups: Vec<u64> = ids.iter().filter_map(|&id| self.item(id)?.group).collect();
        let all = self.tracks.iter().flat_map(|t| &t.items);
        all.filter(|i| ids.contains(&i.id) || i.group.is_some_and(|g| groups.contains(&g)))
            .map(|i| i.id)
            .collect()
    }

    /// Adds a new track in front of the one at `index`. Returns its index.
    pub fn add_track(&mut self, index: usize) -> usize {
        let id = self.new_id();
        let index = index.min(self.tracks.len());
        self.tracks.insert(index, Track::new(id, Vec::new()));
        index
    }

    /// Puts an item on a track if it is free there, else on a new track above. Returns its id.
    pub fn add(&mut self, mut item: Item, track: Option<usize>) -> u64 {
        item.id = self.new_id();
        let id = item.id;
        let (start, end) = (item.start, item.end());
        let sound = !item.is_visual();
        let fits = |t: &Track| !t.locked && t.is_free(start, end, &[]);
        let index = track
            .filter(|&n| self.tracks.get(n).is_some_and(fits))
            .or_else(|| {
                // Next to things of its own kind, without covering anything.
                let same = |t: &Track| {
                    !t.items.is_empty()
                        && t.items.iter().all(|i| {
                            i.is_visual() != sound
                                && std::mem::discriminant(&i.content)
                                    == std::mem::discriminant(&item.content)
                        })
                };
                (0..self.tracks.len()).find(|&n| same(&self.tracks[n]) && fits(&self.tracks[n]))
            });
        let index = index.unwrap_or_else(|| {
            self.add_track(if sound {
                usize::MAX
            } else {
                track.unwrap_or(0)
            })
        });
        self.tracks[index].items.push(item);
        self.tracks[index].sort();
        id
    }

    /// Adds an item at the end of a track.
    pub fn append(&mut self, mut item: Item, track: usize) -> u64 {
        item.start = self
            .tracks
            .get(track)
            .and_then(|t| t.items.last())
            .map_or(0, Item::end);
        self.add(item, Some(track))
    }

    /// Removes items. With `close`, whatever follows on the same tracks moves up.
    pub fn remove(&mut self, ids: &[u64], close: bool) {
        for track in &mut self.tracks {
            let gone: Vec<(Time, Time)> = track
                .items
                .iter()
                .filter(|i| ids.contains(&i.id))
                .map(|i| (i.start, i.length))
                .collect();
            track.items.retain(|i| !ids.contains(&i.id));
            if close {
                for item in &mut track.items {
                    item.start -= gone
                        .iter()
                        .filter(|g| g.0 < item.start)
                        .map(|g| g.1)
                        .sum::<Time>();
                }
            }
        }
        self.tidy();
    }

    /// Drops empty tracks and transitions that lost their neighbor.
    pub fn tidy(&mut self) {
        self.tracks
            .retain(|t| !t.items.is_empty() || t.locked || !t.name.is_empty());
        for track in &mut self.tracks {
            track.sort();
            let ends: Vec<Time> = track.items.iter().map(Item::end).collect();
            for (index, item) in track.items.iter_mut().enumerate() {
                if index == 0 || ends[index - 1] != item.start {
                    item.transition = None;
                }
            }
        }
    }

    /// Divides items at a time. Returns the new second halves.
    pub fn split(&mut self, ids: &[u64], time: Time) -> Vec<u64> {
        let mut made = Vec::new();
        let mut groups: Vec<(u64, u64)> = Vec::new();
        for index in 0..self.tracks.len() {
            let inside = |i: &Item| {
                ids.contains(&i.id) && time - i.start >= SHORTEST && i.end() - time >= SHORTEST
            };
            let Some(place) = self.tracks[index].items.iter().position(inside) else {
                continue;
            };
            let mut second = self.tracks[index].items[place].split_at(time);
            second.id = self.new_id();
            // Second halves that belonged together still do.
            if let Some(old) = second.group {
                let known = groups.iter().find(|g| g.0 == old).map(|g| g.1);
                let new = known.unwrap_or_else(|| self.new_id());
                groups.push((old, new));
                second.group = Some(new);
            }
            made.push(second.id);
            self.tracks[index].items.insert(place + 1, second);
        }
        made
    }

    /// Moves one edge of an item as far as its file and its neighbors allow.
    pub fn trim(&mut self, id: u64, start: bool, to: Time) {
        let Some(track) = self.track_of(id) else {
            return;
        };
        let items = &mut self.tracks[track].items;
        let Some(place) = items.iter().position(|i| i.id == id) else {
            return;
        };
        let before = place.checked_sub(1).map_or(0, |n| items[n].end());
        let after = items.get(place + 1).map_or(Time::MAX, |i| i.start);
        let item = &mut items[place];
        let (spare_start, spare_end) = item.spare();
        if start {
            let least = spare_start.map_or(before, |s| before.max(item.start - s));
            let to = to.clamp(least.min(item.start), item.end() - SHORTEST);
            item.cut_start(to - item.start);
        } else {
            let most = spare_end.map_or(after, |s| after.min(item.end().saturating_add(s)));
            let to = to.clamp(item.start + SHORTEST, most.max(item.end()));
            item.cut_end(item.end() - to);
        }
    }

    /// Moves items in time, and by a number of tracks. Things in the way make room. A clip that
    /// changes places with its neighbors leaves no gap behind.
    pub fn shift(&mut self, ids: &[u64], by: Time, rows: isize) {
        let first = self
            .tracks
            .iter()
            .flat_map(|t| &t.items)
            .filter(|i| ids.contains(&i.id))
            .map(|i| i.start)
            .min();
        let by = by.max(-first.unwrap_or(0));
        let mut moving = Vec::new();
        for (row, track) in self.tracks.iter_mut().enumerate() {
            if track.locked {
                continue;
            }
            let alone = track.items.iter().filter(|i| ids.contains(&i.id)).count() == 1;
            while let Some(place) = track.items.iter().position(|i| ids.contains(&i.id)) {
                let mut item = track.items.remove(place);
                let start = item.start + by;
                let free = track.is_free(start, start + item.length, &[]);
                let before = place.checked_sub(1).map_or(0, |n| track.items[n].end());
                let next = track.items.get(place).map(|i| i.start);
                if alone && rows == 0 && !free && before == item.start && next == Some(item.end()) {
                    track.items[place..]
                        .iter_mut()
                        .for_each(|i| i.start -= item.length);
                }
                item.start = start;
                moving.push((row, item));
            }
        }
        let mut above = 0;
        for (row, item) in moving {
            let wanted = row as isize + rows + above;
            if wanted < 0
                || wanted as usize >= self.tracks.len()
                || self.tracks[wanted as usize].locked
            {
                let index = self.add_track(if wanted < 0 { 0 } else { usize::MAX });
                above += isize::from(wanted < 0);
                self.tracks[index].items.push(item);
                continue;
            }
            let start = item.start;
            self.tracks[wanted as usize].squeeze_in(item, start);
        }
        self.tidy();
    }

    /// Moves everything after an empty place on a track up to it.
    pub fn close_gap(&mut self, track: usize, time: Time) {
        let Some(track) = self.tracks.get_mut(track) else {
            return;
        };
        let from = track
            .items
            .iter()
            .map(Item::end)
            .filter(|&end| end <= time)
            .max()
            .unwrap_or(0);
        let to = track
            .items
            .iter()
            .map(|i| i.start)
            .filter(|&start| start > time)
            .min();
        if let Some(to) = to.filter(|_| track.is_free(time, time + 1, &[])) {
            track
                .items
                .iter_mut()
                .filter(|i| i.start >= to)
                .for_each(|i| i.start -= to - from);
        }
    }

    pub fn duplicate(&mut self, ids: &[u64]) -> Vec<u64> {
        let all = self
            .tracks
            .iter()
            .enumerate()
            .flat_map(|(n, t)| t.items.iter().map(move |i| (n, i)));
        let copies: Vec<(usize, Item)> = all
            .filter(|(_, i)| ids.contains(&i.id))
            .map(|(n, i)| (n, i.clone()))
            .collect();
        let end = copies.iter().map(|(_, i)| i.end()).max().unwrap_or(0);
        let start = copies.iter().map(|(_, i)| i.start).min().unwrap_or(0);
        let group = (copies.len() > 1).then(|| self.new_id());
        copies
            .into_iter()
            .map(|(row, mut item)| {
                item.start += end - start;
                (item.group, item.transition) = (group.filter(|_| item.group.is_some()), None);
                self.add(item, Some(row))
            })
            .collect()
    }

    /// Changes how fast an item plays. Whatever follows on its track makes room or moves up.
    pub fn set_speed(&mut self, id: u64, speed: Speed) {
        let ids = self.with_group(&[id]);
        for track in &mut self.tracks {
            let Some(place) = track.items.iter().position(|i| ids.contains(&i.id)) else {
                continue;
            };
            let item = &mut track.items[place];
            let before = item.length;
            match &mut item.content {
                Content::Video(v) if !v.freeze => {
                    v.speed = speed.clone();
                    item.length = speed.length(v.span).max(SHORTEST);
                }
                Content::Sound(s) => {
                    s.speed = speed.clone();
                    item.length = speed.length(s.span).max(SHORTEST);
                }
                _ => continue,
            }
            let by = item.length - before;
            let end = item.start + before;
            for later in track.items[place + 1..]
                .iter_mut()
                .filter(|i| i.start >= end)
            {
                later.start += by;
            }
        }
    }

    /// Stands still at a time for a while: the item is divided and the picture put between.
    pub fn freeze(&mut self, id: u64, time: Time, length: Time) -> Option<u64> {
        let track = self.track_of(id)?;
        let item = self.item(id)?.clone();
        let Content::Video(video) = &item.content else {
            return None;
        };
        let at = video.file_time(time - item.start);
        self.split(&[id], time);
        // Titles and effects stay with the pictures that they were made for. Sound goes on.
        for (index, other) in self.tracks.iter_mut().enumerate() {
            let later = other.items.iter_mut().filter(|i| i.start >= time);
            for item in later {
                if index == track || !matches!(item.content, Content::Sound(_)) {
                    item.start += length;
                }
            }
        }
        let still = Video {
            from: at,
            span: 0,
            freeze: true,
            streams: Vec::new(),
            ..video.clone()
        };
        let id = self.new_id();
        self.tracks[track].items.push(Item {
            id,
            start: time.clamp(item.start, item.end()),
            length,
            content: Content::Video(still),
            place: item.place,
            look: item.look,
            ..Default::default()
        });
        self.tracks[track].sort();
        Some(id)
    }

    /// Gives every sound track of a video a block of its own.
    pub fn detach_sound(&mut self, id: u64) -> Vec<u64> {
        let Some(item) = self.item(id).cloned() else {
            return Vec::new();
        };
        let Content::Video(video) = &item.content else {
            return Vec::new();
        };
        if video.streams.is_empty() {
            return Vec::new();
        }
        let group = item.group.unwrap_or_else(|| self.new_id());
        let made = video.streams.iter().map(|stream| {
            let clip = SoundClip {
                source: SoundSource::File(video.file.clone(), stream.index),
                name: stream.name.clone(),
                full: video.full,
                from: video.from,
                span: video.span,
                speed: video.speed.clone(),
                keep_pitch: video.keep_pitch,
                role: stream.role,
                beats: Vec::new(),
            };
            let mut sound = item.sound.clone();
            sound.muted |= stream.muted;
            sound.volume.base *= stream.volume;
            Item {
                start: item.start,
                length: item.length,
                content: Content::Sound(clip),
                sound,
                group: Some(group),
                ..Default::default()
            }
        });
        let made: Vec<Item> = made.collect();
        if let Some(item) = self.item_mut(id) {
            item.group = Some(group);
            if let Content::Video(video) = &mut item.content {
                video.streams.clear();
            }
        }
        made.into_iter()
            .map(|item| {
                let end = self.tracks.len();
                self.add_track(end);
                self.add(item, Some(end))
            })
            .collect()
    }

    /// Times that blocks stick to: edges, marks, beats, and what happened in clips.
    pub fn snap_points(&self, without: &[u64]) -> Vec<Time> {
        let mut points: Vec<Time> = self.markers.clone();
        points.push(0);
        for item in self
            .tracks
            .iter()
            .flat_map(|t| &t.items)
            .filter(|i| !without.contains(&i.id))
        {
            points.extend([item.start, item.end()]);
            points.extend(item.moments().into_iter().map(|moment| moment.0));
        }
        points.sort_unstable();
        points.dedup();
        points
    }
}

impl Item {
    /// Marks of a video and beats of a song, in timeline time, with their names.
    pub fn moments(&self) -> Vec<(Time, String)> {
        let on_timeline = |at: Time, from: Time, span: Time, speed: &Speed| {
            // Looked up instead of solved, because of speed curves.
            (from..=from + span).contains(&at).then(|| {
                let (mut low, mut high) = (0, self.length);
                while high - low > 500 {
                    let middle = (low + high) / 2;
                    if speed.covered(middle, span) < at - from {
                        low = middle
                    } else {
                        high = middle
                    }
                }
                self.start + high
            })
        };
        match &self.content {
            Content::Video(v) if !v.freeze && !v.reverse => {
                let marks = v.marks.iter();
                marks
                    .filter_map(|m| {
                        Some((
                            on_timeline(m.at, v.from, v.span, &v.speed)?,
                            m.label.clone(),
                        ))
                    })
                    .collect()
            }
            Content::Sound(s) => {
                let beats = s.beats.iter();
                beats
                    .filter_map(|&b| {
                        Some((on_timeline(b, s.from, s.span, &s.speed)?, String::new()))
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(start: Time, length: Time) -> Item {
        let video = Video {
            full: 60 * SECOND,
            from: 10 * SECOND,
            span: length,
            streams: vec![
                Stream::default(),
                Stream {
                    index: 1,
                    ..Default::default()
                },
            ],
            marks: vec![Mark {
                at: 11 * SECOND,
                label: "Kill".into(),
            }],
            ..Default::default()
        };
        Item {
            start,
            length,
            content: Content::Video(video),
            ..Default::default()
        }
    }

    fn two() -> (Project, u64, u64) {
        let mut project = Project::default();
        let first = project.add(video(0, 4 * SECOND), None);
        let second = project.append(video(0, 2 * SECOND), 0);
        (project, first, second)
    }

    fn spans(project: &Project, track: usize) -> Vec<(Time, Time)> {
        project.tracks[track]
            .items
            .iter()
            .map(|i| (i.start / 1000, i.length / 1000))
            .collect()
    }

    #[test]
    fn splits_and_removes() {
        let (mut project, first, second) = two();
        let made = project.split(&[first], SECOND);
        assert_eq!(spans(&project, 0), [(0, 1000), (1000, 3000), (4000, 2000)]);
        let Content::Video(v) = &project.item(made[0]).unwrap().content else {
            panic!()
        };
        assert_eq!((v.from, v.span), (11 * SECOND, 3 * SECOND));
        project.remove(&made, true);
        assert_eq!(spans(&project, 0), [(0, 1000), (1000, 2000)]);
        project.remove(&[first, second], false);
        assert!(project.tracks.is_empty());
        assert!(project.split(&[first], SECOND).is_empty());
    }

    #[test]
    fn trims_within_the_file_and_the_neighbors() {
        let (mut project, first, second) = two();
        project.trim(first, false, 9 * SECOND);
        assert_eq!(
            spans(&project, 0)[0],
            (0, 4000),
            "the neighbor is in the way"
        );
        project.trim(second, false, 99 * SECOND);
        assert_eq!(spans(&project, 0)[1], (4000, 50_000), "the file ends");
        project.trim(first, true, SECOND);
        let Content::Video(v) = &project.item(first).unwrap().content else {
            panic!()
        };
        assert_eq!((v.from, v.span), (11 * SECOND, 3 * SECOND));
        project.trim(first, true, -SECOND);
        assert_eq!(spans(&project, 0)[0], (0, 4000));
    }

    #[test]
    fn moves_and_changes_places() {
        let (mut project, _, second) = two();
        project.shift(&[second], -SECOND, 0);
        assert_eq!(spans(&project, 0), [(0, 4000), (4000, 2000)], "no overlap");
        project.shift(&[second], -3 * SECOND, 0);
        assert_eq!(
            spans(&project, 0),
            [(1000, 2000), (3000, 4000)],
            "its middle is further left"
        );
        let (mut project, first2, second2) = two();
        project.shift(&[first2], 3 * SECOND, 0);
        assert_eq!(
            spans(&project, 0),
            [(0, 2000), (3000, 4000)],
            "no gap where it was"
        );
        project.shift(&[second2], 9 * SECOND, 0);
        assert_eq!(
            spans(&project, 0),
            [(3000, 4000), (9000, 2000)],
            "free places are kept"
        );
        project.close_gap(0, 8 * SECOND);
        project.close_gap(0, SECOND);
        project.close_gap(0, SECOND);
        project.close_gap(0, 30 * SECOND);
        assert_eq!(spans(&project, 0), [(0, 4000), (4000, 2000)]);
        project.shift(&[first2], 3 * SECOND, 0);
        project.shift(&[second2], 0, -1);
        assert_eq!(spans(&project, 0), [(0, 2000)], "a new track on top");
        assert_eq!(spans(&project, 1), [(3000, 4000)]);
        project.shift(&[first2, second2], -9 * SECOND, 0);
        assert_eq!(spans(&project, 1), [(3000, 4000)], "never before the start");
        project.shift(&[second2], 20 * SECOND, 1);
        assert_eq!(project.tracks.len(), 1, "empty tracks go away");
    }

    #[test]
    fn changes_speed_and_freezes() {
        let (mut project, first, _) = two();
        project.set_speed(first, Speed::even(2.));
        assert_eq!(spans(&project, 0), [(0, 2000), (2000, 2000)]);
        let moments = project.item(first).unwrap().moments();
        assert!((moments[0].0 - SECOND / 2).abs() < 1000);
        project.freeze(first, SECOND, 3 * SECOND).unwrap();
        assert_eq!(
            spans(&project, 0),
            [(0, 1000), (1000, 3000), (4000, 1000), (5000, 2000)]
        );
    }

    #[test]
    fn takes_sound_apart() {
        let (mut project, first, _) = two();
        let made = project.detach_sound(first);
        assert_eq!(made.len(), 2);
        assert_eq!(project.tracks.len(), 3);
        assert_eq!(project.with_group(&[made[0]]).len(), 3);
        let halves = project.split(&project.with_group(&[first]), SECOND);
        assert_eq!(halves.len(), 3);
        assert_eq!(
            project.with_group(&[halves[0]]).len(),
            3,
            "second halves stay together"
        );
        assert_eq!(project.with_group(&[first]).len(), 3);
    }

    #[test]
    fn transitions_need_a_neighbor() {
        let (mut project, _, second) = two();
        project.item_mut(second).unwrap().transition = Some(Transition {
            kind: TransitionKind::Dissolve,
            length: SECOND,
        });
        project.tidy();
        assert!(project.item(second).unwrap().transition.is_some());
        project.shift(&[second], SECOND, 0);
        assert!(project.item(second).unwrap().transition.is_none());
    }
}
