//! GOST 2.312-72's row, as printed in July 2010 with its amendment 1: no sign for each kind of weld but one
//! line of text on the leader's shelf ([`Layout::Text`]). What the shape, the depth and the gap of a groove are
//! stands behind the weld's code, in the standard of the joint. Clauses and pages are those of that printing.

use super::{BackRun, Contours, Drawn, Layout, Lengths, Rules, Sizes, Staggered, Standard, iso_sign_size};
use crate::symbol_drawing::{Contour, Convention, Invalid, Kind, Result, Size, Weld, WeldSide, elementary, line, stroke};
use crate::weld::WeldSettings;
use crate::weld_tolerance::Family;
use cad_values::{Seg2, Vec2};
use solidcraft_geom::paper::Item;

/// Every field is given here, none taken from another row: a question added to the table has to be answered
/// for GOST too.
pub(super) const GOST: Standard = Standard {
    name: "gost_2_312_72",
    convention: Convention::Gost2_312_72 { three_sides: false },
    // it names no limits: ISO's are our choice
    limits: Family::Iso,
    layout: Layout::Text { letters: "ГОСТ " },
    dashed: None,
    // on the shelf for the side the leader is drawn from, under it for the reverse (2.4, Fig. 7, p. 4)
    arrow_side_above: true,
    // signs as high as the digits (2.1, p. 3; 2.2, p. 4), which are some 0.7 of the lettering
    sign_scale: 0.7,
    // 3 to 5 mm across (2.1, table, p. 3): as wide as the lettering is high, 3.5 mm
    circle: 5.0 / 7.0,
    sign: gost_sign,
    sign_size: iso_sign_size,
    // (an edge weld has no sign)
    edge_closed: false,
    toes_sign: true,
    // a leg behind its sign, with no letter (2.2, Fig. 5, p. 3); a hole's size has no place in the text, and two
    // different legs have no form (`equal_legs_only`), so nothing ever stands before either
    sizes: Sizes { leg: "", throat: None, deep: None, unequal_legs: ["", ""], depth: ["", ""], hole: ["", ""] },
    by_leg: true,
    // (it says "pitch" and not from where: written as the note has it, centre to centre)
    // How many there are is written nowhere
    lengths: Lengths { count: false, counted_outside: &[], centres: true, write: gost_lengths, spots: Some(gost_spots) },
    // "Z" in place of the slanted stroke (2.1, table, p. 3)
    staggered: Staggered::Zed,
    // it has no tail
    tail_between: "",
    rules: Rules {
        smaller_leg_first: false,
        equal_legs_only: true,
        no_filling: true,
        needs_count: false,
        contour_past_angle: false,
        // (it has no letters: any method orders the reinforcement off where the face is flat)
        finishing: &[("chipping", ""), ("grinding", ""), ("machining", ""), ("polishing", "")],
        no_size: NO_SIZE,
        back_run: BackRun::Tail { after: "back run", before: None },
        tacks: None,
        told: Some(told),
        drawn: Drawn {
            // one width for all, a thin solid line (2.1, 2.2, p. 3, 4)
            line_width: 1.0,
            // (no line of it is dashed)
            dashes: [12.0, 3.0],
            // Fig. 5 (p. 3)
            lines_to_centre: true,
            signs: elementary,
            contours: Some(Contours { draw: finish_sign, room: finish_width }),
            flag: site_sign,
            // inside the text and as high as it (2.1, table, p. 3; its width measured there)
            zed: [0.5, 0.265, 0.53],
            // (neither a gap nor an angle is written)
            gap_outside: false,
            // (no sign of one side stands over that of the other but the finish, which begins at one place)
            middles_in_line: false,
            // (the code says a backing)
            lettered_backing: false,
            // a weld along an open line (2.1, table, p. 3; round three sides of a lap joint, p. 8), measured there:
            // behind the text, open to the left. `from` is past the text here, not the elbow
            three_sides: Some([5.0 / 7.0, 2.4, 1.0]),
        },
    },
};

/// Only a leg, a spot's diameter and a resistance seam's width have a place in the text (2.2, Fig. 5, p. 3).
const NO_SIZE: &[Kind] = &[
    Kind::SquareButt,
    Kind::SingleVButt,
    Kind::SingleBevelButt,
    Kind::VBroadRootButt,
    Kind::BevelBroadRootButt,
    Kind::SingleUButt,
    Kind::SingleJButt,
    Kind::FlareVButt,
    Kind::FlareBevelButt,
    Kind::Edge,
    Kind::Plug,
    Kind::Seam,
    Kind::Stake,
    Kind::Stud,
    Kind::Surfacing,
];

/// The one sign it has is a fillet's leg's: the code says every other shape. Stud and surfacing welds are in none of
/// the parts of its text.
fn gost_sign(kind: Kind) -> Result<Kind> {
    match kind {
        Kind::Stud | Kind::Surfacing => Err(Invalid("stud and surfacing welds have no form in this standard; say them in the drawing's notes")),
        _ => Ok(kind),
    }
}

/// Length/pitch, with no count (2.2, Fig. 5, p. 3); drawn with the "Z" for "/" where they are staggered.
fn gost_lengths(_count: Option<&str>, length: &str, pitch: &str) -> String {
    format!("{length}/{pitch}")
}

/// What follows the diameter of spots in a row: /pitch (2.2, Fig. 5, p. 3).
fn gost_spots(_count: &str, pitch: &str) -> String {
    format!("/{pitch}")
}

