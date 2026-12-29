//! GB/T 324-2008's row, its signs in the proportions of GB/T 12212-2012 (which 324 clause 3 names for them):
//! ISO 2553's system A with its dashed line, but for the sizes, the lengths, the root gap, the line widths and
//! the shapes below. "324" and "12212" are the two documents, pages those printed on them, T a table and F a
//! figure. 12212 gives every sign in u, a tenth of the lettering's height; `g` here is ten of them.

use super::{BackRun, Contours, Drawn, Layout, Lengths, Rules, Sizes, Staggered, Standard, Strip};
use crate::symbol_drawing::{Contour, Convention, HOLE_SHUT, Invalid, Kind, Result, Size, Weld, WeldSide, elementary, line, size_step, stroke};
use crate::weld::WeldSettings;
use crate::weld_tolerance::Family;
use cad_values::{Loop2, Region2, Seg2, Vec2};
use solidcraft_geom::paper::Item;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI, TAU};

/// Every field is given here, none taken from another row: a question added to the table has to be answered
/// for GB/T too.
pub(super) const GB: Standard = Standard {
    name: "gb_t_324_2008",
    convention: Convention::GbT324_2008 { backing: None, three_sides: false },
    // it gives none: the tail names GB/T 19418 (A.2.2.4, p. 10), whose 2003 edition is ISO 5817:1992 (clause 2,
    // p. 1). ISO's present ones are our choice
    limits: Family::Iso,
    layout: Layout::Signs,
    // 3 u, middle to middle (12212 F12, p. 4)
    dashed: Some(0.3),
    // 12212 6.8, F19 (p. 19); T7 No. 7 and 11 (p. 23, 25)
    arrow_side_above: true,
    sign_scale: 1.0,
    // 10 u across (12212 T3 No. 8, p. 12)
    circle: 0.5,
    sign: gb_sign,
    sign_size: gb_sign_size,
    // 324 T1 No. 16 (p. 2), 12212 T2 No. 16 (p. 9): three lines and nothing across their tops
    edge_closed: false,
    toes_sign: true,
    // the leg K alone (324 T4, p. 6), every size a bare number (12212 T6 No. 6 and 7, p. 17). 324 F4 (p. 7) has
    // letters too: H is the depth of the groove there and h the height of the cap, not ISO's h. Neither is in
    // a weld's symbol here, so neither letter is written. A plug and a slot have one sign (T1 No. 11, p. 2): the
    // letter 6.2 allows (p. 6) says which it is, d for the hole and c for the slot (T A.4 No. 5, p. 11, 12). Two
    // legs are refused (`equal_legs_only`) before anything is written before either.
    sizes: Sizes { leg: "", throat: None, deep: None, unequal_legs: ["", ""], depth: ["", ""], hole: ["d", "c"] },
    by_leg: true,
    // e is the clear space (324 T4, p. 6), of spots and round plugs centre to centre (T A.4 No. 5 and 6, p. 12)
    lengths: Lengths { count: true, counted_outside: &[], centres: false, write: gb_lengths, spots: Some(gb_spots) },
    staggered: Staggered::Zed,
    // 324 A.2.2.4 (p. 10)
    tail_between: "/",
    rules: Rules {
        smaller_leg_first: false,
        equal_legs_only: true,
        // 12212 6.4 (p. 18)
        needs_count: false,
        contour_past_angle: false,
        finishing: &[],
        // neither the depth a plug is filled to nor the thickness of a surfacing layer is in 324 T4 (p. 6)
        no_filling: true,
        no_size: &[Kind::Surfacing],
        // the back run's sign on the other line of the pair (324 T A.3 No. 1, p. 9); its order is left open
        back_run: BackRun::Tail { after: "back run", before: None },
        tacks: None,
        told: Some(told),
        drawn: Drawn {
            // 12212 T1 (p. 5): 0.25 beside 0.35 up to 1 beside 1.4
            line_width: 0.7,
            // 12212 F12 (p. 4)
            dashes: [9.0, 3.0],
            // 12212 T3 No. 8 (p. 12), T6 No. 4 (p. 16)
            lines_to_centre: true,
            signs: gb_signs,
            contours: Some(Contours { draw: gb_contour, room: gb_contour_room }),
            flag: gb_flag,
            // 25 u high outside its strokes, the arms 10 u (12212 T3 No. 11, p. 12)
            zed: [1.2, 0.5, 1.0],
            // 324 6.2, F4 (p. 6, 7)
            gap_outside: true,
            // 12212 T6 No. 1 (p. 15) and No. 4 (p. 16)
            middles_in_line: true,
            // 324 T3 No. 5 and 6 (p. 4)
            lettered_backing: true,
            // 5 u past the elbow, before the size (12212 T6 No. 6, p. 17, measured), 12 u wide and 10 u high (T3
            // No. 7, p. 12)
            three_sides: Some([0.5, 1.2, 1.0]),
        },
    },
};

