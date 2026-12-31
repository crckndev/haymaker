use crate::{Clip, Kind, Match};

/// Keeps the clips that match every word, and the matches that still have clips.
///
/// Words can be parts of the game, a common nickname for it, the map, the result, the clip's
/// title, the weapon, or where in the match it happened. A word with a minus in front must not
/// be there.
pub fn filter(matches: &[Match], text: &str) -> Vec<Match> {
    let all = text.split_whitespace().map(str::to_lowercase);
    let (without, words): (Vec<String>, Vec<String>) =
        all.partition(|word| word.len() > 1 && word.starts_with('-'));
    let without: Vec<&str> = without.iter().map(|word| &word[1..]).collect();
    if words.is_empty() && without.is_empty() {
        return matches.to_vec();
    }
    let kept = matches.iter().filter_map(|m| {
        let about_match = describe_match(m);
        if without.iter().any(|word| has_word(&about_match, word)) {
            return None;
        }
        // Clips only have to be looked at for words that the match does not have.
        let rest = words.iter().filter(|word| !has_word(&about_match, word));
        let rest: Vec<&String> = rest.collect();
        let clips = m.clips.iter().filter(|clip| {
            if rest.is_empty() && without.is_empty() {
                return true;
            }
            let about = describe_clip(clip);
            rest.iter().all(|word| has_word(&about, word))
                && !without.iter().any(|word| has_word(&about, word))
        });
        let clips: Vec<_> = clips.cloned().collect();
        // Matches without a hit are not copied at all.
        (!clips.is_empty()).then(|| Match {
            clips,
            game: m.game.clone(),
            map: m.map.clone(),
            ..*m
        })
    });
    kept.collect()
}

/// Matches from the start of words, so "ace" finds an ace but not "surface".
fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word)
        .any(|(at, _)| !text[..at].ends_with(char::is_alphanumeric))
}

fn describe_match(m: &Match) -> String {
    let map = m.map.as_deref().unwrap_or_default();
    format!(
        "{} {} {map} {}",
        m.game.name(),
        m.game.nicknames(),
        m.result().unwrap_or_default()
    )
    .to_lowercase()
}

fn describe_clip(clip: &Clip) -> String {
    let detail = clip.detail.as_deref().unwrap_or_default();
    let weapon = clip.weapon.as_deref().unwrap_or_default();
    // Weapon names are often typed without the dash.
    let mut text = format!(
        "{} {detail} {weapon} {}",
        clip.title,
        weapon.replace('-', "")
    );
    text.push_str(match clip.kind {
        Kind::Recording => " recording",
        Kind::Whole => " whole match",
        Kind::Screenshot => " screenshot",
        Kind::Imported => " imported",
        _ => "",
    });
    if clip.favorite {
        text.push_str(" favorite");
    }
    for tag in &clip.tags {
        text.push(' ');
        text.push_str(tag);
    }
    for marker in &clip.markers {
        text.push(' ');
        text.push_str(&marker.label);
    }
    text.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Game, Outcome};

    fn clip(id: i64, title: &str) -> Clip {
        Clip {
            id,
            title: title.into(),
            detail: None,
            weapon: Some("AK-47".into()),
            file: "a.mp4".into(),
            length_ms: 30_000,
            size: (1920, 1080),
            favorite: false,
            trim: None,
            markers: Vec::new(),
            tracks: Vec::new(),
            kind: Kind::Auto,
            created: 0,
            fps: 60,
            bytes: 1,
            views: 0,
            tags: Vec::new(),
        }
    }

    fn found(clips: Vec<Clip>, text: &str) -> Vec<i64> {
        let one = Match {
            id: 1,
            game: Game::CounterStrike2,
            map: Some("Mirage".into()),
            outcome: Some(Outcome::Won),
            score: Some((13, 9)),
            started: 0,
            clips,
        };
        let found = filter(&[one], text);
        found.iter().flat_map(|m| &m.clips).map(|c| c.id).collect()
    }

    #[test]
    fn words_may_be_about_the_match_or_the_clip() {
        let clips = || vec![clip(1, "Ace"), clip(2, "3K")];
        assert_eq!(found(clips(), "mirage"), [1, 2]);
        assert_eq!(found(clips(), "mirage ace"), [1]);
        assert_eq!(found(clips(), "ace inferno"), [0; 0]);
        assert_eq!(found(clips(), "ak47 won"), [1, 2]);
    }

    #[test]
    fn finds_favorites() {
        let mut liked = clip(1, "Ace");
        liked.favorite = true;
        assert_eq!(found(vec![liked, clip(2, "Ace")], "ace favorite"), [1]);
    }

    #[test]
    fn finds_kinds_of_clips() {
        let mut picture = clip(1, "Nice view");
        picture.kind = Kind::Screenshot;
        assert_eq!(found(vec![picture, clip(2, "Ace")], "screenshot"), [1]);
    }

    #[test]
    fn leaves_out_words_with_a_minus() {
        let clips = || vec![clip(1, "Ace"), clip(2, "3K")];
        assert_eq!(found(clips(), "-ace"), [2]);
        assert_eq!(found(clips(), "mirage -3k"), [1]);
        assert_eq!(found(clips(), "-mirage"), [0; 0]);
        assert_eq!(found(clips(), "-"), [0; 0]);
    }

    #[test]
    fn a_palace_is_not_an_ace() {
        assert_eq!(clip(1, "Kill from palace").score(), 0);
        assert_eq!(clip(1, "Ace, 1v5").score(), 30);
    }

    #[test]
    fn knows_short_names_of_games() {
        let nicknames = |name: &str| Game::from_key(name).nicknames().to_owned();
        assert!(has_word(&nicknames("Baldur's Gate 3"), "bg3"));
        assert!(has_word(&nicknames("Path of Exile 2"), "poe2"));
        assert_eq!(nicknames("Some other game"), "");
    }
}