/// "To be done on site": an upright on the knee, clear of the circle there by its own height, its top running back
/// to the left (2.1, table, p. 2; Fig. 5, p. 3).
fn site_sign(items: &mut Vec<Item>, from: f64, lift: f64, g: f64, d: f64) {
    let top = from + lift + g;
    stroke(items, vec![line(0.0, 0.0, 0.0, top), line(0.0, top, -0.67 * g, top)], false, d);
}

/// How wide a finish's sign is along the shelf; 0: it has none for that face.
fn finish_width(contour: Contour) -> f64 {
    match contour {
        Contour::Flush => 2.0,
        Contour::ToesBlended => 2.4,
        Contour::Convex | Contour::Concave => 0.0,
    }
}

/// The finish of one side (2.1, table, p. 2), from x along the shelf on a bar at y, h below 0 turned over under the
/// shelf: "reinforcement taken off", a circle on the bar, and "worked to a smooth transition", two bowls side by side.
fn finish_sign(items: &mut Vec<Item>, contour: Contour, _kind: Kind, [x, y, w, h]: [f64; 4], g: f64, d: f64) {
    let (up, radius, middle) = (h.signum(), g / 2.0, x + w / 2.0);
    let round = |middle: f64, sweep: f64| Seg2::Arc { center: Vec2::new(middle, y + up * radius), radius, start: std::f64::consts::PI, sweep };
    match contour {
        Contour::Flush => stroke(items, vec![round(middle, std::f64::consts::TAU)], true, d),
        Contour::ToesBlended => {
            let half = up * std::f64::consts::PI;
            stroke(items, vec![round(middle - radius, half), round(middle + radius, half)], false, d);
        }
        Contour::Convex | Contour::Concave => return,
    }
    stroke(items, vec![line(x, y, x + w, y)], false, d);
}

/// What the symbol says of this weld in other standards and the text has no place for (2.2, Fig. 5, p. 3): for the user
/// to give in the drawing.
fn left_out(weld: &WeldSettings, symbol: &Weld) -> Vec<String> {
    let any = |of: fn(&WeldSide) -> bool| [&symbol.arrow_side, &symbol.other_side].into_iter().flatten().any(of);
    let left = [
        (any(|side| matches!(side.size, Some(Size::Hole { slot: false, .. }))), "the hole's diameter"),
        (any(|side| matches!(side.size, Some(Size::Hole { slot: true, .. }))), "the slot's width"),
        (any(|side| side.kind == Kind::Plug && side.length_mm.is_some() && side.intermittent.is_none()), "the slot's length"),
        (any(|side| side.kind == Kind::Plug && side.size.and_then(Size::filling).is_some()), "the depth of filling"),
        (any(|side| side.kind == Kind::Seam && side.size.is_some()), "the seam's width"),
        (any(|side| side.kind == Kind::Edge && side.size.is_some()), "the edge weld's thickness"),
        (any(|side| side.kind == Kind::Stake && side.size.is_some()), "the stake weld's size"),
        (any(|side| side.kind == Kind::MeltThrough && side.size.is_some()), "the root reinforcement's height"),
        (any(|side| matches!(side.size, Some(Size::ButtPenetration(_)))), "the groove weld's depth"),
        (any(|side| side.intermittent.is_some_and(|row| row.count.is_some())), "how many there are"),
        // (a flat or a convex one is what a weld has when nothing is asked)
        (any(|side| side.contour == Some(Contour::Concave)), "the concave face"),
    ];
    let left = left.into_iter().filter(|(on, _)| *on).map(|(_, what)| what.to_owned());
    // (there is no tail to name it in)
    let root = weld.root_sign().and_then(|_| weld.root_insert_words()).map(|what| format!("the {what}"));
    left.chain(weld.finishing.as_ref().map(|method| format!("the method of finishing ({method})"))).chain(root).collect()
}

/// Why there is no symbol; else what of the weld the text leaves to the drawing.
fn told(weld: &WeldSettings, symbol: &Weld, mm_per_unit: f64) -> Vec<String> {
    if let Err(why) = weld.written(symbol.shown(GOST.convention, mm_per_unit), &[], mm_per_unit) {
        return vec![format!("GOST 2.312-72 has no symbol for this weld: {}", why.0)];
    }
    let any = |of: fn(&WeldSide) -> bool| [&symbol.arrow_side, &symbol.other_side].into_iter().flatten().any(of);
    let grooves = symbol.arrow_side.as_ref().zip(symbol.other_side.as_ref()).filter(|(arrow, other)| arrow.kind.is_butt() && other.kind.is_butt());
    let left_out = left_out(weld, symbol);
    let left_out = (!left_out.is_empty())
        .then(|| format!("GOST 2.312-72 has no place in the text (2.2, Fig. 5) for {}: say it in the drawing", left_out.join(", ")));
    [
        (
            any(|side| side.length_mm.is_some() && side.intermittent.is_none() && side.kind != Kind::Plug),
            "GOST 2.312-72 writes no length for a continuous weld (2.2, Fig. 5): give it in the drawing",
        ),
        (
            any(|side| matches!(side.size, Some(Size::DeepPenetrationThroat { .. }))),
            "GOST 2.312-72 writes a fillet's leg alone: say its penetration in the drawing's notes",
        ),
        (
            grooves.is_some_and(|(arrow, other)| (arrow.kind, arrow.size) != (other.kind, other.size)),
            "GOST 2.312-72 has one text for both sides, on the main weld's (2.1, note 2): the arrow side is taken for it",
        ),
        (any(|side| side.intermittent.is_some()), "GOST 2.312-72 does not say where a pitch is measured from: here it is centre to centre"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, what)| what.to_owned())
    .chain(left_out)
    .collect()
}

#[cfg(test)]
#[path = "gost_tests.rs"]
mod tests;
