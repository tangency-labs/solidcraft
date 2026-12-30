//! Sketch profiles picked by their place in the list (`{"type": "indices"}`) in designs from before
//! 0.62.0 (#19163): which of them the open says to check.
//!
//! As such a design is read, its picks get the places their profiles have now ([`numbers_now`]). Of
//! profiles of one size, such as the pieces where equal circles cross a larger one, only rounding
//! decided the order then, and for two kinds it can't be worked out for certain:
//! - Profiles with a corner between arcs of different circles. Such a corner comes from sines and
//!   arctangents, which 0.63 and before took from the system, so its last digits, and with them the
//!   order, differed between systems: one number meant one area on Linux and another on Windows.
//! - Profiles older builds gave another area yet ([`area_differed`]).
//!
//! Such a pick gets the place it most likely had, and the design lists its feature
//! ([`crate::Document::unsure_picks`]). It goes by run of profiles of one size
//! ([`solidcraft_sketch::runs_of_one_size`]): only those trade places with each other, so a pick with no
//! other profile of its size, or of all of them together, is told whatever they are.

use std::collections::BTreeMap;
use std::ops::Range;

use cad_values::Seg2;
use solidcraft_sketch::Profile;

use crate::ProfileSel;

/// The last format of a build that could end a free curve another one cuts in a straight chord
/// (#18415, made while 59 was the next format).
const LAST_CUT_CURVES_ENDED_IN_CHORDS: u32 = 59;
/// The last format of a build that put the corner between two arcs where their circles cross (#16607).
const LAST_ARCS_MET_WHERE_CIRCLES_CROSS: u32 = 55;

/// For each number a profile of `sketch` had in a build that saved format `version`, its number today.
pub(crate) fn numbers_now(sketch: &solidcraft_sketch::Sketch, version: u32) -> Vec<usize> {
    if version <= LAST_ARCS_MET_WHERE_CIRCLES_CROSS {
        solidcraft_sketch::profile_numbers_up_to_0_41(sketch)
    } else {
        solidcraft_sketch::profile_numbers_up_to_0_61(sketch)
    }
}

/// Whether two arcs of different circles meet in the boundary of `profile`.
fn arcs_meet(profile: &Profile) -> bool {
    let meet = |(a, b): (&Seg2, &Seg2)| matches!((a, b), (Seg2::Arc { center: c, radius: r, .. }, Seg2::Arc { center: d, radius: q, .. }) if c != d || r != q);
    let region = &profile.region;
    std::iter::once(&region.outer).chain(&region.holes).any(|l| l.segs.iter().zip(l.segs.iter().cycle().skip(1)).any(meet))
}

/// Whether a build that saved format `version` may have given `profile` another area than this one does.
fn area_differed(profile: &Profile, version: u32) -> bool {
    let region = &profile.region;
    let free = |s: &Seg2| matches!(s, Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. });
    version <= LAST_CUT_CURVES_ENDED_IN_CHORDS && std::iter::once(&region.outer).chain(&region.holes).any(|l| l.segs.iter().any(free))
        || version <= LAST_ARCS_MET_WHERE_CIRCLES_CROSS && arcs_meet(profile)
}

/// Whether `sel` picks some of a run of `unsure` by place, but not all of it: picked together, their order
/// says nothing. The picks of a mixed selection are built together, so they count as one.
fn is_unsure(sel: &ProfileSel, unsure: &[Range<usize>]) -> bool {
    fn picks(sel: &ProfileSel, place: usize) -> bool {
        match sel {
            ProfileSel::Indices { indices } => indices.contains(&place),
            ProfileSel::Mixed { picks: all } => all.iter().any(|pick| picks(pick, place)),
            _ => false,
        }
    }
    unsure.iter().any(|run| {
        let picked = run.clone().filter(|place| picks(sel, *place)).count();
        picked > 0 && picked < run.len()
    })
}

/// The runs of profiles of `sketch` whose order in a build that saved format `version` can't be told.
pub(crate) fn unsure_runs(sketch: &solidcraft_sketch::Sketch, version: u32) -> Vec<Range<usize>> {
    let profiles = solidcraft_sketch::find_profiles(sketch);
    let mut runs = solidcraft_sketch::runs_of_one_size(sketch, &profiles);
    runs.retain(|run| profiles.get(run.clone()).is_some_and(|of_one_size| of_one_size.iter().any(|p| arcs_meet(p) || area_differed(p, version))));
    runs
}

