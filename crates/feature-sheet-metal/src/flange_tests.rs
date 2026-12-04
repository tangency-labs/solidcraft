//! The flange reach from a bend: one panel at a time, and the least over a flat's panels.

use super::*;
use solidcraft_math::Loop2;
use std::f64::consts::{FRAC_PI_2, PI};

fn p(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// A straight-sided loop through `pts`, each segment a line to the next point.
fn lines(pts: &[(f64, f64)]) -> Loop2 {
    let corners: Vec<Vec2> = pts.iter().map(|&(x, y)| p(x, y)).collect();
    Loop2 { segs: corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect() }
}

fn plain(outer: Loop2) -> Region2 {
    Region2 { outer, holes: Vec::new() }
}

/// The bend zone of the flange tests: along the x axis from 0 to 10, a millimetre either side of
/// its centre line, which runs from (0, 0) to (10, 0). The flange stands above it (the left of the
/// line), a base panel below.
fn zone() -> Region2 {
    plain(lines(&[(0.0, -1.0), (10.0, -1.0), (10.0, 1.0), (0.0, 1.0)]))
}

fn reach_above(panel: &Region2, inset: f64) -> Option<(f64, f64)> {
    panel_reach(panel, &zone(), p(0.0, 0.0), p(10.0, 0.0), true, inset).map(|r| (r.from_edge, r.from_line))
}

fn near(got: Option<(f64, f64)>, edge: f64) {
    let (e, l) = got.expect("a reach");
    assert!((e - edge).abs() < 1e-9, "from the edge {e}, not {edge}");
    assert!((l - (edge + 1.0)).abs() < 1e-9, "from the line {l}, not {}", edge + 1.0);
}

/// A rectangular flange reaches its height from the edge of the zone and one more millimetre
/// (the zone's half width) from the bend's centre line; the base on the other side of the bend,
/// asked from its own side, reaches its own height.
#[test]
fn flange_reach_of_a_rectangle_is_its_height() {
    let flange = plain(lines(&[(0.0, 1.0), (10.0, 1.0), (10.0, 21.0), (0.0, 21.0)]));
    near(reach_above(&flange, 0.0), 20.0);
    let base = plain(lines(&[(0.0, -31.0), (10.0, -31.0), (10.0, -1.0), (0.0, -1.0)]));
    let below = panel_reach(&base, &zone(), p(0.0, 0.0), p(10.0, 0.0), false, 0.0).unwrap();
    assert!((below.from_edge - 30.0).abs() < 1e-9 && (below.from_line - 31.0).abs() < 1e-9);
    // A panel on the other side of the line is no flange of this side.
    assert_eq!(panel_reach(&base, &zone(), p(0.0, 0.0), p(10.0, 0.0), true, 0.0), None);
    assert_eq!(reach_above(&base, 0.0), None);
}

/// A flange whose far edge slants reaches as far as its short side.
#[test]
fn flange_reach_of_a_tapered_flange_is_its_short_side() {
    let flange = plain(lines(&[(0.0, 1.0), (10.0, 1.0), (10.0, 9.0), (0.0, 16.0)]));
    near(reach_above(&flange, 0.0), 8.0);
}

/// A notch cut through to the far edge shortens the reach to the notch's floor; a hole inside the
/// panel does not.
#[test]
fn flange_reach_counts_a_notch_to_the_edge_and_not_a_hole() {
    let notched = plain(lines(&[(0.0, 1.0), (10.0, 1.0), (10.0, 21.0), (6.0, 21.0), (6.0, 15.0), (4.0, 15.0), (4.0, 21.0), (0.0, 21.0)]));
    near(reach_above(&notched, 0.0), 14.0);
    let holed = Region2 {
        outer: lines(&[(0.0, 1.0), (10.0, 1.0), (10.0, 21.0), (0.0, 21.0)]),
        holes: vec![lines(&[(4.0, 3.0), (4.0, 7.0), (6.0, 7.0), (6.0, 3.0)])],
    };
    near(reach_above(&holed, 0.0), 20.0);
}

/// A wall slanting in over the panel shortens the reach near it to nothing; leaving the ends of
/// the bend out keeps it from deciding the least.
#[test]
fn flange_reach_inset_leaves_the_corners_out() {
    let chamfered = plain(lines(&[(0.0, 1.0), (10.0, 1.0), (8.0, 21.0), (2.0, 21.0)]));
    near(reach_above(&chamfered, 0.0), 0.0);
    near(reach_above(&chamfered, 2.0), 20.0);
    // Insets that meet leave the middle point.
    near(reach_above(&chamfered, 9.0), 20.0);
    assert_eq!(reach_above(&chamfered, -1.0), None);
    assert_eq!(reach_above(&chamfered, f64::NAN), None);
}

/// Arcs are exact: a round tip reaches its shoulders' height; a round bite out of the far edge
/// reaches to its lowest point, which is in no end of the arc.
#[test]
fn flange_reach_of_arcs_is_exact() {
    let round = plain(Loop2 {
        segs: vec![
            Seg2::Line { a: p(0.0, 1.0), b: p(10.0, 1.0) },
            Seg2::Line { a: p(10.0, 1.0), b: p(10.0, 11.0) },
            Seg2::Arc { center: p(5.0, 11.0), radius: 5.0, start: 0.0, sweep: PI },
            Seg2::Line { a: p(0.0, 11.0), b: p(0.0, 1.0) },
        ],
    });
    near(reach_above(&round, 0.0), 10.0);
    let bitten = plain(Loop2 {
        segs: vec![
            Seg2::Line { a: p(0.0, 1.0), b: p(10.0, 1.0) },
            Seg2::Line { a: p(10.0, 1.0), b: p(10.0, 21.0) },
            Seg2::Line { a: p(10.0, 21.0), b: p(8.0, 21.0) },
            Seg2::Arc { center: p(5.0, 21.0), radius: 3.0, start: 0.0, sweep: -PI },
            Seg2::Line { a: p(2.0, 21.0), b: p(0.0, 21.0) },
            Seg2::Line { a: p(0.0, 21.0), b: p(0.0, 1.0) },
        ],
    });
    near(reach_above(&bitten, 0.0), 17.0);
}

/// A rounded relief that only touches the measured stretch from outside is no reach: the stretch
/// is `[1, 8]` (inset 1 on a bend of 10), the panel's edge runs along it to (8, 1) and then
/// rounds up and away over x > 8 on a radius-2 arc about (8, 3); the arc's lowest point is its
/// start, (8, 1), on the stretch's end. The flange reaches its full 20 mm, not 0. (An arc that
/// runs over the stretch still decides it: `flange_reach_of_arcs_is_exact`.)
#[test]
fn flange_reach_ignores_an_arc_that_only_touches_the_stretch_from_outside() {
    let relieved = plain(Loop2 {
        segs: vec![
            Seg2::Line { a: p(0.0, 1.0), b: p(8.0, 1.0) },
            Seg2::Arc { center: p(8.0, 3.0), radius: 2.0, start: -FRAC_PI_2, sweep: FRAC_PI_2 },
            Seg2::Line { a: p(10.0, 3.0), b: p(10.0, 21.0) },
            Seg2::Line { a: p(10.0, 21.0), b: p(0.0, 21.0) },
            Seg2::Line { a: p(0.0, 21.0), b: p(0.0, 1.0) },
        ],
    });
    near(reach_above(&relieved, 1.0), 20.0);
}

/// A free-form boundary has no closed form: no reach, never a guess.
#[test]
fn flange_reach_of_a_free_form_boundary_is_none() {
    let curved = plain(Loop2 {
        segs: vec![
            Seg2::Line { a: p(0.0, 1.0), b: p(10.0, 1.0) },
            Seg2::Cubic { p0: p(10.0, 1.0), p1: p(12.0, 8.0), p2: p(-2.0, 8.0), p3: p(0.0, 1.0) },
        ],
    });
    assert_eq!(reach_above(&curved, 0.0), None);
    let flange = plain(lines(&[(0.0, 1.0), (10.0, 1.0), (10.0, 21.0), (0.0, 21.0)]));
    assert_eq!(panel_reach(&flange, &zone(), p(0.0, 0.0), p(0.0, 0.0), true, 0.0), None);
    assert_eq!(panel_reach(&flange, &zone(), p(f64::NAN, 0.0), p(10.0, 0.0), true, 0.0), None);
}

/// An axis-aligned rectangle from `lo` to `hi`, counter-clockwise.
fn rectangle(lo: (f64, f64), hi: (f64, f64)) -> Region2 {
    plain(lines(&[lo, (hi.0, lo.1), hi, (lo.0, hi.1)]))
}

/// Two panels stand against the zone's edge on the same side: one reaches 20 mm, the other has a
/// cubic far edge. The reach is unknown (`None`), not the 20 mm of the one that can be measured;
/// a free-form panel that is not against that side of the bend is no part of it.
#[test]
fn flange_reach_is_unknown_when_a_panel_against_the_bend_cannot_be_measured() {
    let zone = rectangle((0.0, 29.0), (10.0, 31.0));
    let straight = rectangle((0.0, 31.0), (5.0, 51.0));
    let curved = plain(Loop2 {
        segs: vec![
            Seg2::Line { a: p(5.0, 31.0), b: p(10.0, 31.0) },
            Seg2::Cubic { p0: p(10.0, 31.0), p1: p(12.0, 38.0), p2: p(3.0, 38.0), p3: p(5.0, 31.0) },
        ],
    });
    let on = |panels: &[Region2]| flange_reach(panels, &zone, p(0.0, 30.0), p(10.0, 30.0), true, 0.0);
    let alone = on(std::slice::from_ref(&straight)).expect("a reach");
    assert!((alone.from_edge - 20.0).abs() < 1e-9, "{alone:?}");
    assert_eq!(on(&[straight.clone(), curved]), None);
    // A free-form panel far off the bend (on the other side of the line) is skipped.
    let far = plain(Loop2 {
        segs: vec![
            Seg2::Line { a: p(0.0, 5.0), b: p(10.0, 5.0) },
            Seg2::Cubic { p0: p(10.0, 5.0), p1: p(12.0, 12.0), p2: p(-2.0, 12.0), p3: p(0.0, 5.0) },
        ],
    });
    let skipped = on(&[straight, far]).expect("a reach");
    assert!((skipped.from_edge - 20.0).abs() < 1e-9, "{skipped:?}");
}

/// The panels a zone cuts from a flat: a 10 wide strip, a zone from y = 29 to 31, a 20 mm flange
/// (from y = 31 to 51) and a 29 mm base. The reach is from the zone's edge, and from the centre
/// line one more millimetre; a hole in the flange does not shorten it; a cut-out to its edge does.
#[test]
fn flange_reach_across_the_panels_a_zone_cuts_from_a_flat() {
    let zone = rectangle((0.0, 29.0), (10.0, 31.0));
    let reach = |flange: Region2| {
        let panels = [flange, rectangle((0.0, 0.0), (10.0, 29.0))];
        let on = |left| flange_reach(&panels, &zone, p(0.0, 30.0), p(10.0, 30.0), left, 0.0);
        (on(true), on(false))
    };
    let (flange, base) = reach(rectangle((0.0, 31.0), (10.0, 51.0)));
    let (flange, base) = (flange.expect("a flange"), base.expect("a base"));
    assert!((flange.from_edge - 20.0).abs() < 1e-9, "{flange:?}");
    assert!((flange.from_line - 21.0).abs() < 1e-9, "{flange:?}");
    assert!((base.from_edge - 29.0).abs() < 1e-9, "{base:?}");
    let mut holed = rectangle((0.0, 31.0), (10.0, 51.0));
    holed.holes.push(lines(&[(4.0, 40.0), (4.0, 44.0), (6.0, 44.0), (6.0, 40.0)]));
    assert!((reach(holed).0.expect("a flange").from_edge - 20.0).abs() < 1e-9);
    let notched = plain(lines(&[(0.0, 31.0), (10.0, 31.0), (10.0, 51.0), (6.0, 51.0), (6.0, 45.0), (4.0, 45.0), (4.0, 51.0), (0.0, 51.0)]));
    assert!((reach(notched).0.expect("a flange").from_edge - 14.0).abs() < 1e-9);
}
