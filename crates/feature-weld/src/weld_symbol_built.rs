//! The symbol and the weld list say what is built (AlexanderMech, 22 Dec: "a3.8, the size drawn"): a
//! size made smaller to fit, a foot not welded all the way round, lengths laid other than asked.
//! Read from what the builder told of its beads; the weld's own settings keep what was asked.

use std::collections::BTreeMap;

use crate::symbol_drawing::{Size, Weld, to_step};
use crate::weld::{FLARE_GROOVES, WeldOtherSide, WeldPick, WeldSettings, WeldSpans};
use crate::weld_build::sized::{NAMED, ON_SOME};
use crate::weld_build::{BuiltWeld, FAR_SIDE_IS_ARROW_SIDE, ONE_BEAD, SizeFit, TOUCH, Told, WeldNotice};
use crate::weld_fillet::{FilletNotice, PlacedSection};
use crate::weld_stud::StudNotice;
use crate::weld_symbol_by_hand::SymbolByHand;
use crate::weld_tolerance::Family;

/// What the user is told with a size made smaller (AlexanderMech, 22 Dec).
const SYMBOL_SHOWS: &str = "The symbol shows the size drawn; you can change it in the symbol editor.";
/// The same of a weld melted through its sheets, whose size is the one where they meet; said before
/// [`SYMBOL_SHOWS`] or [`SYMBOL_KEEPS`], which are swapped for each other ([`SymbolByHand::note`]).
const ON_THE_FACE: &str = "That is the width on the face; the size drawn for the symbol is the one where the sheets meet.";
/// The same where the size on the symbol is set by hand.
const SYMBOL_KEEPS: &str = "The symbol keeps the size set on it by hand.";
/// The same of a weld whose runs are of several sizes, after those ([`WeldSettings::runs_in_words`]).
const RUNS_SHOW: &str = " Each has a symbol of its own; while the weld is open in the Weld panel one symbol shows the smallest size.";

/// A fillet's, a seam's or a spot's `size` as the user is told of it: "a 1.41 mm".
fn size_words(by_leg: bool, size: &BTreeMap<String, f64>) -> Option<String> {
    match (size.get("z1"), size.get("z2"), size.get(if by_leg { "z" } else { "a" })) {
        (Some(z1), Some(z2), _) => Some(format!("legs {z1:.2} mm and {z2:.2} mm")),
        (None, None, Some(value)) => Some(format!("{} {value:.2} mm", if by_leg { "z" } else { "a" })),
        _ => ["w", "d"].into_iter().find_map(|key| size.get(key).map(|wide| format!("{key} {wide:.2} mm"))),
    }
}

impl SymbolByHand {
    /// `note`, one of [`WeldSettings::notices_in_words`] told before these values were set or cleared, with
    /// what it says of the symbol as they are now: the weld is not built again for its symbol.
    pub fn note(&self, note: &str) -> String {
        let (was, now) = if self.sets_size() { (SYMBOL_SHOWS, SYMBOL_KEEPS) } else { (SYMBOL_KEEPS, SYMBOL_SHOWS) };
        // (one symbol then, with the size set)
        let note = if self.sets_size() { note.replace(RUNS_SHOW, "") } else { note.to_owned() };
        note.replace(was, now)
    }
}

/// Which sides `notice`, of a size made smaller, was told of: the arrow side, the other side
/// ([`WeldNotice::SideSizes`]). Both where that is not told, as of one bead that is both.
fn sides_told(notice: &WeldNotice, notices: &[WeldNotice]) -> [bool; 2] {
    let mut on = [false; 2];
    for n in notices {
        if let WeldNotice::SideSizes { arrow, other } = n {
            on[0] |= arrow.contains(notice);
            on[1] |= other.contains(notice);
        }
    }
    if on == [false; 2] { [true; 2] } else { on }
}

/// A row's lengths along its path as they are built: the ones left out not, overlapping ones as one.
fn laid(row: &[PlacedSection]) -> Vec<[f64; 2]> {
    let mut spans: Vec<[f64; 2]> =
        row.iter().filter(|l| !l.skip).map(|l| [l.along[0].min(l.along[1]), l.along[0].max(l.along[1])]).filter(|[a, b]| b - a > TOUCH).collect();
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out: Vec<[f64; 2]> = Vec::new();
    for [from, to] in spans {
        match out.last_mut() {
            Some(last) if from <= last[1] => last[1] = last[1].max(to),
            _ => out.push([from, to]),
        }
    }
    out
}

/// `row` as one count, length and pitch; `None` where its lengths or their pitches differ.
fn even(row: &[[f64; 2]]) -> Option<WeldSpans> {
    let near = |a: f64, b: f64| (a - b).abs() <= TOUCH;
    let first = row.first()?;
    let length_mm = first[1] - first[0];
    let pitch_mm = row.get(1).map_or(0.0, |second| second[0] - first[0]);
    let same = row.iter().all(|[a, b]| near(b - a, length_mm)) && row.windows(2).all(|w| matches!(w, [a, b] if near(b[0] - a[0], pitch_mm)));
    same.then_some(WeldSpans { count: u32::try_from(row.len()).ok()?, length_mm, pitch_mm })
}

/// [`even`], but for a last length that may be shorter, cut where the joint ends: how long that one is beside it.
fn even_but_last(row: &[[f64; 2]]) -> Option<(WeldSpans, Option<f64>)> {
    if let Some(all) = even(row) {
        return Some((all, None));
    }
    let [rest @ .., last] = row else { return None };
    let one = even(rest)?;
    let (pitch_mm, cut) = (last[0] - rest.last()?[0], last[1] - last[0]);
    let in_row = one.count < 2 || (pitch_mm - one.pitch_mm).abs() <= TOUCH;
    (in_row && cut < one.length_mm).then(|| (WeldSpans { count: one.count + 1, pitch_mm, ..one }, Some(cut)))
}

/// Whether two rows are laid alike.
fn alike(a: &WeldSpans, b: &WeldSpans) -> bool {
    a.count == b.count && (a.length_mm - b.length_mm).abs() <= TOUCH && (a.count < 2 || (a.pitch_mm - b.pitch_mm).abs() <= TOUCH)
}

/// `size` with its throat with penetration (s) as deep as it is built, where the builder told that the
/// parts do not hold the one asked: the least of several joints or sides, none where none fits.
fn penetration_built(size: &mut BTreeMap<String, f64>, notices: &[WeldNotice], round: impl Fn(f64) -> f64) {
    let Some(&s) = size.get("s") else { return };
    let held = notices.iter().filter_map(|n| match n {
        WeldNotice::PenetrationHeld { asked, built, .. } if (asked - s).abs() <= TOUCH => Some(built.unwrap_or(0.0)),
        _ => None,
    });
    match held.reduce(f64::min) {
        Some(deep) if deep > 0.0 => size.insert("s".to_owned(), round(deep)),
        Some(_) => size.remove("s"),
        None => None,
    };
}

/// `size` with its face as high, or as deep, as it is laid, where the builder told that the one asked does not fit: the
/// least of several joints; none where it is laid flat.
fn face_built(size: &mut BTreeMap<String, f64>, notices: &[WeldNotice], round: impl Fn(f64) -> f64) {
    let Some(&h) = size.get("h") else { return };
    let laid = notices.iter().filter_map(|n| match n {
        WeldNotice::FaceHeightReduced { asked, height: laid } | WeldNotice::FaceDepthReduced { asked, depth: laid } if (asked - h).abs() <= TOUCH => {
            Some(*laid)
        }
        _ => None,
    });
    match laid.reduce(f64::min) {
        Some(laid) if laid > 0.0 => size.insert("h".to_owned(), round(laid).min(h)),
        Some(_) => size.remove("h"),
        None => None,
    };
}

