//! Decides which moments become clips, and how long those are.

use crate::{Happening, SECOND, What};
use settings::AutoClips;

/// No clip is longer than this.
const LONGEST: i64 = 90 * SECOND;

/// What is worth a clip in one game.
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    /// Kept before the first and after the last thing that happens.
    pub before: i64,
    pub after: i64,
    /// Things closer together than this become one clip.
    pub join: i64,
    /// Fewest kills that make a clip: in a round, or close together in games without rounds.
    pub kills: usize,
    pub rounds: bool,
    pub headshots: bool,
    pub knife: bool,
    pub knocks: bool,
    pub mvp: bool,
    pub deaths: bool,
    pub wins: bool,
    /// What players call it.
    pub kill: &'static str,
}

impl Rules {
    fn new(all: &AutoClips) -> Self {
        let seconds = |n: u32| i64::from(n) * SECOND;
        Self {
            before: seconds(all.before),
            after: seconds(all.after),
            join: seconds(all.join),
            kills: usize::MAX,
            rounds: false,
            headshots: false,
            knife: false,
            knocks: false,
            mvp: false,
            deaths: false,
            wins: false,
            kill: "kill",
        }
    }

    /// `rounds` is off in deathmatch, where everybody keeps coming back.
    pub fn cs2(all: &AutoClips, rounds: bool) -> Self {
        Self {
            kills: all.cs2.kills.max(1) as usize,
            rounds,
            headshots: all.cs2.headshots,
            knife: all.cs2.knife,
            mvp: all.cs2.mvp,
            deaths: all.cs2.deaths,
            ..Self::new(all)
        }
    }

    pub fn siege(all: &AutoClips) -> Self {
        Self {
            kills: all.siege.kills.max(1) as usize,
            rounds: true,
            headshots: all.siege.headshots,
            ..Self::new(all)
        }
    }

    pub fn fortnite(all: &AutoClips) -> Self {
        Self {
            kills: all.fortnite.kills.max(1) as usize,
            knocks: all.fortnite.knocks,
            wins: all.fortnite.wins,
            kill: "elimination",
            ..Self::new(all)
        }
    }

    /// For loud moments, which are all worth one.
    pub fn other(all: &AutoClips) -> Self {
        Self::new(all)
    }
}

/// A clip that should be made.
#[derive(Clone, Debug, PartialEq)]
pub struct Highlight {
    pub from: i64,
    pub to: i64,
    pub title: String,
    pub weapon: Option<String>,
    /// Everything in it, with the words that players use.
    pub marks: Vec<(i64, String)>,
}

fn is_blade(weapon: &Option<String>) -> bool {
    weapon
        .as_deref()
        .is_some_and(|w| w == "Knife" || w == "Zeus")
}

/// The word for a moment in the list of a clip.
pub(crate) fn word(what: &What, kill: &str) -> String {
    match what {
        What::Kill { weapon, .. } if is_blade(weapon) => {
            format!("{} kill", weapon.as_deref().unwrap_or_default())
        }
        What::Kill { headshot: true, .. } => "Headshot".into(),
        What::Kill { .. } => {
            let mut letters = kill.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(letters).collect()
            })
        }
        What::Knock { .. } => "Knock".into(),
        What::Death => "Death".into(),
        What::Mvp => "MVP".into(),
        What::Victory => "Victory".into(),
        What::Loud => "Loud moment".into(),
    }
}