/// 324 T1 (p. 1 to 3) and 12212 T4 (p. 13) have no sign for a stud or a stake weld, 324 T3 (p. 4) none for a root
/// reinforcement.
fn gb_sign(kind: Kind) -> Result<Kind> {
    match kind {
        Kind::Stud => Err(Invalid("GB/T 324 has no sign for a stud weld")),
        Kind::Stake => Err(Invalid("GB/T 324 has no sign for a stake weld")),
        Kind::MeltThrough => Err(Invalid("GB/T 324 has no sign for a root reinforcement (melt-through)")),
        kind => Ok(kind),
    }
}

/// n×l(e) (324 F4, p. 7), l(e) with no count (12212 T7 No. 1, p. 20).
fn gb_lengths(count: Option<&str>, length: &str, space: &str) -> String {
    match count {
        Some(count) => format!("{count}×{length}({space})"),
        None => format!("{length}({space})"),
    }
}

/// n×(e) (324 T A.4 No. 5 and 6, p. 12).
fn gb_spots(count: &str, spacing: &str) -> String {
    format!("{count}×({spacing})")
}

/// Half the chord of the back run's arc, of radius 8 u and 4.5 u deep to the middle of its stroke (5 u outside
/// it): the root of 8² - 3.5², and half the angle the arc spans, that of the cosine 3.5 / 8.
const BACK_RUN_HALF: f64 = 0.719_374_728_496_908;
const BACK_RUN_ANGLE: f64 = 1.117_979_732_049_971;

/// 12212 F12 (p. 4), T2 (p. 6 to 9), T3 No. 5 (p. 11) and T4 (p. 13), to the middle of the strokes.
fn gb_sign_size(kind: Kind, g: f64) -> Result<(f64, f64)> {
    // twice the cotangent of 60 degrees: how wide a V is for its depth
    const V: f64 = 1.154_700_538_379_251_7;
    let (w, h) = match gb_sign(kind)? {
        Kind::Fillet => (0.9, 0.9),
        Kind::SquareButt => (0.7, 1.0),
        Kind::SingleVButt => (V, 1.0),
        Kind::SingleBevelButt => (1.0, 1.0),
        Kind::VBroadRootButt => (0.6 * V, 1.0),
        // (its note sends to the bevel's 45 degrees; it is drawn flatter)
        Kind::BevelBroadRootButt => (0.6, 1.0),
        Kind::SingleUButt => (0.9, 1.0),
        Kind::SingleJButt => (0.45, 1.0),
        Kind::FlareVButt => (2.0, 1.0),
        Kind::FlareBevelButt => (1.15, 1.0),
        Kind::Edge => (0.6, 1.0),
        Kind::Plug => (1.2, 0.7),
        Kind::Spot | Kind::ResistanceSpot | Kind::Seam | Kind::ResistanceSeam => (1.3, 1.3),
        Kind::Surfacing => (2.6, 0.65),
        Kind::BackingRun => (2.0 * BACK_RUN_HALF, 0.45),
        Kind::BackingStrip => (1.5, 0.8),
        // (refused above)
        Kind::Stud | Kind::Stake | Kind::MeltThrough => (1.0, 1.0),
    };
    Ok((w * g, h * g))
}

