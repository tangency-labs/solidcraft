//! JIS Z 3021:2016's row: ISO 2553's system B (its introduction and clause 1), but for the writing of the
//! sizes and lengths, the staggered signs, the letters for finishing and the signs it leaves out. Clauses and
//! pages are those of its first printing.

use super::{BackRun, Drawn, Layout, Lengths, Rules, Sizes, Staggered, Standard, iso_sign_size};
use crate::symbol_drawing::{Convention, HOLE_SHUT, Kind, Result, Size, Weld, WeldSide, size_step};
use crate::weld::WeldSettings;
use crate::weld_tolerance::Family;

/// Every field is given here, none taken from another row: a question added to the table has to be answered
/// for JIS too.
pub(super) const JIS: Standard = Standard {
    name: "jis_z_3021_2016",
    convention: Convention::JisZ3021_2016,
    // it names no standard for quality, the parties agree on one (4.8 a, p. 15): ISO's limits are our choice
    limits: Family::Iso,
    layout: Layout::Signs,
    // one line, the arrow side's sign under it (4.7.1, 4.7.2.1, p. 14; Figure 5, p. 15)
    dashed: None,
    arrow_side_above: false,
    // it gives no proportions: ISO's, which its printed signs come close to
    sign_scale: 1.0,
    circle: 0.3,
    sign: jis_sign,
    sign_size: iso_sign_size,
    // Table 1 No. 19 (p. 7)
    edge_closed: true,
    toes_sign: true,
    // a leg bare, two of them 6×10, a throat after an a (5.5.1, p. 17, 18), one with penetration after ds (5.5.2,
    // p. 18); a groove weld's depth in brackets (5.4.1, p. 17): bare it is the groove's depth (6.5, p. 28); d
    // before a hole's diameter, c before a slot's width (5.6, 5.7, p. 18)
    sizes: Sizes { leg: "", throat: Some("a"), deep: Some(["ds", " a"]), unequal_legs: ["", "×"], depth: ["(", ")"], hole: ["d", "c"] },
    by_leg: false,
    lengths: Lengths { count: true, counted_outside: &[], centres: true, write: jis_lengths, spots: Some(jis_spots) },
    // the signs shifted, the lower one to the right by about half its width: the first of the two forms of
    // Table 5 No. 2.6 (p. 22), which keeps both uprights on the left as 4.4.1 (p. 5) asks; No. 1.5 (p. 20)
    staggered: Staggered::PartOfSign(-0.5),
    tail_between: "/",
    rules: Rules {
        smaller_leg_first: true,
        equal_legs_only: false,
        no_filling: false,
        needs_count: true,
        // gap, angle, contour and letter outwards in that order (Table 3 No. 16, p. 11)
        contour_past_angle: true,
        finishing: &[("chipping", "C"), ("grinding", "G"), ("machining", "M"), ("polishing", "P")],
        // clause 5 ends without one for a stake weld
        no_size: &[Kind::Stake],
        // on one line the tail names either (Table A.3A, p. 35; the other form there is a line for each)
        back_run: BackRun::Tail { after: "back run", before: Some("backing run") },
        tacks: Some(jis_tacks),
        told: Some(told),
        // (no proportions, as above)
        drawn: Drawn::ISO,
    },
};

/// It has no sign for a broad root face, Table 1 No. 3 and 5 being "not specified" (p. 5, 6): the V and the
/// bevel stand for them too.
fn jis_sign(kind: Kind) -> Result<Kind> {
    Ok(match kind {
        Kind::VBroadRootButt => Kind::SingleVButt,
        Kind::BevelBroadRootButt => Kind::SingleBevelButt,
        kind => kind,
    })
}

/// L(n)-P, P centre to centre (5.3.2.1, p. 16; Table 5 No. 1.3 and 2.4, p. 19, 21). Never asked without a
/// count ([`Rules::needs_count`]).
fn jis_lengths(count: Option<&str>, length: &str, pitch: &str) -> String {
    let count = count.map(|count| format!("({count})")).unwrap_or_default();
    format!("{length}{count}-{pitch}")
}