/// How many tacks `notices` place on the arrow side, or on the other side of a weld of its own there (`behind`).
fn tacks_placed(notices: &[WeldNotice], behind: bool) -> Option<usize> {
    let sections = notices.iter().filter_map(|n| if let WeldNotice::Sections { sections, .. } = n { Some(sections) } else { None });
    Some(sections.flatten().filter(|tack| tack.other_side == behind && !tack.skip).count()).filter(|n| *n > 0)
}

/// Whether a butt weld's side of these settings is a flare with a depth.
fn flare_sized(weld_type: &str, groove: &str, size: &BTreeMap<String, f64>) -> bool {
    weld_type == "butt" && FLARE_GROOVES.contains(&groove) && size.contains_key("s")
}

/// Whether one count, length and pitch says all the `rows` told ([`WeldSettings::rows_laid`]).
fn one_row(rows: &[(bool, Vec<[f64; 2]>)]) -> bool {
    let mut all = rows.iter().map(|(_, row)| even(row));
    let Some(first) = all.next() else { return true };
    first.is_some_and(|first| all.all(|row| row.is_some_and(|row| alike(&row, &first))))
}

/// How many lengths each side has, and how long they are together: the arrow side (or the only one),
/// then the other.
type Uneven = [(usize, f64); 2];

impl WeldSettings {
    /// The rows of an intermittent weld as `notices` tell them, where no one count, length and pitch
    /// says them all. A row that a hole or a notch cuts is told as asked, and stays so on the symbol (AlexanderMech, 24 Dec
    /// 2026: "The row as you asked"); the notice and the weld list have the length laid. One that the joint's end cuts too
    /// is no such row: what is laid of it.
    fn uneven_rows(&self, notices: &[WeldNotice]) -> Option<Uneven> {
        // (so do the lengths left where pieces of the path are left out: each side by itself, a notch in them too)
        if self.other_row().is_none()
            && let Some(laid) = crate::weld_build::pieces_laid(notices)
        {
            return Some(laid);
        }
        let rows = self.rows_laid(notices);
        if self.spans.is_some() && one_row(&rows) {
            return None;
        }
        if let Some(cut) = self.lengths_cut(notices) {
            return Some(cut);
        }
        if rows.is_empty() {
            return None;
        }
        let side = |second: bool| {
            let of = rows.iter().filter(|(other, _)| *other == second).flat_map(|(_, row)| row);
            of.fold((0_usize, 0.0_f64), |(n, all), [a, b]| (n + 1, all + b - a))
        };
        let [arrow, other] = [side(false), side(true)];
        // (one row told: it is both)
        Some(match (arrow.0, other.0) {
            (0, _) => [other; 2],
            (_, 0) => [arrow; 2],
            _ => [arrow, other],
        })
    }

    /// The arrow side's row and the other's of a staggered weld as built, where one count, length and pitch does
    /// not say both: the other side starts half a pitch on, so its last length often does not fit or is cut, and
    /// ISO 2553:2019 5.3.2.3 has the dimensions on both sides. Each with its cut last length, rounded as
    /// [`Self::as_built`] does. `None` where a side has no one row.
    fn staggered_rows(&self, notices: &[WeldNotice], mm_per_unit: f64) -> Option<[(WeldSpans, Option<f64>); 2]> {
        let asked = self.spans.as_ref().filter(|_| self.staggered && self.both_sides && self.other_side.is_none())?;
        let rows = self.rows_laid(notices);
        let side = |second: bool| {
            let mut own = rows.iter().filter(|(other, _)| *other == second).map(|(_, row)| even_but_last(row));
            let (first, cut) = own.next()??;
            let same = |row: Option<(WeldSpans, Option<f64>)>| {
                row.is_some_and(|(row, last)| alike(&row, &first) && (last.unwrap_or(0.0) - cut.unwrap_or(0.0)).abs() <= TOUCH)
            };
            own.all(same).then_some((first, cut))
        };
        let [arrow, other] = [side(false)?, side(true)?];
        if arrow.1.is_none() && other.1.is_none() && alike(&arrow.0, &other.0) {
            return None;
        }
        let round = |v: f64| to_step(v, self.size_step(mm_per_unit));
        // (as it was typed where it is built so)
        let told = |built: f64, asked: f64| if (built - asked).abs() <= TOUCH { asked } else { round(built) };
        Some([arrow, other].map(|(row, cut)| {
            let length_mm = told(row.length_mm, asked.length_mm);
            let pitch_mm = if row.count < 2 { asked.pitch_mm.max(length_mm) } else { told(row.pitch_mm, asked.pitch_mm) };
            (WeldSpans { count: row.count, length_mm, pitch_mm }, cut.map(round))
        }))
    }

    /// What a hole or a notch leaves of a From/To or of intermittent lengths, where the builder told that it takes some of
    /// them (W587): the row told is the one asked, the notch in it. `None` where it takes none, and where one side of two
    /// is cut, which is not told by side.
    fn lengths_cut(&self, notices: &[WeldNotice]) -> Option<Uneven> {
        if (self.spans.is_none() && self.extent.is_none()) || self.other_row().is_some() {
            return None;
        }
        let two = self.both_sides && (self.weld_type == "fillet" || self.other_side.is_some() || self.staggered_butt());
        let mut beads: Vec<(usize, f64)> =
            notices.iter().filter_map(|n| if let WeldNotice::BeadsLaid { beads, length } = n { Some((*beads, *length)) } else { None }).collect();
        // (a groove filled from both its sides tells the one path from each)
        if !two {
            beads.truncate(1);
        }
        let stops = notices.iter().filter_map(|n| match n {
            WeldNotice::Fillet(FilletNotice::StopsAtGap { stretches, length, .. }) => Some((*stretches, *length)),
            _ => None,
        });
        let cut: Vec<(usize, f64)> = stops.chain(beads).collect();
        match cut[..] {
            [] => None,
            [arrow, other] if two => Some([arrow, other]),
            _ if two => None,
            _ => Some([cut.iter().fold((0, 0.0), |(n, all), one| (n + one.0, all + one.1)); 2]),
        }
    }

    /// Each row told, whether it is the other side's, and its lengths as built.
    fn rows_laid(&self, notices: &[WeldNotice]) -> Vec<(bool, Vec<[f64; 2]>)> {
        // (each side's own lengths: [`Self::own_rows_built`])
        if self.spans.is_none() || self.other_row().is_some() {
            return Vec::new();
        }
        let row = |n: &WeldNotice| match n {
            WeldNotice::Sections { sections, .. } => Some((sections.first()?.other_side, laid(sections))).filter(|(_, row)| !row.is_empty()),
            _ => None,
        };
        notices.iter().filter_map(row).collect()
    }

    /// `size` with the depth `s` a flare groove is filled to, where its builder told: never more than that. One filled
    /// whole has it too: ISO 2553:2019 5.4.4 wants every flare dimensioned. In an AWS document the number in brackets is
    /// the weld size (AWS A2.4:2012 7.2.6), less than the depth filled (D7.2.10): a depth asked that is past it becomes
    /// that size, and one filled whole gets it, untold (AlexanderMech, 24 Dec 2026): with no number the symbol would ask for
    /// complete joint penetration (D7.2.2).
    fn flare_built(&self, size: &mut BTreeMap<String, f64>, notices: &[WeldNotice], round: impl Fn(f64) -> f64) {
        if self.weld_type != "butt" || !FLARE_GROOVES.contains(&self.groove.as_str()) {
            return;
        }
        let deep = notices.iter().filter_map(|n| if let WeldNotice::FlareDepth { built, .. } = n { Some(*built) } else { None });
        let Some(deep) = deep.reduce(f64::min) else { return };
        let aws = Family::of(&self.symbol_standard) == Family::Aws;
        let written = match size.get("s") {
            Some(asked) => *asked > deep + TOUCH,
            None => true,
        };
        if written {
            size.insert("s".to_owned(), round(if aws { self.flare_size_aws(deep, notices) } else { deep }));
        }
    }

