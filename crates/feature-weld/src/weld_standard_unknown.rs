//! Welds whose symbol standard this build does not know: one a newer version added, or a misspelled name. Such a
//! weld is built like any other and held to ISO limits; only its symbol is missing, which the user is told. Its
//! name is kept as it was read, whatever it is, for the version that knows it.

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::symbol_drawing::Convention;
use crate::weld::{SYMBOL_STANDARDS, WeldRecord, WeldSettings};

/// How much of a name is shown, in characters.
const SHOWN: usize = 60;

/// `symbol_standard`, a saved name, as it is shown where it is none of [`SYMBOL_STANDARDS`]: one line, each character
/// that is not plain text as U+FFFD, cut where it is long. None for a standard this build knows.
pub fn shown(symbol_standard: &str) -> Option<String> {
    if Convention::named(symbol_standard).is_ok() {
        return None;
    }
    let plain = |c: char| if solidcraft_geom::plain_text::is_plain_line(c.encode_utf8(&mut [0; 4])) { c } else { '\u{fffd}' };
    let mut shown: String = symbol_standard.chars().take(SHOWN).map(plain).collect();
    if symbol_standard.chars().nth(SHOWN).is_some() {
        shown.push('…');
    }
    Some(shown)
}

/// The standards of `welds` this build does not know, as they are [`shown`], and how many welds name each.
pub fn named(welds: &[WeldRecord]) -> BTreeMap<String, usize> {
    let mut named = BTreeMap::new();
    for name in welds.iter().filter_map(|weld| weld.settings.unknown_standard()) {
        *named.entry(name).or_default() += 1;
    }
    named
}

impl WeldSettings {
    /// Its symbol standard where this build does not know it, as it is [`shown`].
    pub fn unknown_standard(&self) -> Option<String> {
        shown(&self.symbol_standard)
    }

    /// These settings, in the first of [`SYMBOL_STANDARDS`] where this build does not know their own: to check the
    /// rest of them, and for the note saved with the weld, which says the same in every standard. Never to be drawn
    /// or saved.
    pub fn as_known(&self) -> Cow<'_, Self> {
        match SYMBOL_STANDARDS.first() {
            Some(first) if self.unknown_standard().is_some() => Cow::Owned(Self { symbol_standard: (*first).to_owned(), ..self.clone() }),
            _ => Cow::Borrowed(self),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name is shown on one line and cut; what is read as known differs in the standard alone.
    #[test]
    fn an_unknown_standard_is_shown_plain_and_cut() {
        for name in SYMBOL_STANDARDS {
            assert_eq!(shown(name), None, "{name}");
        }
        let (sixty, long) = ("x".repeat(60), "x".repeat(1_000_000));
        for (name, want) in [
            ("", String::new()),
            ("jis_z_9999", "jis_z_9999".to_owned()),
            ("a\r\n\u{0}\u{202e}b", "a\u{fffd}\u{fffd}\u{fffd}\u{fffd}b".to_owned()),
            (sixty.as_str(), sixty.clone()),
            (long.as_str(), format!("{sixty}…")),
        ] {
            assert_eq!(shown(name), Some(want));
        }
        let weld = WeldSettings { symbol_standard: "jis_z_9999".into(), all_around: true, ..WeldSettings::default() };
        let known = weld.as_known();
        assert_eq!((known.symbol_standard.as_str(), known.all_around), (SYMBOL_STANDARDS[0], true));
        assert_eq!(*known.as_known(), *known);
    }
}