/// The signs GB/T draws in proportions of its own, at `x` along the line and `y` off it, `w` wide and `h` high
/// (below 0: under the line); the others are only of its sizes. An edge weld's three lines are drawn for
/// [`Standard::edge_closed`].
fn gb_signs(items: &mut Vec<Item>, kind: Kind, x: f64, y: f64, w: f64, h: f64, d: f64) {
    let sign = h.signum();
    match kind {
        // 12212 T2 No. 5 (p. 6): the stem 4 of 10
        Kind::VBroadRootButt => {
            let (middle, root) = (x + w / 2.0, y + 0.4 * h);
            stroke(items, vec![line(middle, y, middle, root)], false, d);
            stroke(items, vec![line(x, y + h, middle, root), line(middle, root, x + w, y + h)], false, d);
        }
        // No. 6 (p. 7)
        Kind::BevelBroadRootButt => {
            stroke(items, vec![line(x, y, x, y + h)], false, d);
            stroke(items, vec![line(x, y + 0.4 * h, x + w, y + h)], false, d);
        }
        // No. 7: the stem 3 of 10, the walls up from the middle of the round
        Kind::SingleUButt => {
            let (middle, radius) = (x + w / 2.0, w / 2.0);
            let centre = y + 0.3 * h + sign * radius;
            stroke(items, vec![line(middle, y, middle, y + 0.3 * h)], false, d);
            let round = Seg2::Arc { center: Vec2::new(middle, centre), radius, start: PI, sweep: sign * PI };
            stroke(items, vec![line(x, y + h, x, centre), round, line(x + w, centre, x + w, y + h)], false, d);
        }
        // No. 8, as No. 7
        Kind::SingleJButt => {
            let centre = y + 0.3 * h + sign * w;
            stroke(items, vec![line(x, y, x, y + h)], false, d);
            let round = Seg2::Arc { center: Vec2::new(x, centre), radius: w, start: -sign * FRAC_PI_2, sweep: sign * FRAC_PI_2 };
            stroke(items, vec![round, line(x + w, centre, x + w, y + h)], false, d);
        }
        // T4 No. 1 and 2 (p. 13): quarter rounds of 8.5 on feet 1.5 high, which stand 3 apart
        Kind::FlareVButt | Kind::FlareBevelButt => {
            let (foot, radius) = (y + 0.15 * h, 0.85 * h.abs());
            if kind == Kind::FlareVButt {
                let round = Seg2::Arc { center: Vec2::new(x, foot), radius, start: sign * FRAC_PI_2, sweep: -sign * FRAC_PI_2 };
                stroke(items, vec![round, line(x + radius, foot, x + radius, y)], false, d);
            } else {
                stroke(items, vec![line(x, y, x, y + h)], false, d);
            }
            let inner = x + w - radius;
            let round = Seg2::Arc { center: Vec2::new(x + w, foot), radius, start: PI, sweep: -sign * FRAC_PI_2 };
            stroke(items, vec![line(inner, y, inner, foot), round], false, d);
        }
        // T2 No. 13 (p. 8): two bars 20 long and 5 apart on a circle of 13
        Kind::Seam | Kind::ResistanceSeam => {
            let (middle, centre, u) = (x + w / 2.0, y + h / 2.0, w / 13.0);
            stroke(items, vec![Seg2::Arc { center: Vec2::new(middle, centre), radius: w / 2.0, start: 0.0, sweep: TAU }], true, d);
            for off in [-2.5 * u, 2.5 * u] {
                stroke(items, vec![line(middle - 10.0 * u, centre + off, middle + 10.0 * u, centre + off)], false, d);
            }
        }
        // T2 No. 9 (p. 7): an arc and its own straight edge on the line
        Kind::BackingRun => {
            let (middle, radius) = (x + w / 2.0, w / 2.0 * (0.8 / BACK_RUN_HALF));
            let center = Vec2::new(middle, y - h * (0.35 / 0.45));
            let round = Seg2::Arc { center, radius, start: sign * (FRAC_PI_2 + BACK_RUN_ANGLE), sweep: -2.0 * sign * BACK_RUN_ANGLE };
            stroke(items, vec![round, line(x + w, y, x, y)], true, d);
        }
        // T3 No. 5 and 6 (p. 11, 12): open at the line
        Kind::BackingStrip => elementary(items, Kind::Plug, x, y, w, h, d),
        _ => elementary(items, kind, x, y, w, h, d),
    }
}