/// (n)-P (5.6, 5.8, 5.11, p. 18; Table 5 No. 5.1 and 5.2, p. 24).
fn jis_spots(count: &str, pitch: &str) -> String {
    format!("({count})-{pitch}")
}

/// Tacks' lengths in the tail's words: L(n), and a pitch by its name, for L(P) would read as their number.
fn jis_tacks(count: Option<&str>, length: &str, pitch: Option<&str>) -> String {
    let count = count.map(|count| format!("({count})")).unwrap_or_default();
    let pitch = pitch.map(|pitch| format!(", pitch {pitch}")).unwrap_or_default();
    format!("{length}{count}{pitch}")
}

/// What it has no sign or no rule for, and what it asks beside the symbol.
fn told(weld: &WeldSettings, symbol: &Weld, mm_per_unit: f64) -> Vec<String> {
    let sides: Vec<&WeldSide> = [&symbol.arrow_side, &symbol.other_side].into_iter().flatten().collect();
    let any = |of: fn(&WeldSide) -> bool| sides.iter().any(|side| of(side));
    // (a note about something else says nothing of the legs: it has to have the leg's number)
    let noted = |leg_mm: f64| {
        let numbers = weld.tail_text.iter().flat_map(|note| note.split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ','))));
        let mut numbers = numbers.filter_map(|n| n.trim_matches(['.', ',']).replace(',', ".").parse::<f64>().ok());
        numbers.any(|n| (n - leg_mm / mm_per_unit).abs() < 1e-3)
    };
    let stake = any(|side| side.kind == Kind::Stake && side.size.is_some());
    let broad_root = any(|side| matches!(side.kind, Kind::VBroadRootButt | Kind::BevelBroadRootButt));
    let flare = any(|side| matches!(side.kind, Kind::FlareVButt | Kind::FlareBevelButt) && side.size.is_none());
    let prepared =
        any(|side| side.size.is_some() && side.kind.is_butt() && !matches!(side.kind, Kind::SquareButt | Kind::FlareVButt | Kind::FlareBevelButt));
    let unequal = sides.iter().any(|side| match side.size {
        Some(Size::UnequalLegs { first_mm, second_mm }) => first_mm != second_mm && !noted(first_mm.min(second_mm)),
        _ => false,
    });
    let no_length = any(|side| matches!(side.size, Some(Size::Hole { slot: true, .. })) && side.length_mm.is_none());
    let uncounted = any(|side| side.intermittent.is_some_and(|row| row.count.is_none()));
    let shut = sides.is_empty() && symbol.tail.as_ref().is_some_and(|tail| tail.contains(HOLE_SHUT));
    [
        (stake, "JIS Z 3021 has no rule for a stake weld's size: the symbol shows its sign (Table 1 No. 22) without it"),
        (shut, "JIS Z 3021 has no sign for a hole welded shut: the symbol is the plain one (4.2), with the words in its tail"),
        (broad_root, "JIS Z 3021 has no sign for a broad root face (Table 1 No. 3 and 5): the V or bevel is drawn, the root face goes in the note"),
        // (our own reading: told whatever the note says, which nothing here can read)
        (prepared, "JIS Z 3021 reads (s) alone as the depth of the groove too (Table 5 No. 1.2): where that is another, say it in the note"),
        (flare, "JIS Z 3021 always gives a flare weld's depth (5.4.4): this weld has none to write"),
        (unequal, "JIS Z 3021 writes the smaller leg first (5.5.1): say in the note which part it lies on"),
        (no_length, "JIS Z 3021 asks for a slot's length beside the sign (5.7): these have not one length, give it in the drawing"),
        (uncounted, "JIS Z 3021 has no form for lengths without their number (5.3.2.1): the symbol is not drawn until it is given"),
        (symbol.all_round, "JIS Z 3021 does not use the all-around circle for a hollow section or a slot (4.5.2): take it off the symbol there"),
        (size_step(mm_per_unit) < 0.1, "JIS Z 3021 has no form of its own for inches: state the unit of the numbers on the drawing (5.1)"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, what)| what.to_owned())
    .collect()
}

#[cfg(test)]
#[path = "jis_tests.rs"]
mod tests;