/// The features with one of `picks`, already in the places of today, of a profile in an unsure run of its sketch.
pub(crate) fn unsure_picks<'a>(picks: impl Iterator<Item = (u64, u64, &'a ProfileSel)>, runs: &BTreeMap<u64, Vec<Range<usize>>>) -> Vec<u64> {
    let mut unsure: Vec<u64> =
        picks.filter(|(_, sketch, pick)| runs.get(sketch).is_some_and(|runs| is_unsure(pick, runs))).map(|(feature, ..)| feature).collect();
    unsure.dedup();
    unsure
}

/// The words after the name of the one step, and after those of several, in [`check_picks_message`].
const CHECK_PICK: &str = ": check which area it uses: it may not be the same one as before. This design was saved by an old version that numbered areas of equal size differently.";
const CHECK_PICKS: &str = ": check which areas these steps use: they may not be the same ones as before. This design was saved by an old version that numbered areas of equal size differently.";

/// How many steps [`PicksToCheck::short`] names.
const NAMED: usize = 3;

/// `name` between backticks, as Markdown quotes text that has some itself: between more of them in a row than
/// it has anywhere, and a space inside where it starts or ends with one. So any name can be read back.
fn quoted(name: &str) -> String {
    let longest = name.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let marks = "`".repeat(longest + 1);
    let space = if name.starts_with('`') || name.ends_with('`') { " " } else { "" };
    format!("{marks}{space}{name}{space}{marks}")
}

/// The name [`quoted`] at the start of `text`, and what follows it.
fn read_quoted(text: &str) -> Option<(&str, &str)> {
    let marks = |text: &str| text.len() - text.trim_start_matches('`').len();
    let around = marks(text);
    let inside = text.get(around..).filter(|_| around > 0)?;
    let mut from = 0;
    loop {
        let end = from + inside.get(from..)?.find('`')?;
        from = end + marks(inside.get(end..)?);
        if from - end == around {
            let name = inside.get(..end)?;
            let spaced = name.strip_prefix(' ').and_then(|name| name.strip_suffix(' '));
            let spaced = spaced.filter(|name| name.starts_with('`') || name.ends_with('`'));
            return Some((spaced.unwrap_or(name), inside.get(from..)?));
        }
    }
}

/// The steps with a pick that may mean another profile than it did ([`crate::Document::unsure_picks`]), as the one
/// message an open says of them names them.
#[derive(Debug, PartialEq, Eq)]
pub struct PicksToCheck<'a> {
    pub steps: Vec<&'a str>,
    /// How many more there are than `steps`.
    pub more: usize,
}

impl<'a> PicksToCheck<'a> {
    /// The steps a message is about, if it is one of these.
    pub fn read(message: &'a str) -> Option<Self> {
        let (first, mut rest) = read_quoted(message.strip_suffix(CHECK_PICK).or_else(|| message.strip_suffix(CHECK_PICKS))?)?;
        let mut steps = vec![first];
        while let Some(next) = rest.strip_prefix(", ") {
            let (step, after) = read_quoted(next)?;
            steps.push(step);
            rest = after;
        }
        let more = if rest.is_empty() { 0 } else { rest.strip_prefix(" and ")?.strip_suffix(" more")?.parse().ok()? };
        Some(PicksToCheck { steps, more })
    }

    /// [`Self::read`] of a message that may have the name of a placed design before it (`Plate: `), with that.
    pub fn read_of_design(message: &'a str) -> Option<(&'a str, Self)> {
        let starts = std::iter::once(0).chain(message.match_indices(": `").map(|(at, _)| at + 2));
        starts.filter_map(|at| message.split_at_checked(at)).find_map(|(design, said)| Some((design, Self::read(said)?)))
    }

    /// These with only the first few by name, where there is little room.
    #[must_use]
    pub fn short(mut self) -> Self {
        self.more += self.steps.len().saturating_sub(NAMED);
        self.steps.truncate(NAMED);
        self
    }