/// How far a contour sign stands off the weld's face, in `g`: 12212 gives no number, its figures measure some
/// 4 u over a groove and beside a fillet (T6 No. 6, p. 17).
const CONTOUR_OFF: f64 = 0.4;

/// The contour signs (12212 T3 No. 1 to 4, p. 10, 11) of the sign of `kind` that stands at `x` and `y`, `w`
/// wide and `h` high: a bar 15 u long; an arc of 7.5 u, a quarter round beside a fillet and 110 degrees over
/// any other sign (measured, 12.5 u wide); two half rounds of 6.5 u with a stem to 17 u over their lowest
/// points. Beside a fillet each is turned to its face, 45 degrees.
fn gb_contour(items: &mut Vec<Item>, contour: Contour, kind: Kind, [x, y, w, h]: [f64; 4], g: f64, d: f64) {
    // half the arc's angle, and its cosine
    const OVER_A_GROOVE: (f64, f64) = (0.959_931_088_596_881_3, 0.573_576_436_351_046);
    const BESIDE_A_FILLET: (f64, f64) = (FRAC_PI_4, FRAC_1_SQRT_2);
    let sign = h.signum();
    let fillet = kind == Kind::Fillet;
    // the middle of the face, the way along it, the way out from it, and how far the first is turned
    let (face, along, out, turn) = if fillet {
        let (along, out) = (Vec2::new(FRAC_1_SQRT_2, -sign * FRAC_1_SQRT_2), Vec2::new(FRAC_1_SQRT_2, sign * FRAC_1_SQRT_2));
        (Vec2::new(x + w / 2.0, y + h / 2.0), along, out, -sign * FRAC_PI_4)
    } else {
        (Vec2::new(x + w / 2.0, y + h), Vec2::new(1.0, 0.0), Vec2::new(0.0, sign), 0.0)
    };
    let at = |a: f64, o: f64| face + along * (a * g) + out * ((CONTOUR_OFF + o) * g);
    // (an angle is taken from the way along towards the way out)
    let arc = |center: Vec2, radius: f64, from: f64, by: f64| Seg2::Arc { center, radius: radius * g, start: turn + sign * from, sweep: sign * by };
    let (half, cosine) = if fillet { BESIDE_A_FILLET } else { OVER_A_GROOVE };
    match contour {
        Contour::Flush => stroke(items, vec![Seg2::Line { a: at(-0.75, 0.0), b: at(0.75, 0.0) }], false, d),
        Contour::Concave => stroke(items, vec![arc(at(0.0, 0.75), 0.75, -FRAC_PI_2 - half, 2.0 * half)], false, d),
        Contour::Convex => stroke(items, vec![arc(at(0.0, -0.75 * cosine), 0.75, FRAC_PI_2 + half, -2.0 * half)], false, d),
        Contour::ToesBlended => {
            stroke(items, vec![arc(at(-0.65, 0.65), 0.65, PI, PI), arc(at(0.65, 0.65), 0.65, PI, PI)], false, d);
            stroke(items, vec![Seg2::Line { a: at(0.0, 0.65), b: at(0.0, 1.7) }], false, d);
        }
    }
}

/// How far [`gb_contour`] reaches off a sign, in `g`: an arc over a groove rises 7.5 × (1 - 0.5736) = 3.2 u.
fn gb_contour_room(contour: Contour) -> f64 {
    CONTOUR_OFF
        + match contour {
            Contour::Flush => 0.0,
            Contour::Convex | Contour::Concave => 0.32,
            Contour::ToesBlended => 1.7,
        }
}

