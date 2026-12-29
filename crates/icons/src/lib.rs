//! Icons from Phosphor (see `LICENSE-PHOSPHOR`), as SVG text. Names end in `-bold` or `-fill` for
//! the heavier versions, like "scissors", "scissors-bold" and "scissors-fill".

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

/// The picture with this name. It is 256 units wide and tall and uses `currentColor`.
pub fn svg(name: &str) -> Option<&'static str> {
    let index = ICONS.binary_search_by_key(&name, |icon| icon.0).ok()?;
    Some(ICONS[index].1)
}

/// Names of the solid pictures that work as stickers. Their pictures end in `-fill`.
pub fn stickers() -> &'static [&'static str] {
    STICKERS
}

/// The outlines of a picture, ready for a path parser. Each one is the `d` of an SVG path.
pub fn outlines(name: &str) -> Vec<&'static str> {
    let Some(svg) = svg(name) else {
        return Vec::new();
    };
    let after = svg.split(" d=\"").skip(1);
    after.filter_map(|rest| rest.split('"').next()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_icon() {
        assert!(ICONS.len() > 1000);
        for (name, picture) in ICONS {
            assert_eq!(svg(name), Some(*picture));
        }
        assert_eq!(svg("no such icon"), None);
    }

    #[test]
    fn stickers_have_outlines() {
        for name in stickers() {
            assert!(!outlines(&format!("{name}-fill")).is_empty(), "{name}");
        }
    }
}