/// Which clips to make of a round, or of a stretch in a game without rounds.
pub fn highlights(happened: &[Happening], rules: &Rules) -> Vec<Highlight> {
    let mut all: Vec<&Happening> = happened.iter().collect();
    all.sort_by_key(|h| h.time);
    let kills: Vec<&Happening> = all
        .iter()
        .copied()
        .filter(|h| matches!(h.what, What::Kill { .. }))
        .collect();
    let best = all.iter().any(|h| h.what == What::Mvp) && rules.mvp;
    let mut wanted: Vec<&Happening> = Vec::new();

    // Kills that are worth it because there are several.
    let together = split(&kills, rules.join);
    let span = |part: &[&Happening]| {
        part.last()
            .zip(part.first())
            .map_or(0, |(a, b)| a.time - b.time)
    };
    let fits = |limit: i64| span(&kills) + rules.before + rules.after <= limit;
    // Kills of one round that belong together although there is a while between them.
    let mut whole = false;
    if rules.rounds && (kills.len() >= rules.kills || best && !kills.is_empty()) {
        let enough = |part: &&[&Happening]| part.len() >= rules.kills;
        if kills.len() >= 4 && fits(LONGEST)
            || !together.iter().any(|p| enough(&&p[..])) && fits(LONGEST / 2)
        {
            whole = true;
            wanted.extend(&kills);
        } else if together.iter().any(|p| enough(&&p[..])) {
            wanted.extend(together.iter().filter(|p| enough(&&p[..])).flatten());
        } else {
            wanted.extend(&kills);
        }
    } else if !rules.rounds {
        wanted.extend(together.iter().filter(|p| p.len() >= rules.kills).flatten());
    }
    // And moments that are worth it on their own.
    for h in &all {
        let alone = match &h.what {
            What::Kill { headshot, weapon } => {
                *headshot && rules.headshots || rules.knife && is_blade(weapon)
            }
            What::Knock { .. } => rules.knocks,
            What::Death => rules.deaths,
            // Without a kill, the bomb was it, and that is at the end of the round.
            What::Mvp => best && kills.is_empty(),
            What::Victory => rules.wins,
            What::Loud => true,
        };
        if alone && !wanted.iter().any(|w| std::ptr::eq(*w, *h)) {
            wanted.push(h);
        }
    }
    wanted.sort_by_key(|h| h.time);

    let gap = if whole { LONGEST } else { rules.join };
    let mut found: Vec<Highlight> = Vec::new();
    for part in split(&wanted, gap) {
        for part in shorten(&part, LONGEST - rules.before - rules.after) {
            let (Some(first), Some(last)) = (part.first(), part.last()) else {
                continue;
            };
            let (mut from, to) = (first.time - rules.before, last.time + rules.after);
            // Two clips never show the same seconds.
            if let Some(before) = found.last() {
                from = from.max(before.to).min(first.time - SECOND);
            }
            let inside: Vec<&Happening> = all
                .iter()
                .copied()
                .filter(|h| (from..=to).contains(&h.time))
                .collect();
            found.push(Highlight {
                from,
                to,
                title: title(&part, &inside, rules),
                weapon: weapon(&part),
                marks: inside
                    .iter()
                    .map(|h| (h.time, word(&h.what, rules.kill)))
                    .collect(),
            });
        }
    }
    found
}

/// Cuts a list where more than `gap` lies between two things.
fn split<'a>(all: &[&'a Happening], gap: i64) -> Vec<Vec<&'a Happening>> {
    let mut parts: Vec<Vec<&Happening>> = Vec::new();
    for h in all {
        match parts.last_mut() {
            Some(part) if part.last().is_some_and(|l| h.time - l.time <= gap) => part.push(h),
            _ => parts.push(vec![h]),
        }
    }
    parts
}

/// Cuts a list where it would get too long.
fn shorten<'a>(all: &[&'a Happening], longest: i64) -> Vec<Vec<&'a Happening>> {
    let mut parts: Vec<Vec<&Happening>> = Vec::new();
    for h in all {
        match parts.last_mut() {
            Some(part)
                if part
                    .first()
                    .is_some_and(|f| h.time - f.time <= longest.max(SECOND)) =>
            {
                part.push(h);
            }
            _ => parts.push(vec![h]),
        }
    }
    parts
}

fn title(part: &[&Happening], inside: &[&Happening], rules: &Rules) -> String {
    let kills = inside
        .iter()
        .filter(|h| matches!(h.what, What::Kill { .. }))
        .count();
    let won = inside.iter().any(|h| h.what == What::Victory);
    match kills {
        _ if won && kills > 0 => format!("Final {}", rules.kill),
        2 => format!("Double {}", rules.kill),
        3 => format!("Triple {}", rules.kill),
        4 => format!("Quad {}", rules.kill),
        5 if rules.rounds => "Ace".into(),
        n if n > 4 => format!("{n} {}s", rules.kill),
        _ => {
            // The one thing that this clip is about.
            let first = part
                .iter()
                .find(|h| matches!(h.what, What::Kill { .. }))
                .or(part.first());
            first.map_or_else(String::new, |h| word(&h.what, rules.kill))
        }
    }
}