    pub fn message(&self) -> String {
        let named = self.steps.iter().map(|step| quoted(step)).collect::<Vec<_>>().join(", ");
        match self.more {
            0 if self.steps.len() == 1 => format!("{named}{CHECK_PICK}"),
            0 => format!("{named}{CHECK_PICKS}"),
            more => format!("{named} and {more} more{CHECK_PICKS}"),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// How many steps of `equal-areas-0.49.1.sc` (see `old_area_picks_tests.rs`), as if saved in `format`, are
    /// to be checked.
    fn to_check(format: u32) -> usize {
        let saved = include_str!("../../engine/src/tests/fixtures/equal-areas-0.49.1.sc");
        assert!(saved.contains(r#""format":"solidcraft/68""#));
        crate::format::read(&saved.replacen("solidcraft/68", &format!("solidcraft/{format}"), 1)).unwrap().unsure_picks.len()
    }

    #[test]
    fn the_format_a_design_was_saved_in_decides_what_is_checked() {
        // 34 pieces where circles cross; 16 lobes of four pairs of ellipses and four of the pair with holes.
        for (format, unsure) in [(88, 34), (60, 34), (59, 54), (55, 54), (89, 0)] {
            assert_eq!(to_check(format), unsure, "{format}");
        }
    }

    #[test]
    fn a_pick_of_a_whole_run_is_told_and_one_of_a_part_is_not() {
        let by_place = |indices: &[usize]| ProfileSel::Indices { indices: indices.to_vec() };
        let runs = [3..5, 5..8];
        for (pick, unsure) in [(&[0, 1, 9][..], false), (&[3, 4], false), (&[4], true), (&[3, 4, 6], true), (&[7, 5, 6], false)] {
            assert_eq!(is_unsure(&by_place(pick), &runs), unsure, "{pick:?}");
        }
        assert!(is_unsure(&ProfileSel::Mixed { picks: vec![ProfileSel::All, by_place(&[6])] }, &runs));
        assert!(!is_unsure(&ProfileSel::Mixed { picks: vec![ProfileSel::All, by_place(&[3, 4])] }, &runs));
        // The picks of a mixed selection are built together: a run they share out among them is picked whole.
        assert!(!is_unsure(&ProfileSel::Mixed { picks: vec![by_place(&[4]), ProfileSel::All, by_place(&[3])] }, &runs));
        assert!(is_unsure(&ProfileSel::Mixed { picks: vec![by_place(&[4, 5]), by_place(&[3, 7])] }, &runs));
    }

    #[test]
    fn the_message_gives_its_steps_back() {
        let odd = "a `b`: check which area it uses. c";
        for steps in [vec!["Extrude2"], vec![odd], vec!["Extrude2", odd, "3", "4", "5"]] {
            let all = PicksToCheck { steps, more: 0 };
            let message = all.message();
            assert_eq!(PicksToCheck::read(&message), Some(all));
        }
        // Names that read like the words between names, and with backticks at their ends.
        for name in ["Extrude1`, `Extrude2", "A``, ``B", "A` and 2 more", "`", "`A", "A``"] {
            for (steps, more) in [(vec![name], 0), (vec![name, "Extrude3", name], 0), (vec!["Extrude3", name], 2)] {
                let all = PicksToCheck { steps, more };
                let message = all.message();
                assert_eq!(PicksToCheck::read(&message), Some(all), "{message}");
            }
        }
        assert_eq!(PicksToCheck::read("`Extrude2` failed"), None);
    }

    #[test]
    fn the_short_message_names_three_steps_and_counts_the_rest() {
        let steps: Vec<String> = (1..=228).map(|n| format!("Extrude{n}")).collect();
        let short = PicksToCheck { steps: steps.iter().map(String::as_str).collect(), more: 0 }.short();
        let message = short.message();
        assert!(message.starts_with("`Extrude1`, `Extrude2`, `Extrude3` and 225 more: check which areas"), "{message}");
        assert_eq!(PicksToCheck::read(&message), Some(short));
        let three = PicksToCheck { steps: vec!["A", "B", "C"], more: 0 };
        assert_eq!(PicksToCheck { steps: vec!["A", "B", "C"], more: 0 }.short(), three);
    }
}