    /// The effective size of a flare groove filled `deep`, down to where its rounds come nearest, as AWS D1.1:2025 4.5.1.4
    /// and Table 4.1 count it: a share of the round's radius, of two the smaller, by the welding process (its ISO 4063
    /// number, ISO 4063:2023 Table C.1). The least share where the weld names no process of the table. A hollow face is not
    /// filled flush: how far it lies under that is taken off, as 4.5.1.4 asks of an underfill.
    /// A rectangular tube's corner counts as twice its wall there, whatever radius it is modelled with.
    fn flare_size_aws(&self, deep: f64, notices: &[WeldNotice]) -> f64 {
        let read =
            notices.iter().filter_map(|n| if let WeldNotice::FlareRadius { smaller, under, .. } = n { Some((*smaller, *under)) } else { None });
        let (radius, under) = read.reduce(|(radius, under), (r, u)| (radius.min(r), under.max(u))).unwrap_or((deep, 0.0));
        let process = self.process.as_deref().unwrap_or_default();
        let (number, variant) = process.split_once('-').unwrap_or((process, ""));
        let [bevel, v] = match number {
            "111" | "114" => [5.0 / 16.0, 5.0 / 8.0],
            // (but short-circuiting, variant D: note a of the table)
            "13" | "131" | "132" | "133" | "135" | "136" | "138" if variant != "D" => [5.0 / 8.0, 3.0 / 4.0],
            _ => [5.0 / 16.0, 1.0 / 2.0],
        };
        let share = if self.groove == "flare_v" { v } else { bevel };
        (radius * share - under).max(0.0)
    }

    /// What the user is told of the AWS symbol of a flare filled `deep` (of one side, by its `notices`) where the depth asked
    /// was too much: that its number is a weld size. Of one filled whole nothing is told.
    fn flare_in_words(&self, deep: f64, notices: &[WeldNotice]) -> String {
        let size = self.flare_size_aws(deep, notices);
        let hollow = notices.iter().any(|n| matches!(n, WeldNotice::FlareRadius { under, .. } if *under > 0.0));
        let less = if hollow { ", less the hollow of its face" } else { "" };
        let counts = format!("AWS D1.1:2025 Table 4.1 counts {size:.2} mm here{less}, by the welding process, or the least of all where none is set");
        format!("The number in its AWS symbol is the weld size, which is less than that depth: {counts}. Type the size of your procedure.")
    }

    /// The fillet's sizes as its beads were drawn, each `round`ed, where the builder told it made
    /// them smaller; else as they are. The smallest of several joints: never more than is there.
    /// `notices`: one side's alone ([`Self::side_built`]).
    fn sizes_drawn(&self, notices: &[WeldNotice], round: impl Fn(f64) -> f64) -> BTreeMap<String, f64> {
        let mut size = self.size.clone();
        penetration_built(&mut size, notices, &round);
        self.flare_built(&mut size, notices, &round);
        // (a plug's face: [`Self::as_built`])
        if self.weld_type != "plug" {
            face_built(&mut size, notices, &round);
        }
        // (a fusion seam or spot in a hollow, as wide as fits there)
        let wide = match self.weld_type.as_str() {
            "seam" => Some("w"),
            "spot" => Some("d"),
            _ => None,
        };
        if let Some(key) = wide {
            let held = notices.iter().filter_map(|n| if let WeldNotice::SizeReduced { share } = n { Some(*share) } else { None });
            if let (Some(share), Some(w)) = (held.reduce(f64::min), size.get_mut(key)) {
                *w = round(share * *w);
            }
            // (melted through its sheets: the size where they meet, the least of several)
            let faying = notices.iter().filter_map(|n| if let WeldNotice::FayingSize { size } = n { Some(*size) } else { None });
            if let (Some(least), Some(w)) = (faying.reduce(f64::min), size.get_mut(key)) {
                *w = round(least);
            }
        }
        // (a stud picked by its own part has that part's diameter; of several studs the thinnest)
        let stud = notices.iter().filter_map(|n| match n {
            WeldNotice::Stud(StudNotice::Size { diameter }) if self.weld_type == "stud" => Some(*diameter),
            _ => None,
        });
        if let Some(d) = stud.reduce(f64::min)
            && size.get("d").is_none_or(|asked| (asked - d).abs() > TOUCH)
        {
            size.insert("d".to_owned(), d);
        }
        if self.weld_type != "fillet" {
            return size;
        }
        let unequal = size.contains_key("z1") || size.contains_key("z2");
        let share = |of: fn(&WeldNotice) -> Option<f64>| notices.iter().filter_map(of).filter(|s| *s > 0.0 && *s < 1.0).fold(1.0, f64::min);
        let whole = share(|n| if let WeldNotice::SizeReduced { share } = n { Some(*share) } else { None });
        let leg = share(|n| if let WeldNotice::LegCapped { asked, legs, .. } = n { Some(legs / asked) } else { None });
        // a concave face's dip is no part of the leg's share: the leg is √2 (a + h)
        let dip = if self.face == "concave" { self.size.get("h").copied().unwrap_or(0.0) } else { 0.0 };
        let throat = |size: &BTreeMap<String, f64>| size.get("a").copied().or_else(|| size.get("z").map(|z| z * std::f64::consts::FRAC_1_SQRT_2));
        let asked = throat(&size);
        for key in ["a", "z", "z1", "z2"] {
            let Some(value) = size.get_mut(key) else { continue };
            let capped = match key {
                // (of two unequal legs, the one told)
                "z1" | "z2" => notices
                    .iter()
                    .filter_map(|n| match n {
                        WeldNotice::LegCapped { asked, legs, .. } if (asked - *value).abs() <= TOUCH => Some(*legs),
                        _ => None,
                    })
                    .fold(*value, f64::min),
                _ if unequal => *value,
                "a" => leg * (*value + dip) - dip,
                _ => leg * *value,
            };
            let drawn = capped.min(whole * *value);
            if drawn < *value - 1e-9 && drawn > 0.0 {
                *value = round(drawn);
            }
        }
        // a throat with penetration stays as far past the throat
        if let (Some(before), Some(after)) = (asked, throat(&size))
            && let Some(s) = size.get_mut("s")
        {
            *s -= before - after;
        }
        size
    }

    /// The sizes of one side, the `other` one or the arrow side (or the only one), as its own beads were
    /// drawn ([`Self::sizes_drawn`]).
    fn side_built(&self, other: bool, notices: &[WeldNotice], round: impl Fn(f64) -> f64) -> BTreeMap<String, f64> {
        let told: Vec<WeldNotice> =
            notices.iter().filter(|n| (n.of_size() || n.of_face()) && sides_told(n, notices)[usize::from(other)]).cloned().collect();
        match self.sides_apart() {
            Some((_, behind)) if other => behind.sizes_drawn(&told, round),
            Some((arrow, _)) => arrow.sizes_drawn(&told, round),
            None => self.sizes_drawn(&told, round),
        }
    }

    /// [`Self::side_built`] of the arrow side, or the only one.
    fn sizes_built(&self, notices: &[WeldNotice], round: impl Fn(f64) -> f64) -> BTreeMap<String, f64> {
        self.side_built(false, notices, round)
    }

    /// These settings with the sides that are built, where the builder told that one is not: the other side's weld alone
    /// where the arrow side is the one missing (W560), and where the other side is
    /// (B29-U1: no sign and no row in the list for a side that is not there): the arrow side alone, or
    /// the arrow side's weld on both where its one bead is there on both.
    fn sides_built(&self, notices: &[WeldNotice]) -> Option<WeldSettings> {
        if !self.both_sides {
            return None;
        }
        if notices.iter().any(|n| matches!(n, WeldNotice::ArrowSideNotBuilt { .. })) {
            return self.sides_alone().map(|(_, other)| WeldSettings { all_around: self.all_around, ..other });
        }
        let why = notices.iter().find_map(|n| if let WeldNotice::OtherSideNotBuilt { why } = n { Some(why.as_str()) } else { None })?;
        // (a groove filled whole from the arrow side is filled on the other side too)
        let groove = self.weld_type == "butt" && self.other_side.as_ref().is_none_or(|o| o.weld_type == "butt");
        let one = why == ONE_BEAD || (groove && why == FAR_SIDE_IS_ARROW_SIDE);
        if one && self.other_side.is_none() {
            return None;
        }
        Some(WeldSettings { both_sides: one, staggered: self.staggered && one, side: "arrow".to_owned(), other_side: None, ..self.clone() })
    }