/// The field weld's flag: right-angled, 10 u high along its pole and 15 u long at its level lower edge (12212
/// T3 No. 9, p. 12). That edge stands 10 u over the line (T6 No. 3, p. 16; F20, p. 19; T3 draws it at 5 with no
/// number, where the all-around circle ends), and `lift` higher.
fn gb_flag(items: &mut Vec<Item>, from: f64, lift: f64, g: f64, d: f64) {
    let (foot, top) = (g + lift, 2.0 * g + lift);
    stroke(items, vec![line(0.0, from, 0.0, top)], false, d);
    let outer = Loop2 { segs: vec![line(0.0, top, 0.0, foot), line(0.0, foot, 1.5 * g, foot), line(1.5 * g, foot, 0.0, top)] };
    items.push(Item::Fill { region: Region2 { outer, holes: Vec::new() } });
}

/// What it has no sign or no rule for.
fn told(weld: &WeldSettings, symbol: &Weld, mm_per_unit: f64) -> Vec<String> {
    let sides: Vec<&WeldSide> = [&symbol.arrow_side, &symbol.other_side].into_iter().flatten().collect();
    let any = |of: fn(&WeldSide) -> bool| sides.iter().any(|side| of(side));
    let stud = any(|side| side.kind == Kind::Stud);
    let stake = any(|side| side.kind == Kind::Stake);
    // (made by hand; from the weld's own settings that side is not made)
    let melt = any(|side| side.kind == Kind::MeltThrough);
    let root = !melt && weld.weld_type == "butt" && weld.root == "melt_through" && weld.penetration != "partial" && weld.root_height.is_some();
    let unlettered = any(|side| side.kind == Kind::BackingStrip) && Strip::of(&weld.root).is_none();
    let unequal = any(|side| matches!(side.size, Some(Size::UnequalLegs { first_mm, second_mm }) if first_mm != second_mm));
    // (a throat with penetration is a leg by now, in the corner it lies in: `WeldSettings::symbol_in_corners`)
    let own = weld.other_side.as_ref().filter(|_| weld.both_sides).map(|own| (&own.weld_type, &own.size));
    let deep = any(|side| matches!(side.size, Some(Size::DeepPenetrationThroat { .. })))
        || std::iter::once((&weld.weld_type, &weld.size)).chain(own).any(|(kind, size)| kind == "fillet" && size.contains_key("s"));
    let filled = any(|side| side.kind == Kind::Plug && side.size.and_then(Size::filling).is_some());
    let layer = any(|side| side.kind == Kind::Surfacing && side.size.is_some());
    let no_length = any(|side| matches!(side.size, Some(Size::Hole { slot: true, .. })) && side.length_mm.is_none());
    let shut = sides.is_empty() && symbol.tail.as_ref().is_some_and(|tail| tail.contains(HOLE_SHUT));
    let tack = sides.is_empty() && weld.weld_type == "tack";
    [
        (stud, "GB/T 324 has no sign for a stud weld: no symbol is drawn"),
        (stake, "GB/T 324 has no sign for a stake weld: no symbol is drawn"),
        (melt, "GB/T 324 has no sign for a root reinforcement (melt-through): no symbol is drawn"),
        (root, "GB/T 324 has no sign for a root reinforcement (melt-through): give its height in the drawing"),
        (unlettered, "GB/T 324 has no sign for a backing strip without M (stays) or MR (removed): no symbol is drawn"),
        (unequal, "GB/T 324 has no form for a fillet with two different legs: no symbol is drawn"),
        (deep, "GB/T 324 has no form for a fillet's penetration: the symbol gives the leg alone"),
        (filled, "GB/T 324 has no form for the depth a plug is filled to: the symbol leaves it out"),
        (no_length, "GB/T 324 reads no length as the whole length of the part (6.3): give the length of each slot in the drawing"),
        (layer, "GB/T 324 has no form for the thickness of a surfacing layer: the symbol shows its sign without it"),
        (shut, "GB/T 324 has no sign for a hole welded shut: the symbol is a line with the words in its tail"),
        (tack, "GB/T 324 has no sign for a tack weld: the symbol is a line with the words in its tail"),
        (size_step(mm_per_unit) < 0.1, "GB/T 324 has no form for inches: state the unit of the numbers on the drawing"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, what)| what.to_owned())
    .collect()
}

#[cfg(test)]
#[path = "gb_tests.rs"]
mod tests;