/// The weapon of most kills.
fn weapon(part: &[&Happening]) -> Option<String> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for h in part {
        let (What::Kill {
            weapon: Some(name), ..
        }
        | What::Knock { weapon: Some(name) }) = &h.what
        else {
            continue;
        };
        match counts.iter_mut().find(|c| c.0 == name) {
            Some(count) => count.1 += 1,
            None => counts.push((name, 1)),
        }
    }
    let most = counts.iter().map(|c| c.1).max()?;
    counts.iter().find(|c| c.1 == most).map(|c| c.0.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kill(second: i64, headshot: bool, weapon: &str) -> Happening {
        Happening {
            time: second * SECOND,
            what: What::Kill {
                headshot,
                weapon: Some(weapon.into()),
            },
        }
    }

    fn at(second: i64, what: What) -> Happening {
        Happening {
            time: second * SECOND,
            what,
        }
    }

    fn found(happened: &[Happening], rules: &Rules) -> Vec<(i64, i64, String)> {
        highlights(happened, rules)
            .into_iter()
            .map(|h| (h.from / SECOND, h.to / SECOND, h.title))
            .collect()
    }

    fn cs2() -> Rules {
        Rules::cs2(&AutoClips::default(), true)
    }

    #[test]
    fn joins_kills_that_are_close_together() {
        let round = [
            kill(100, false, "AK-47"),
            kill(105, true, "AK-47"),
            kill(110, false, "Glock-18"),
        ];
        let all = highlights(&round, &cs2());
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].title, "Triple kill");
        assert_eq!(all[0].weapon.as_deref(), Some("AK-47"));
        assert_eq!((all[0].from, all[0].to), (92 * SECOND, 115 * SECOND));
        let marks: Vec<_> = all[0].marks.iter().map(|m| m.1.as_str()).collect();
        assert_eq!(marks, ["Kill", "Headshot", "Kill"]);
    }

    #[test]
    fn one_kill_is_not_enough() {
        assert!(found(&[kill(100, true, "AWP")], &cs2()).is_empty());
        let mut all = cs2();
        all.kills = 1;
        assert_eq!(
            found(&[kill(100, true, "AWP")], &all),
            [(92, 105, "Headshot".into())]
        );
    }

    #[test]
    fn counts_kills_of_the_whole_round() {
        // Two kills in one round count together, although there is a while between them.
        let round = [kill(100, false, "AWP"), kill(125, false, "AWP")];
        assert_eq!(found(&round, &cs2()), [(92, 130, "Double kill".into())]);
        // Too far apart for one clip.
        let round = [kill(100, false, "AWP"), kill(180, false, "AWP")];
        assert_eq!(
            found(&round, &cs2()),
            [(92, 105, "Kill".into()), (172, 185, "Kill".into())]
        );
        // The third one is on its own, and the first two are enough.
        let round = [
            kill(100, false, "AWP"),
            kill(103, false, "AWP"),
            kill(160, false, "AWP"),
        ];
        assert_eq!(found(&round, &cs2()), [(92, 108, "Double kill".into())]);
    }

    #[test]
    fn an_ace_is_one_clip() {
        let round = [100, 118, 130, 149, 170].map(|s| kill(s, false, "M4A4"));
        assert_eq!(found(&round, &cs2()), [(92, 175, "Ace".into())]);
        // Longer than any clip may be.
        let round = [100, 110, 118, 200, 210].map(|s| kill(s, false, "M4A4"));
        assert_eq!(
            found(&round, &cs2()),
            [
                (92, 123, "Triple kill".into()),
                (192, 215, "Double kill".into())
            ]
        );
    }

    #[test]
    fn some_moments_count_alone() {
        let round = [kill(100, false, "Knife"), at(130, What::Death)];
        assert_eq!(found(&round, &cs2()), [(92, 105, "Knife kill".into())]);
        let mut all = cs2();
        all.deaths = true;
        assert_eq!(
            found(&round, &all),
            [(92, 105, "Knife kill".into()), (122, 135, "Death".into())]
        );
        // The best of a round without a kill had the bomb.
        all.mvp = true;
        assert_eq!(found(&[at(90, What::Mvp)], &all), [(82, 95, "MVP".into())]);
        // With a kill, the kill is what people want to see.
        let round = [kill(100, false, "AWP"), at(140, What::Mvp)];
        assert_eq!(found(&round, &all), [(92, 105, "Kill".into())]);
    }

    #[test]
    fn games_without_rounds_only_look_at_what_is_close() {
        let rules = Rules::cs2(&AutoClips::default(), false);
        let all = [100, 104, 130, 160, 164, 168].map(|s| kill(s, false, "AK-47"));
        assert_eq!(
            found(&all, &rules),
            [
                (92, 109, "Double kill".into()),
                (152, 173, "Triple kill".into())
            ]
        );
    }

    #[test]
    fn a_victory_is_named_after_its_last_elimination() {
        let rules = Rules::fortnite(&AutoClips::default());
        let end = [kill(500, false, "Shotgun"), at(503, What::Victory)];
        assert_eq!(
            found(&end, &rules),
            [(492, 508, "Final elimination".into())]
        );
        assert_eq!(
            found(&[at(900, What::Victory)], &rules),
            [(892, 905, "Victory".into())]
        );
    }

    #[test]
    fn clips_never_overlap_and_never_get_too_long() {
        let rules = Rules::cs2(&AutoClips::default(), false);
        let all: Vec<_> = (0..40).map(|n| kill(100 + n * 6, false, "AK-47")).collect();
        let found = highlights(&all, &rules);
        assert!(found.len() > 2);
        for pair in found.windows(2) {
            assert!(pair[0].to <= pair[1].from + 2 * SECOND);
        }
        assert!(found.iter().all(|h| h.to - h.from <= LONGEST));
    }
}