    /// Each side's intermittent lengths in `s` as they are built, where the other side has its own.
    /// Lengths no one count, length and pitch says are written as one, their length together, with
    /// how many they are in the tail.
    fn own_rows_built(&self, s: &mut WeldSettings, notices: &[WeldNotice], round: impl Fn(f64) -> f64) {
        let whole = notices.iter().any(|n| matches!(n, WeldNotice::SpansNotShown));
        let mut tail: Vec<String> = s.tail_text.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned).into_iter().collect();
        let typed = tail.len();
        let mut built = |other: bool| -> Option<WeldSpans> {
            let asked = self.spans_of(other)?;
            let row = |n: &WeldNotice| match n {
                WeldNotice::Sections { sections, .. } if sections.first().is_some_and(|l| l.other_side == other) => Some(laid(sections)),
                _ => None,
            };
            let rows: Vec<Vec<[f64; 2]>> = notices.iter().filter_map(row).filter(|row| !row.is_empty()).collect();
            let Some(first) = rows.first() else { return (!whole).then(|| asked.clone()) };
            let one = even(first).filter(|first| rows.iter().all(|row| even(row).is_some_and(|row| alike(&row, first))));
            Some(match one {
                Some(row) if alike(asked, &row) => asked.clone(),
                // (a row of one has no pitch: its length, so the row stays a valid one)
                Some(row) => WeldSpans { length_mm: round(row.length_mm), pitch_mm: round(row.pitch_mm.max(row.length_mm)), ..row },
                None => {
                    let all = round(rows.iter().flatten().map(|[a, b]| b - a).sum());
                    let count = rows.iter().map(Vec::len).sum::<usize>();
                    tail.push(format!("{} side in {count} lengths", if other { "other" } else { "arrow" }));
                    WeldSpans { count: 1, length_mm: all, pitch_mm: all }
                }
            })
        };
        s.spans = built(false);
        let behind = built(true);
        // (the side without lengths, pieces of its path left out)
        if let Some(laid) = crate::weld_build::pieces_laid(notices) {
            for (k, side) in ["arrow", "other"].into_iter().enumerate() {
                let out = self.spans_of(k == 1).is_none() && self.sections.iter().any(|e| e.skip && e.other_side == (k == 1));
                if out && laid[k].0 > 1 {
                    tail.push(format!("{side} side in {} lengths", laid[k].0));
                }
            }
        }
        if let Some(other) = &mut s.other_side {
            other.spans = Some(behind);
        }
        if tail.len() > typed {
            s.tail_text = Some(tail.join("/"));
        }
    }

    /// How many tacks this weld lays on its other side (`other`) or its arrow side, over all its joints, and how
    /// many of them are there. `None` where all are, and for tacks by pitch, which are not counted.
    pub fn tacks_there(&self, notices: &[WeldNotice], other: bool) -> Option<[usize; 2]> {
        let side = usize::from(other);
        notices.iter().filter(|_| self.tack_mode != "pitch").find_map(|n| match n {
            WeldNotice::TacksLaid { asked, there } if asked[side] > 0 => Some([asked[side], there[side]]),
            _ => None,
        })
    }

    /// The tacks in `s`, these settings as built, counted as they are there. Where that is not one number for
    /// each joint and side it is all of them together, and the tail says so.
    fn tacks_counted(&self, s: &mut WeldSettings, notices: &[WeldNotice]) {
        let told = [false, true].map(|other| self.tacks_there(notices, other));
        if told == [None; 2] {
            return;
        }
        let at_points = self.tack_mode == "points";
        let points = self.picks.get("point").map(Vec::len).filter(|n| at_points && *n > 0);
        // whether `laid` is not the number asked for one joint
        let several = |size: &BTreeMap<String, f64>, laid: usize| {
            let asked = if at_points { points } else { size.get("n").map(|n| *n as usize) };
            asked.is_some_and(|n| n != laid)
        };
        let (mut together, mut all) = (false, 0);
        if let Some(other) = s.other_side.as_mut().filter(|_| self.both_sides) {
            // each side its own number
            let sides = [(self.weld_type == "tack", &mut s.size, told[0], false), (other.weld_type == "tack", &mut other.size, told[1], true)];
            for (_, size, told, behind) in sides.into_iter().filter(|(tack, ..)| *tack) {
                together |= told.is_some_and(|[laid, _]| several(size, laid));
                if let Some(n) = told.map(|[_, there]| there).or(points) {
                    size.insert("n".to_owned(), n as f64);
                }
                // (none missing on this side: its number is one joint's, and it may lie on several)
                let placed = told.is_none().then(|| tacks_placed(notices, behind)).flatten();
                all += placed.unwrap_or_else(|| size.get("n").map_or(0, |n| *n as usize));
            }
        } else {
            let there: Vec<usize> = told.iter().flatten().map(|[_, there]| *there).collect();
            together = told.iter().flatten().any(|[laid, _]| several(&s.size, *laid)) || there.windows(2).any(|w| w[0] != w[1]);
            let n = if together { there.iter().sum() } else { there.first().copied().unwrap_or(0) };
            s.size.insert("n".to_owned(), n as f64);
            all = n;
        }
        if at_points {
            // (the points picked are no longer their number)
            s.tack_mode = "count".to_owned();
        }
        if together {
            // (an item of the tail by itself, the quality and the position between it and the tacks' own)
            let words = format!("{all} tacks in all");
            s.tail_text = Some(match s.tail_text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                Some(text) => format!("{text}/{words}"),
                None => words,
            });
        }
    }

    /// The spots in `s`, these settings as built: the ones that are there, neither left out by the builder nor
    /// ticked off in Instances to skip.
    fn spots_there(&self, s: &mut WeldSettings, notices: &[WeldNotice]) {
        let spots = crate::weld_symbol_place::spot_picks(self);
        let sections = notices.iter().filter_map(|n| if let WeldNotice::Sections { sections, .. } = n { Some(sections) } else { None });
        let laid: Vec<&PlacedSection> = sections.flatten().collect();
        let mut there: Vec<bool> = laid.iter().map(|spot| !spot.skip).collect();
        for n in notices {
            if let WeldNotice::SpotLeftOut { spot, .. } = n
                && let Some(one) = there.get_mut((*spot as usize).wrapping_sub(1))
            {
                *one = false;
            }
        }
        // more than the clicks on the first sheet say: spots clicked from the lap's other side are among them
        // (B25-12), which had no symbol; each stands where the builder laid it
        if self.weld_type == "spot" && there.len() > spots.len() {
            let stands = laid.iter().zip(there).filter(|(_, there)| *there);
            let kept = stands.map(|(spot, _)| WeldPick {
                point: Some(spot.ends[0]),
                edge: None,
                face: None,
                body: None,
                index: None,
                name: None,
                from_edges: None,
                source: None,
            });
            let kept = kept.collect();
            s.picks.insert("point".to_owned(), kept);
            return;
        }
        // (told of fewer than are picked: which is which is not known, and they stay as asked)
        if there.contains(&false) && there.len() == spots.len() {
            let kept = spots.into_iter().zip(there).filter(|(_, there)| *there).map(|(pick, _)| pick.clone()).collect();
            s.picks.insert("point".to_owned(), kept);
        }
    }

    /// How many spots or studs of this weld `built` holds: the spots neither ticked off in Instances to skip
    /// nor left out by the builder, or a stud a collar. `None` for another type, and where none is told.
    pub fn spots_or_studs_laid(&self, built: &BuiltWeld) -> Option<usize> {
        let laid = match self.weld_type.as_str() {
            "stud" => built.bodies.len(),
            "spot" => {
                let told = built.notices.iter().filter_map(|n| if let WeldNotice::Sections { sections, .. } = n { Some(sections) } else { None });
                let left_out = built.notices.iter().filter(|n| matches!(n, WeldNotice::SpotLeftOut { .. })).count();
                told.flatten().filter(|spot| !spot.skip).count().saturating_sub(left_out)
            }
            _ => 0,
        };
        (laid > 0).then_some(laid)
    }

    /// These settings as the weld is built, for its symbol and the weld list: `notices` is what its
    /// builder told of the beads (none told: as asked), sizes and lengths that differ from the ones
    /// asked are rounded as a design whose length unit is `mm_per_unit` mm writes them. A weld alike on
    /// both sides has a weld of its own on the other one here where that is built at another size.
    pub fn as_built(&self, notices: &[WeldNotice], mm_per_unit: f64) -> WeldSettings {
        if let Some(laid) = self.sides_built(notices) {
            return laid.as_built(notices, mm_per_unit);
        }
        let round = |v: f64| to_step(v, self.size_step(mm_per_unit));
        let told = |of: fn(&WeldNotice) -> bool| notices.iter().any(of);
        let mut s = WeldSettings { size: self.sizes_built(notices, round), ..self.clone() };
        if self.both_sides {
            let behind = self.side_built(true, notices, round);
            match &mut s.other_side {
                Some(other) => other.size = behind,
                None if behind != s.size => s.other_side = Some(WeldOtherSide { size: behind, ..WeldOtherSide::of(self) }),
                None => {}
            }
        }
        // (a flare's depth stands in the symbol as a partial weld's does)
        if flare_sized(&s.weld_type, &s.groove, &s.size) {
            s.penetration = "partial".to_owned();
        }
        if let Some(other) = &mut s.other_side
            && flare_sized(&other.weld_type, &other.groove, &other.size)
        {
            other.penetration = "partial".to_owned();
        }
        s.extent = crate::weld_build::laid_extent(self, notices);
        self.tacks_counted(&mut s, notices);
        self.spots_there(&mut s, notices);
        // (spots along a seam that stand apart, but in no one row its sign could count: said in the tail)
        if let Some(pitch) = self.seam_pitch
            && !notices.is_empty()
            && self.size.get("w").is_some_and(|w| pitch >= *w)
            && !told(|n| matches!(n, WeldNotice::EvenRow { .. }))
        {
            let spots = format!("spots at pitch {}", (pitch / mm_per_unit * 1000.0).round() / 1000.0);
            s.tail_text = Some(match s.tail_text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                Some(text) => format!("{text}/{spots}"),
                None => spots,
            });
        }
        if self.weld_type == "plug" {
            // the dip or the height as lowered, the smallest of several holes
            let dip = notices.iter().filter_map(|n| match n {
                WeldNotice::FaceDepthReduced { depth, .. } | WeldNotice::FaceHeightReduced { height: depth, .. } => Some(*depth),
                _ => None,
            });
            if let (Some(dip), Some(h)) = (dip.filter(|depth| *depth > 0.0).reduce(f64::min), s.size.get_mut("h")) {
                *h = round(dip).min(*h);
            }
            if told(|n| matches!(n, WeldNotice::PlugDrawn { full: true, .. })) {
                s.size.remove("s");
                s.penetration = "full".to_owned();
            }
            if told(|n| matches!(n, WeldNotice::PlugDrawn { flat: true, .. })) {
                s.size.remove("h");
                s.face = "flat".to_owned();
            }
        }
        // (a partial weld round a tab, its face laid flat between the slot's walls)
        if s.weld_type == "butt" && told(|n| matches!(n, WeldNotice::Curved(why) if why == crate::weld_build::FLAT_IN_THE_SLOT)) {
            (s.face, s.blend_toes) = ("flat".to_owned(), false);
        }
        // (a fillet on top that is not laid)
        if notices.iter().any(crate::weld_build::fillet_left_out) {
            s.add_fillet = false;
            s.size.retain(|key, _| s.weld_type != "butt" || !matches!(key.as_str(), "a" | "z"));
        }
        // (no backing weld on a hopper's seam, whose back lies in the bore)
        if told(|n| matches!(n, WeldNotice::Curved(why) if why == crate::weld_build::NO_ROOT_IN_THE_BORE)) {
            s.root = "as_welded".to_owned();
        }
        // (no backing weld on a mitre whose back lies inside its section)
        if told(|n| matches!(n, WeldNotice::Curved(why) if why == crate::weld_build::NO_MITRE_BACK)) {
            s.root = "as_welded".to_owned();
        }
        // (an edge weld's toes, blended on a mitre alone)
        if told(|n| matches!(n, WeldNotice::Curved(why) if why == crate::weld_build::NO_EDGE_TOES)) {
            s.blend_toes &= s.weld_type != "edge";
            if let Some(other) = &mut s.other_side {
                other.blend_toes &= other.weld_type != "edge";
            }
        }
        // the circle is for a weld that ends where it starts (ISO 2553:2019 4.5.2 a, 4.5.3)
        if told(|n| {
            matches!(
                n,
                WeldNotice::AroundNotBuilt { .. }
                    | WeldNotice::AroundEndsFlush
                    | WeldNotice::AroundSidesFlush { .. }
                    | WeldNotice::JointsTooNarrow { .. }
                    | WeldNotice::Fillet(
                        FilletNotice::StopsAtGap { .. } | FilletNotice::StopsPastFilletAngle { .. } | FilletNotice::StopsWhereLegLeavesFace { .. }
                    )
            ) || matches!(n, WeldNotice::Curved(why) if why.starts_with(crate::weld_build::curved::STAYS_OPEN))
        }) {
            s.all_around = false;
        }
        // built whole
        if told(|n| matches!(n, WeldNotice::ExtentNotShown)) {
            s.extent = None;
        }
        if self.other_row().is_some() {
            self.own_rows_built(&mut s, notices, round);
        } else if told(|n| matches!(n, WeldNotice::SpansNotShown)) {
            s.spans = None;
        }
        // (of joints apart the longest: the From/To is laid on each)
        let path = crate::weld_build::side_paths(notices).first().copied();
        let end = notices.iter().find_map(|n| if let WeldNotice::ExtentPastEnd { length } = n { Some(*length) } else { None });
        if s.spans.is_none()
            && let Some([start, length]) = s.extent
            && let Some(path) = end.or(path)
        {
            // (past the path's end it stops there; round a closed one it runs on over the start)
            let laid = if end.is_some() || !crate::weld_build::path_closes(notices) { length.min(path - start) } else { length };
            if laid >= path - TOUCH {
                s.extent = None;
            } else if laid < length - TOUCH && laid > 0.0 {
                s.extent = Some([start, round(laid)]);
            }
        }
        if let Some([(arrow, cut), (other, other_cut)]) = self.staggered_rows(notices, mm_per_unit) {
            // each side its own row; a last length cut short is told in the tail
            let cuts = [("arrow", cut), ("other", other_cut)].into_iter().filter_map(|(side, cut)| {
                let written = (cut? / mm_per_unit * 1000.0).round() / 1000.0;
                Some(format!("{side} side's last length {written}"))
            });
            let typed = s.tail_text.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned);
            let tail: Vec<String> = typed.into_iter().chain(cuts).collect();
            s.tail_text = (!tail.is_empty()).then(|| tail.join("/"));
            s.spans = Some(arrow);
            let behind = WeldOtherSide::of(&s);
            s.other_side.get_or_insert(behind).spans = Some(Some(other));
        } else if let Some([(n, all), (n2, _)]) = self.uneven_rows(notices) {
            // no n x l (e) says them: their length together, and in how many lengths in the tail
            let lengths = if n == n2 { format!("in {n} lengths") } else { format!("in {n} and {n2} lengths") };
            let start = if self.spans.is_none() { self.extent.map_or(0.0, |[start, _]| start) } else { 0.0 };
            (s.spans, s.extent) = (None, Some([start, round(all)]));
            let typed = s.tail_text.clone();
            s.tail_text = Some(match s.tail_text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                Some(text) => format!("{text}/{lengths}"),
                None => lengths,
            });
            // (one piece of bead needs no words)
            if n.max(n2) == 1 {
                s.tail_text = typed;
            }
        } else if let Some(row) = self.rows_laid(notices).first().and_then(|(_, row)| even(row))
            && self.spans.as_ref().is_some_and(|asked| !alike(asked, &row))
        {
            if row.count < 2 {
                (s.spans, s.extent) = (None, Some([0.0, round(row.length_mm)]));
            } else {
                s.spans = Some(WeldSpans { length_mm: round(row.length_mm), pitch_mm: round(row.pitch_mm), ..row });
            }
        }
        s
    }

    /// The symbol to draw for this weld in a design whose length unit is `mm_per_unit` mm: `saved`,
    /// the one its record holds, brought to what `notices` tell is built. A symbol saved otherwise
    /// than these settings give it was set by hand and stays ([`Self::set_by_hand`]). Still in mm, but
    /// for a tack's lengths, which are words in its tail. What is set on the symbol by hand is not in
    /// it: [`Self::symbol_set_by_hand`].
    pub fn symbol_as_built(&self, saved: Option<&Weld>, notices: &[WeldNotice], mm_per_unit: f64) -> Option<Weld> {
        let own = self.own_symbol(1.0).ok();
        if self.set_by_hand(saved) {
            return saved.cloned();
        }
        let mut built = self.as_built(notices, mm_per_unit);
        // (one weld on both sides is one there too, staggered or with two halves, but for its sizes)
        let behind = if self.other_side.is_none() { built.other_side.take() } else { None };
        let Ok(mut symbol) = built.own_symbol(mm_per_unit) else { return saved.cloned().or(own) };
        if let Some(behind) = behind
            && let Ok(sized) = (WeldSettings { size: behind.size, ..built }).own_symbol(mm_per_unit)
            && let (Some(side), Some(sized)) = (symbol.other_side.as_mut(), sized.other_side)
        {
            side.size = sized.size;
        }
        // (limits end each side where they meet its own path: another length there, W32)
        if let Some([_, laid]) = crate::weld_build::behind_measured(notices)
            && self.spans.is_none()
            && self.other_row().is_none()
            && let Some(other) = symbol.other_side.as_mut()
        {
            let whole = crate::weld_build::side_paths(notices).get(1).is_some_and(|path| laid >= path - TOUCH);
            other.length_mm = (!whole).then_some(laid);
        }
        if let Some([_, (_, all)]) = self.uneven_rows(notices)
            && self.both_sides
            && let Some(other) = symbol.other_side.as_mut()
        {
            other.length_mm = Some(to_step(all, self.size_step(mm_per_unit)));
        }
        // (one side in lengths, pieces of the other's path left out: that side's own length)
        if self.other_row().is_some()
            && let Some(laid) = crate::weld_build::pieces_laid(notices)
        {
            for (k, side) in [&mut symbol.arrow_side, &mut symbol.other_side].into_iter().enumerate() {
                if let Some(side) = side
                    && self.spans_of(k == 1).is_none()
                    && self.sections.iter().any(|e| e.skip && e.other_side == (k == 1))
                {
                    side.length_mm = Some(to_step(laid[k].1, self.size_step(mm_per_unit)));
                }
            }
        }
        if let Some(rows) = self.staggered_rows(notices, mm_per_unit) {
            for (side, (row, _)) in [&mut symbol.arrow_side, &mut symbol.other_side].into_iter().zip(rows) {
                let laid = WeldSettings { spans: Some(row), ..self.clone() }.own_symbol(mm_per_unit).ok().and_then(|own| own.arrow_side);
                if let (Some(side), Some(laid)) = (side.as_mut(), laid) {
                    (side.length_mm, side.intermittent) = (laid.length_mm, laid.intermittent);
                }
            }
        }
        for (side, saved) in
            [(&mut symbol.arrow_side, saved.and_then(|s| s.arrow_side.as_ref())), (&mut symbol.other_side, saved.and_then(|s| s.other_side.as_ref()))]
        {
            if let (Some(side), Some(saved)) = (side.as_mut(), saved)
                && self.symbol_by_hand.is_none()
            {
                (side.gap_mm, side.angle_deg) = (saved.gap_mm, saved.angle_deg);
            }
        }
        // studs or round plugs in a row labelled once: n (e), e centre to centre, as laid (ISO 2553:2019 5.6, 5.11; AWS
        // A2.4:2012 9.5, 9.6, 14.3, 14.4). A resistance seam laid as spots apart is spots in series, d and n (e) (ISO
        // 2553:2019 5.8, AWS A2.4:2012 11.3)
        let row = notices.iter().find_map(|n| if let WeldNotice::EvenRow { count, pitch } = n { Some((*count, *pitch)) } else { None });
        if let Some((count, pitch)) = row.filter(|_| self.spots_grouped || self.weld_type == "seam") {
            use crate::symbol_drawing::{Intermittent, Kind, measured};
            let row = Intermittent { count: Some(count), pitch_mm: measured(pitch, mm_per_unit), staggered: false };
            // (the circle is a continuous weld's: 4.5.3)
            symbol.all_round = false;
            let sides = [&mut symbol.arrow_side, &mut symbol.other_side].into_iter().flatten();
            // (a stud weld's own sign, or a weld nut's or screw's: W207)
            for side in sides.filter(|side| self.weld_type == "stud" || matches!(side.kind, Kind::Stud | Kind::Plug | Kind::ResistanceSeam)) {
                if side.kind == Kind::ResistanceSeam {
                    (side.kind, side.length_mm) = (Kind::ResistanceSpot, None);
                }
                // (a path shorter than the pitch has one spot)
                side.intermittent = (count > 1).then_some(row);
            }
        }
        Some(symbol)
    }

    /// Each run of this weld as a weld of its own, with what is told of it, where `notices` tell that the runs are of
    /// several sizes: where the dimensions change the weld-all-around symbol is not used and each weld has its own
    /// welding symbol (ISO 2553:2019 4.5.2 c). None where its size, or its whole symbol (`saved`), is set by hand.
    pub fn runs_of_sizes(&self, saved: Option<&Weld>, notices: &[WeldNotice]) -> Vec<(WeldSettings, Vec<WeldNotice>)> {
        let by_hand = self.symbol_by_hand.as_ref().is_some_and(SymbolByHand::sets_size) || self.set_by_hand(saved);
        if by_hand { Vec::new() } else { self.runs_laid(notices) }
    }

    /// The runs of [`Self::runs_of_sizes`], whatever is set on the symbol: what the symbols, their row, the weld list and
    /// the words to the user are all read from. A weld on both sides: its arrow side's runs, each with both its sizes.
    /// shortcut: none where only the other side's runs differ, or where one side has more of them than the other (one
    /// symbol, the smallest size); upgrade when the other side's runs name their joint from the arrow side.
    pub fn runs_laid(&self, notices: &[WeldNotice]) -> Vec<(WeldSettings, Vec<WeldNotice>)> {
        fn runs_in(told: &[WeldNotice]) -> Option<&Vec<(Vec<WeldPick>, f64)>> {
            told.iter().find_map(|n| if let WeldNotice::RunSizes { runs } = n { Some(runs) } else { None })
        }
        fn those(told: &[WeldNotice], of: fn(&WeldNotice) -> bool) -> Vec<WeldNotice> {
            told.iter().filter(|n| of(n)).cloned().collect()
        }
        let one_side =
            !self.both_sides || (notices.iter().any(|n| matches!(n, WeldNotice::OtherSideNotBuilt { .. })) && self.sides_built(notices).is_some());
        let sides = notices.iter().find_map(|n| if let WeldNotice::SideSizes { arrow, other } = n { Some((arrow, other)) } else { None });
        let sides = sides.filter(|_| !one_side);
        let runs = if one_side { runs_in(notices) } else { sides.and_then(|(arrow, _)| runs_in(arrow)) };
        let Some(runs) = runs else { return Vec::new() };
        let behind = sides.and_then(|(_, other)| runs_in(other));
        if behind.is_some_and(|behind| behind.len() != runs.len()) {
            return Vec::new();
        }
        let whole = those(notices, |n| !n.of_size() && !matches!(n, WeldNotice::SideSizes { .. } | WeldNotice::RunSizes { .. }));
        let reduced = |share: f64| (share < 1.0).then_some(WeldNotice::SizeReduced { share });
        let own = |(i, (picks, share)): (usize, &(Vec<WeldPick>, f64))| {
            let mut run = WeldSettings { all_around: false, ..self.clone() };
            run.picks.insert("line".to_owned(), picks.clone());
            let mut told = whole.clone();
            let near: Vec<WeldNotice> = reduced(*share).into_iter().collect();
            if let Some((arrow, other)) = sides {
                let far: Vec<WeldNotice> = match behind.and_then(|behind| behind.get(i)) {
                    Some((_, share)) => reduced(*share).into_iter().collect(),
                    None => those(other, WeldNotice::of_size),
                };
                told.extend(far.iter().cloned());
                let faces = |side: &[WeldNotice]| those(side, WeldNotice::of_face);
                told.push(WeldNotice::SideSizes { arrow: [near.clone(), faces(arrow)].concat(), other: [far, faces(other)].concat() });
            }
            told.extend(near);
            (run, told)
        };
        runs.iter().enumerate().map(own).collect()
    }

    /// The sizes the runs of this weld are drawn with, for the user, where they are several ([`Self::runs_laid`]).
    pub fn runs_in_words(&self, notices: &[WeldNotice]) -> Option<String> {
        let mut drawn: Vec<String> = Vec::new();
        for (run, told) in self.runs_laid(notices) {
            let is = run.sides_built(&told).unwrap_or(run);
            let side = |other: bool| {
                let own = is.other_side.as_ref().filter(|_| other);
                size_words(own.map_or(is.size_by_leg, |own| own.size_by_leg), &is.side_built(other, &told, |v| v))
            };
            let arrow = side(false)?;
            let one = match side(true).filter(|_| is.both_sides) {
                Some(other) if other != arrow => format!("{arrow} ({other} on the other side)"),
                _ => arrow,
            };
            if !drawn.contains(&one) {
                drawn.push(one);
            }
        }
        let last = drawn.pop().filter(|_| !drawn.is_empty())?;
        let shows = if self.symbol_by_hand.as_ref().is_some_and(SymbolByHand::sets_size) { "" } else { RUNS_SHOW };
        Some(format!("Its runs are drawn with {} and {last}.{shows}", drawn.join(", ")))
    }

    /// Whether `saved`, the symbol a weld's record holds, is another than these settings give.
    fn set_by_hand(&self, saved: Option<&Weld>) -> bool {
        // (the groove's gap and angles are read from the plates, not from the settings; lengths typed
        // in inches come back a rounding apart; a symbol saved before W51 has no fillet over its
        // groove, and none is set by hand)
        let plain = |w: &Weld| {
            let mut w = w.map_lengths(|v| (v * 1e6).round() / 1e6);
            for side in [&mut w.arrow_side, &mut w.other_side].into_iter().flatten() {
                (side.gap_mm, side.angle_deg, side.fillet) = (None, None, None);
            }
            w
        };
        saved.is_some_and(|saved| self.symbol().ok().as_ref().map(plain) != Some(plain(saved)))
    }

    /// The symbol of a weld's record in the view: [`Self::symbol_as_built`] in its corners
    /// ([`Self::symbol_in_corners`]). One set by hand keeps its sizes as they were given.
    pub fn symbol_in_view(
        &self,
        saved: Option<&Weld>,
        notices: &[WeldNotice],
        corners: impl FnOnce() -> [Option<f64>; 2],
        mm_per_unit: f64,
    ) -> Option<Weld> {
        let symbol = self.symbol_as_built(saved, notices, mm_per_unit)?;
        Some(if self.set_by_hand(saved) { symbol } else { self.symbol_in_corners(symbol, corners, mm_per_unit) })
    }

    /// `symbol`, of this weld, with each fillet's leg and throat brought to one another in the corner it lies
    /// in, where its sign gives the one and the weld is sized by the other: AWS A2.4:2012 writes the leg of
    /// a throat (Annex F5), ISO 2553:2019 the nominal throat before one with penetration. `corners` tells
    /// how many times the throat the legs are on the arrow side and on the other
    /// ([`crate::weld_build::fillet_legs_per_throat`]), asked only where a sign needs it; `None`: as square.
    pub fn symbol_in_corners(&self, mut symbol: Weld, corners: impl FnOnce() -> [Option<f64>; 2], mm_per_unit: f64) -> Weld {
        // (an unknown standard has no symbol to bring anywhere)
        let Ok(convention) = self.convention() else { return symbol };
        let legs = convention.standard().by_leg;
        let own = self.other_side.as_ref().filter(|_| self.both_sides);
        let by_leg = [self.size_by_leg, own.map_or(self.size_by_leg, |own| own.size_by_leg)];
        let converts = |size: Option<Size>, by_leg: bool| match size {
            Some(Size::Throat(_)) => legs && !by_leg,
            Some(Size::DeepPenetrationThroat { .. }) => legs != by_leg,
            _ => false,
        };
        let sides = [symbol.arrow_side.as_mut(), symbol.other_side.as_mut()];
        if !sides.iter().zip(by_leg).any(|(side, by_leg)| converts(side.as_ref().and_then(|side| side.size), by_leg)) {
            return symbol;
        }
        for ((side, by_leg), per_throat) in sides.into_iter().zip(by_leg).zip(corners()) {
            let Some(side) = side else { continue };
            let k = match per_throat {
                Some(k) => k,
                None if by_leg => std::f64::consts::SQRT_2,
                None => continue,
            };
            if !converts(side.size, by_leg) {
                continue;
            }
            side.size = match side.size {
                Some(Size::DeepPenetrationThroat { total_mm, nominal_mm }) if by_leg => {
                    // (kept from the leg as in a square corner; one not under the total is no valid sign)
                    let nominal = nominal_mm * std::f64::consts::SQRT_2 / k;
                    let written = to_step(nominal, self.size_step(mm_per_unit));
                    let nominal_mm = [written, nominal].into_iter().find(|n| *n < total_mm).unwrap_or(nominal_mm);
                    Some(Size::DeepPenetrationThroat { total_mm, nominal_mm })
                }
                Some(Size::Throat(a) | Size::DeepPenetrationThroat { nominal_mm: a, .. }) => {
                    Some(Size::Leg(to_step(a * k, self.size_step(mm_per_unit))))
                }
                size => size,
            };
        }
        symbol
    }

    /// The builder's `notices` of this weld in words, for the user: [`WeldNotice::text`], with the
    /// size asked and the size drawn where one was made smaller, and the side where it is one of two.
    pub fn notices_in_words(&self, notices: &[WeldNotice]) -> Vec<String> {
        self.words_and_fits(notices, &mut Vec::new(), &mut Vec::new())
    }

    /// The sizes that fit, for each of [`Self::notices_in_words`] that tells of a size too large, by its words: one for
    /// each size typed.
    pub fn sizes_that_fit(&self, notices: &[WeldNotice]) -> Vec<(String, SizeFit)> {
        let mut fits = Vec::new();
        self.words_and_fits(notices, &mut fits, &mut Vec::new());
        fits
    }

    /// Those of [`Self::notices_in_words`] the panel words in the user's language, each by its words here and as what it
    /// tells, sentence by sentence ([`Told`], all its values in `words`).
    pub fn notices_told(&self, notices: &[WeldNotice]) -> Vec<(String, Vec<Told>)> {
        let mut told = Vec::new();
        self.words_and_fits(notices, &mut Vec::new(), &mut told);
        told
    }

    /// [`Self::notices_in_words`], with [`Self::sizes_that_fit`] put in `fits` and [`Self::notices_told`] in `told_as`.
    fn words_and_fits(&self, notices: &[WeldNotice], fits: &mut Vec<(String, SizeFit)>, told_as: &mut Vec<(String, Vec<Told>)>) -> Vec<String> {
        let sentence = |code: &'static str, words: Vec<(&'static str, String)>| Told { code, values: Vec::new(), words };
        let laid = self.sides_built(notices);
        let is = laid.as_ref().unwrap_or(self);
        // (told as typed, on the face: not the size where the sheets meet)
        let on_face: Vec<WeldNotice> = notices.iter().filter(|n| !matches!(n, WeldNotice::FayingSize { .. })).cloned().collect();
        let melted = on_face.len() < notices.len();
        let drawn = [false, true].map(|other| is.side_built(other, &on_face, |v| v));
        let own = is.sides_apart();
        let one_side = laid.as_ref().is_some_and(|laid| !laid.both_sides);
        let set = self.symbol_by_hand.as_ref().is_some_and(SymbolByHand::sets_size);
        let shows = if set { SYMBOL_KEEPS } else { SYMBOL_SHOWS };
        let shows = if melted { format!("{ON_THE_FACE} {shows}") } else { shows.to_owned() };
        // each side's size asked and drawn
        let asked = own.as_ref().map_or([is, is], |(arrow, other)| [arrow, other]);
        let sizes = [0, 1].map(|i| [size_words(asked[i].size_by_leg, &asked[i].size), size_words(asked[i].size_by_leg, &drawn[i])]);
        let aws = Family::of(&is.symbol_standard) == Family::Aws;
        let on_some = notices.iter().any(|n| matches!(n, WeldNotice::Curved(words) if words == ON_SOME));
        let mut out: Vec<String> = Vec::new();
        let mut corner: Option<String> = None;
        for notice in notices {
            let Some(mut text) = notice.text() else { continue };
            if matches!(notice, WeldNotice::Stud(_) | WeldNotice::StudLeftOut { .. }) {
                text = self.told_of_part(&text);
            }
            if one_side && matches!(notice, WeldNotice::OtherSideNotBuilt { .. }) {
                text.push_str(" The symbol shows the arrow side only.");
            }
            if one_side && matches!(notice, WeldNotice::ArrowSideNotBuilt { .. }) {
                text.push_str(" The symbol shows the other side only.");
            }
            // (a side built as a weld of its own does not know which it is: the size reduced says it)
            if own.is_some() && matches!(notice, WeldNotice::Curved(words) if words.strip_prefix(NAMED).is_some_and(|rest| rest.starts_with(':'))) {
                continue;
            }
            if !notice.of_size() {
                fits.extend(notice.fit().map(|fit| (text.clone(), fit)));
                if let Some(first) = notice.told_in_preview() {
                    let then = match notice {
                        WeldNotice::OtherSideNotBuilt { .. } if one_side => Some("symbol_arrow_side_only"),
                        WeldNotice::ArrowSideNotBuilt { .. } if one_side => Some("symbol_other_side_only"),
                        _ => None,
                    };
                    told_as.push((text.clone(), std::iter::once(first).chain(then.map(|code| sentence(code, Vec::new()))).collect()));
                }
                out.push(text);
                continue;
            }
            let on = if is.both_sides { sides_told(notice, notices) } else { [true, false] };
            // (the same on both sides names none)
            let alike = !is.both_sides || (on == [true; 2] && sizes[0] == sizes[1]);
            for i in [0, 1].into_iter().filter(|&i| on[i] && (i == 0 || !alike)) {
                let (side, opposite) = if i == 0 { ("arrow side", "other side") } else { ("other side", "arrow side") };
                let text = if alike { text.clone() } else { format!("On the {side}: {text}") };
                let [beside, beside_now] = &sizes[1 - i];
                let as_asked = !alike && beside.is_some() && beside == beside_now;
                let whole = if as_asked { format!(" The {opposite}'s has the size asked.") } else { String::new() };
                let text = match (notice, &sizes[i]) {
                    // (an AWS symbol's number is no depth; one set by hand stays as it is)
                    (WeldNotice::FlareDepth { built, .. }, _) if aws && !set => {
                        let told: Vec<WeldNotice> = notices.iter().filter(|n| sides_told(n, notices)[i]).cloned().collect();
                        // (said once, of whichever side)
                        corner = corner.or_else(|| {
                            told.iter().find_map(|n| match n {
                                WeldNotice::FlareRadius { smaller, corner: Some(r), .. } => Some(format!(
                                    "This AWS size takes the box section's corner as {smaller:.2} mm, twice the wall (AWS D1.1:2025 4.5.1.4), \
                                     not the {r:.2} mm it is modelled with. The bead is laid on the corner as modelled."
                                )),
                                _ => None,
                            })
                        });
                        format!("{text} {}", asked[i].flare_in_words(*built, &told))
                    }
                    (WeldNotice::PenetrationHeld { .. } | WeldNotice::FlareDepth { .. }, _) => format!("{text} {shows}"),
                    (_, [asked, now]) if asked == now => text,
                    (WeldNotice::SizeReduced { .. }, [Some(asked), Some(now)]) if alike && on_some => {
                        format!(
                            "The size asked ({asked}) is too large for some of the weld's joints: they are drawn with {now}, the largest that fits. {shows}"
                        )
                    }
                    (WeldNotice::SizeReduced { .. }, [Some(asked), Some(now)]) if alike => {
                        format!("The size asked ({asked}) is too large here: the weld is drawn with {now}, the largest that fits. {shows}")
                    }
                    (WeldNotice::SizeReduced { .. }, [Some(asked), Some(now)]) => {
                        format!(
                            "The size asked on the {side} ({asked}) is too large here: its bead is drawn with {now}, the largest that fits.{whole} {shows}"
                        )
                    }
                    (WeldNotice::LegCapped { .. }, [Some(asked), Some(now)]) => format!("{text} Size asked: {asked}; drawn: {now}.{whole} {shows}"),
                    _ => text,
                };
                // (said once of several joints, or of both sides)
                if !out.contains(&text) {
                    // (the sides told apart, and a size melted through its sheets, stay in these words)
                    let symbol = || sentence(if set { "symbol_keeps_by_hand" } else { "symbol_shows_drawn" }, Vec::new());
                    let parts = match (notice, &sizes[i]) {
                        _ if !alike || melted => None,
                        (WeldNotice::SizeReduced { .. }, [Some(asked), Some(now)]) if asked != now => {
                            let code = if on_some { "size_too_large_some" } else { "size_too_large" };
                            Some(vec![sentence(code, vec![("asked", asked.clone()), ("now", now.clone())]), symbol()])
                        }
                        (WeldNotice::LegCapped { .. }, [Some(asked), Some(now)]) if asked != now => notice
                            .told_in_preview()
                            .map(|first| vec![first, sentence("size_drawn", vec![("asked", asked.clone()), ("now", now.clone())]), symbol()]),
                        _ => notice.told_in_preview().map(|first| vec![first]),
                    };
                    told_as.extend(parts.map(|parts| (text.clone(), parts)));
                    if matches!(notice, WeldNotice::SizeReduced { .. } | WeldNotice::LegCapped { .. }) {
                        // (one side alone built: the arrow side is the one missing, or the other)
                        let missing = one_side.then(|| notices.iter().any(|n| matches!(n, WeldNotice::ArrowSideNotBuilt { .. })));
                        let other = if alike { missing } else { Some(i == 1) };
                        fits.extend(SizeFit::drawn(&asked[i].size, &drawn[i], other).map(|fit| (text.clone(), fit)));
                    }
                    out.push(text);
                }
            }
        }
        out.extend(corner);
        out.extend(self.runs_in_words(notices));
        out
    }
}
