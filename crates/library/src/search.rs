use crate::{Clip, Kind, Match};

/// Keeps the clips that match every word, and the matches that still have clips.
///
/// Words can be parts of the game, a common nickname for it, the map, the result, the clip's
/// title, the weapon, or where in the match it happened.
pub fn filter(matches: &[Match], text: &str) -> Vec<Match> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return matches.to_vec();
    }
    let kept = matches.iter().filter_map(|m| {
        let about_match = describe_match(m);
        // Clips only have to be looked at for words that the match does not have.
        let rest = words.iter().filter(|word| !has_word(&about_match, word));
        let rest: Vec<&String> = rest.collect();
        let clips = m.clips.iter().filter(|clip| {
            if rest.is_empty() {
                return true;
            }
            let about = describe_clip(clip);
            rest.iter().all(|word| has_word(&about, word))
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
