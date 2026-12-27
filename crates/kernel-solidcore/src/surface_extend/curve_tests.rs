//! Tests of the extension up to a curve ([`super::extend_up_to_curve`]), against hand values.

use super::*;
use crate::{measure, patch_region};
use cad_geom::det::DetMath;
use solidcore_record::{Loop2, Region2, Seg2, Vec2};
use solidcraft_geom::bspline::HPoint;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

const MODES: [ExtendMode; 3] = [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature];

fn at(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}
fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-9)
}
fn area(b: &Body) -> f64 {
    measure(b).unwrap().area
}
fn line(a: Vec3, b: Vec3) -> Vec<PathSeg> {
    vec![PathSeg::Line { a, b }]
}
/// The arc about the upright axis through `center`, from `a` round by `angle`.
fn arc(a: Vec3, center: Vec3, angle: f64) -> PathSeg {
    PathSeg::Arc { a, center, axis: Vec3::Z, angle }
}
/// The 20 x 20 square on XY, corners (0, 0) and (20, 20).
fn sheet() -> Body {
    let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]);
    patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap()
}
/// The cylinder of radius 10 about Z from angle 0 round by `sweep`, heights 0 to 20.
fn cylinder(sweep: f64) -> Body {
    let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep }];
    crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap()
}
fn up_to(body: &Body, picks: &[Vec3], curves: &[Vec<PathSeg>], mode: ExtendMode) -> Result<(Body, Vec<ExtendNote>)> {
    extend_up_to_curve(body, picks, curves.to_vec(), mode, true)
}
/// How far (25, 30) is from the parabola y = x² / 20.
const NATURAL_GAP: f64 = 0.467_732_017_572_484_8;
const EDGE: [Vec3; 1] = [Vec3 { x: 20.0, y: 10.0, z: 0.0 }];

/// The edge x = 20 up to the line x = 27: 27 x 20 = 540 in each mode, and nothing to say. Drawn just as
/// long as the edge the same: its ends are the new edge's.
#[test]
fn a_flat_sheet_goes_up_to_a_line_on_its_plane() {
    for mode in MODES {
        for [from, to] in [[-1.0, 21.0], [0.0, 20.0]] {
            let (out, notes) = up_to(&sheet(), &EDGE, &[line(at(27.0, from, 0.0), at(27.0, to, 0.0))], mode).unwrap();
            assert!(rel(area(&out), 540.0) < 1e-9, "{mode:?}: {}", area(&out));
            assert!(notes.is_empty(), "{mode:?}: {notes:?}");
        }
    }
}

/// A line that crosses the picked edge is where the sheet ends all along: longer on one side of the crossing and
/// trimmed on the other. x = 19.5 + 0.3 y leaves 20 · 22.5 = 450; x = 17.5 + y / 2 leaves 450 too. The arc of
/// radius 30 about (49.9, 10) dips 0.1 over the edge at its middle and leaves 49.9 · 20 less the 588.696 of
/// [`a_flat_sheet_goes_up_to_an_arc`]: 409.304.
#[test]
fn a_curve_across_the_picked_edge_ends_the_sheet_all_along() {
    let leaning = |x: f64, by: f64| line(at(x - 5.0 * by, -5.0, 0.0), at(x + 25.0 * by, 25.0, 0.0));
    let side = 30.0 * 0.5f64.sqrt();
    let dips = vec![arc(at(49.9 - side, 10.0 + side, 0.0), at(49.9, 10.0, 0.0), FRAC_PI_2)];
    let under = 998.0 - (10.0 * 800f64.sqrt() + 900.0 * (1.0f64 / 3.0).det_asin());
    for (curve, want) in [(leaning(19.5, 0.3), 450.0), (leaning(17.5, 0.5), 450.0), (dips, under)] {
        for mode in MODES {
            let (out, notes) = up_to(&sheet(), &EDGE, std::slice::from_ref(&curve), mode).unwrap();
            assert!(rel(area(&out), want) < 1e-3, "{mode:?}: {} vs {want}", area(&out)); // (measured on meshes)
            assert!(notes.is_empty(), "{mode:?}: {notes:?}");
        }
    }
}

/// The slanted line x = 25 + y / 4: the new edge slants with it, 20 · 27.5 = 550. The same curve given
/// the other way round, or in two pieces in either order with one turned round, is the same extension.
#[test]
fn a_slanted_line_in_any_order_and_direction_is_the_same_edge() {
    let p = |y: f64| at(25.0 + y / 4.0, y, 0.0);
    let forms = [
        vec![line(p(-4.0), p(24.0))],
        vec![line(p(24.0), p(-4.0))],
        vec![line(p(-4.0), p(9.0)), line(p(9.0), p(24.0))],
        vec![line(p(24.0), p(9.0)), line(p(-4.0), p(9.0))],
        vec![line(p(5.0), p(15.0)), line(p(5.0), p(-4.0)), line(p(24.0), p(15.0))],
    ];
    for curves in &forms {
        let (out, notes) = up_to(&sheet(), &EDGE, curves, ExtendMode::Natural).unwrap();
        assert!(rel(area(&out), 550.0) < 1e-9, "{curves:?}: {}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 30.0).abs() < 1e-6, "{curves:?}");
        assert!(notes.is_empty(), "{curves:?}: {notes:?}");
    }
}

/// The arc of radius 30 about (0, 10): the new edge is x = √(900 − (y − 10)²), so the sheet is
/// 10 √800 + 900 asin(1/3) = 588.696 in area, farthest out at x = 30.
#[test]
fn a_flat_sheet_goes_up_to_an_arc() {
    let center = at(0.0, 10.0, 0.0);
    let side = 30.0 * 0.5f64.sqrt();
    let curve = vec![arc(at(side, 10.0 - side, 0.0), center, FRAC_PI_2)];
    let want = 10.0 * 800f64.sqrt() + 900.0 * (1.0f64 / 3.0).det_asin();
    for mode in MODES {
        let (out, notes) = up_to(&sheet(), &EDGE, std::slice::from_ref(&curve), mode).unwrap();
        assert!(rel(area(&out), want) < 1e-3, "{mode:?}: {} vs {want}", area(&out)); // (measured on meshes)
        assert!((measure(&out).unwrap().bbox.max.x - 30.0).abs() < 1e-4, "{mode:?}");
        assert!(notes.is_empty(), "{mode:?}: {notes:?}");
    }
}

/// A line that meets the edge at its corner (20, 0) and leaves it: x = 20 + 0.3 y. The sheet grows by
/// the wedge between them, 6 · 20 / 2 = 60, to 460. Drawn past the corner or from it, the same.
#[test]
fn a_line_that_meets_the_edge_at_its_corner_adds_the_wedge() {
    let p = |y: f64| at(20.0 + 0.3 * y, y, 0.0);
    for from in [-5.0, 0.0] {
        let (out, notes) = up_to(&sheet(), &EDGE, &[line(p(from), p(25.0))], ExtendMode::Natural).unwrap();
        assert!(rel(area(&out), 460.0) < 1e-6, "{from}: {}", area(&out));
        assert!(notes.is_empty(), "{from}: {notes:?}");
    }
}

/// A curve that runs along the edge itself as far as y = 10 and then leaves it, to x = 26 at y = 20: the sheet
/// grows by the wedge past y = 10 alone, 6 · 10 / 2 = 30, to 430, and nothing is said.
#[test]
fn a_curve_along_part_of_the_edge_adds_the_rest() {
    let curve =
        vec![PathSeg::Line { a: at(20.0, -5.0, 0.0), b: at(20.0, 10.0, 0.0) }, PathSeg::Line { a: at(20.0, 10.0, 0.0), b: at(29.0, 25.0, 0.0) }];
    let (out, notes) = up_to(&sheet(), &EDGE, &[curve], ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 430.0) < 1e-6 && notes.is_empty(), "{} {notes:?}", area(&out));
}

/// The quarter cylinder's top arc up to the slanted ellipse z = 26 + 0.3 x on the cylinder, at its size, a
/// tenth and a hundredth of it: the new edge is the ellipse, up to z = 29 at x = 10. The kernel places
/// that edge within its working tolerance whatever the size (2e-6 mm off was measured on a cylinder of radius
/// 0.1), which on a small sheet is more than half of what Stitch closes: still nothing to say. One
/// that lies outside the cylinder by 3 % of its radius is told at every size.
#[test]
fn a_small_sheet_up_to_a_curve_on_it_has_nothing_to_say() {
    for k in [1.0, 0.1, 0.01] {
        let round = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0 * k, start: 0.0, sweep: FRAC_PI_2 }];
        let tube = crate::extrude_sheet(&Plane::XY, &[round], 0.0, 20.0 * k).unwrap();
        let ellipse = |out: f64| {
            let (r, w) = (10.0 * k + out, 0.5f64.sqrt());
            let p = |x: f64, y: f64, w: f64| HPoint { x: x * w, y: y * w, z: (26.0 * k + 0.3 * x) * w, w };
            vec![PathSeg::Bezier(crate::point_path::SpaceBezier::new(&[p(r, 0.0, 1.0), p(r, r, w), p(0.0, r, 1.0)]).unwrap())]
        };
        let d = 10.0 * k * 0.5f64.sqrt();
        let pick = [at(d, d, 20.0 * k)];
        let (out, notes) = up_to(&tube, &pick, &[ellipse(0.0)], ExtendMode::Natural).unwrap();
        assert!(notes.is_empty(), "{k}: {notes:?}");
        assert!((measure(&out).unwrap().bbox.max.z - 29.0 * k).abs() < 1e-4 * k + 2e-5, "{k}: {:?}", measure(&out).unwrap().bbox);
        let (_, notes) = up_to(&tube, &pick, &[ellipse(0.3 * k)], ExtendMode::Natural).unwrap();
        assert!(notes.iter().any(|n| matches!(n, ExtendNote::PassesCurveBy { .. })), "{k}: {notes:?}");
    }
}

/// The quarter cylinder: its straight edge at 90° up to the upright line at 120°, 10 · 2π/3 · 20, and its
/// top arc up to the arc 6 above it, 10 · π/2 · 26. Neither is off the surface.
#[test]
fn a_cylinder_strip_goes_up_to_curves_on_it() {
    let c = cylinder(FRAC_PI_2);
    let y = 5.0 * 3f64.sqrt();
    let (round, notes) = up_to(&c, &[at(0.0, 10.0, 10.0)], &[line(at(-5.0, y, -1.0), at(-5.0, y, 21.0))], ExtendMode::Natural).unwrap();
    let want = 10.0 * (2.0 * PI / 3.0) * 20.0;
    assert!(rel(area(&round), want) < 1e-3, "{} vs {want}", area(&round)); // (measured on meshes)
    assert!(notes.is_empty(), "{notes:?}");
    let d = 10.0 * 0.5f64.sqrt();
    let curve = vec![arc(at(10.0, 0.0, 26.0), at(0.0, 0.0, 26.0), FRAC_PI_2)];
    let (up, notes) = up_to(&c, &[at(d, d, 20.0)], &[curve], ExtendMode::Natural).unwrap();
    let want = 10.0 * FRAC_PI_2 * 26.0;
    assert!(rel(area(&up), want) < 1e-3, "{} vs {want}", area(&up)); // (measured on meshes)
    assert!(notes.is_empty(), "{notes:?}");
}

/// A spline sheet, the parabola y = x² / 20 for x from 0 to 20, 20 high. Continued as itself it passes
/// through (25, 31.25); continued straight, at its end's slope of 2, through (25, 30). The upright line
/// there is on the extension of that mode, and off the other's: (25, 30) is 0.467732 from the parabola, and
/// (25, 31.25) is 1.25 / √5 = 0.559017 from the straight run of slope 2.
#[test]
fn a_spline_sheet_goes_up_to_a_line_on_its_own_extension() {
    let third = 20.0 / 3.0;
    let cubic = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(third, 0.0), p2: Vec2::new(2.0 * third, third), p3: Vec2::new(20.0, 20.0) };
    let s = crate::extrude_sheet(&Plane::XY, &[vec![cubic]], 0.0, 20.0).unwrap();
    let pick = [at(20.0, 20.0, 10.0)];
    let upright = |y: f64| line(at(25.0, y, -1.0), at(25.0, y, 21.0));
    for (mode, on, off, gap) in [(ExtendMode::Natural, 31.25, 30.0, NATURAL_GAP), (ExtendMode::Tangent, 30.0, 31.25, 1.25 / 5f64.sqrt())] {
        let (out, notes) = up_to(&s, &pick, &[upright(on)], mode).unwrap();
        assert!((measure(&out).unwrap().bbox.max.x - 25.0).abs() < 1e-3, "{mode:?}");
        assert!(notes.is_empty(), "{mode:?}: {notes:?}");
        let (_, notes) = up_to(&s, &pick, &[upright(off)], mode).unwrap();
        assert!(
            matches!(notes.as_slice(), [ExtendNote::PassesCurveBy { distance, .. }] if rel(*distance, gap) < 1e-3),
            "{mode:?}: {notes:?}, not {gap}"
        );
    }
}

/// A line 3 above the sheet's plane: the sheet stays flat, its new edge under the line, 540, and the gap of
/// 3 is given. A line that rises 1 in 5 over the edge's length, from 0 to 4 above it: the largest gap, at
/// (27, 20, 0), is 20 / √26 square to the line.
#[test]
fn a_curve_off_the_extension_gives_the_measured_gap_and_no_bend() {
    let (out, notes) = up_to(&sheet(), &EDGE, &[line(at(27.0, -1.0, 3.0), at(27.0, 21.0, 3.0))], ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 540.0) < 1e-9, "{}", area(&out));
    assert!(measure(&out).unwrap().bbox.max.z.abs() < 1e-9, "flat");
    assert!(matches!(notes.as_slice(), [ExtendNote::PassesCurveBy { distance, .. }] if (distance - 3.0).abs() < 1e-6), "{notes:?}");
    let slope = |y: f64| at(27.0, y, y / 5.0);
    let (out, notes) = up_to(&sheet(), &EDGE, &[line(slope(-10.0), slope(30.0))], ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 540.0) < 1e-9, "{}", area(&out));
    let want = 20.0 / 26f64.sqrt();
    assert!(
        matches!(notes.as_slice(), [ExtendNote::PassesCurveBy { distance, at: p }]
            if (distance - want).abs() < 1e-6 && p.dist(at(27.0, 20.0, 0.0)) < 1e-6),
        "{notes:?}"
    );
}

/// The line x = 27 drawn from y = 5 to 15 only: the new edge runs on straight to the sides, 540, 5 past each
/// end, which is said, and not as a gap beside the curve. 3 above the plane as well, both are said.
#[test]
fn a_curve_shorter_than_the_edge_is_run_on_straight_and_said() {
    let (out, notes) = up_to(&sheet(), &EDGE, &[line(at(27.0, 5.0, 0.0), at(27.0, 15.0, 0.0))], ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 540.0) < 1e-9, "{}", area(&out));
    assert!(matches!(notes.as_slice(), [ExtendNote::RunsPastCurveEnd { distance, .. }] if (distance - 5.0).abs() < 1e-6), "{notes:?}");
    let (_, notes) = up_to(&sheet(), &EDGE, &[line(at(27.0, 5.0, 3.0), at(27.0, 15.0, 3.0))], ExtendMode::Natural).unwrap();
    assert!(
        matches!(notes.as_slice(), [ExtendNote::PassesCurveBy { distance, .. }, ExtendNote::RunsPastCurveEnd { distance: past, .. }]
            if (distance - 3.0).abs() < 1e-6 && (past - 5.0).abs() < 1e-6),
        "{notes:?}"
    );
}

/// Curves an extension can't end on are refused with the reason, never cut the sheet back and never build
/// something else: one across the sheet as it is (x = 15), and one the extension runs beside (y = 30, off its
/// side).
#[test]
fn a_curve_across_the_sheet_or_never_reached_is_refused() {
    for (says, curve) in [
        ("crosses the sheet itself", line(at(15.0, -1.0, 0.0), at(15.0, 21.0, 0.0))),
        ("never comes to lie under the curve", line(at(0.0, 30.0, 0.0), at(60.0, 30.0, 0.0))),
    ] {
        for mode in MODES {
            let refused = up_to(&sheet(), &EDGE, std::slice::from_ref(&curve), mode).map(|(b, n)| (area(&b), n));
            assert!(matches!(&refused, Err(KernelError::Invalid(m)) if m.contains(says)), "{says} {mode:?}: {refused:?}");
        }
    }
}

/// A U, its left arm 20 wide and 40 high, its right one from x = 40 to 60 and 60 high: 60 · 20 + 20 · 20 + 20 · 40 = 2400.
fn a_u() -> Body {
    let corners = [[0.0, 0.0], [60.0, 0.0], [60.0, 60.0], [40.0, 60.0], [40.0, 20.0], [20.0, 20.0], [20.0, 40.0], [0.0, 40.0]];
    let outer = Loop2::polygon(&corners.map(|[x, y]| Vec2::new(x, y)));
    patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap()
}

/// The left arm of a U up to a curve over it alone: the right arm, which only the curve's straight run-on
/// crosses, keeps its size. The line y = 50 adds 20 · 10, whichever way it is drawn, and as much where it is
/// drawn from x = 5 to 15 only, which is said. The quarter of the circle of radius √200 about (10, 40), from
/// (20, 50) round to (0, 50), adds the segment over that line too, 100 (π / 2 - 1); its tangent at (20, 50) meets the
/// right arm at (40, 30).
#[test]
fn one_arm_of_a_u_goes_up_to_a_curve_over_it_alone() {
    let pick = [at(10.0, 40.0, 0.0)];
    let (left, right) = (at(0.0, 50.0, 0.0), at(20.0, 50.0, 0.0));
    let bow = vec![arc(right, at(10.0, 40.0, 0.0), FRAC_PI_2)];
    for mode in MODES {
        for (what, curve, wanted, within) in [
            ("to the right", line(left, right), 2600.0, 1e-8),
            ("to the left", line(right, left), 2600.0, 1e-8),
            // (measured on meshes)
            ("bowed", bow.clone(), 2600.0 + 100.0 * (FRAC_PI_2 - 1.0), 1e-3),
        ] {
            let (out, notes) = up_to(&a_u(), &pick, &[curve], mode).unwrap();
            assert!(rel(area(&out), wanted) < within, "{what} {mode:?}: {}", area(&out));
            assert!(notes.is_empty(), "{what} {mode:?}: {notes:?}");
        }
        let (out, notes) = up_to(&a_u(), &pick, &[line(at(5.0, 50.0, 0.0), at(15.0, 50.0, 0.0))], mode).unwrap();
        assert!(rel(area(&out), 2600.0) < 1e-8, "short {mode:?}: {}", area(&out));
        assert!(matches!(notes.as_slice(), [ExtendNote::RunsPastCurveEnd { distance, .. }] if (distance - 5.0).abs() < 1e-6), "{mode:?}: {notes:?}");
    }
}

/// A line over the left arm that itself goes on over the right one, or ends inside it, still crosses the sheet.
#[test]
fn a_curve_drawn_over_the_other_arm_of_a_u_is_refused() {
    for to in [60.0, 50.0] {
        let refused = up_to(&a_u(), &[at(10.0, 40.0, 0.0)], &[line(at(0.0, 50.0, 0.0), at(to, 50.0, 0.0))], ExtendMode::Natural);
        let refused = refused.map(|(b, n)| (area(&b), n));
        assert!(matches!(&refused, Err(KernelError::Invalid(m)) if m.contains("crosses the sheet itself")), "to {to}: {refused:?}");
    }
}

/// A curve's sheet spans its heights from the curve's straight run-on, which climbs with it. The line over the left
/// arm from 4 below the U to 2 below comes to it at the right arm's edge, 20 on, so a sheet of 1 either way
/// meets that edge there and is stopped half way, though the edge is 2 above the line's end. Level with that end
/// the run-on would pass the edge by 2 and not be stopped.
#[test]
fn a_run_on_that_climbs_is_stopped_where_it_meets_the_other_arm() {
    let over_the_arm = |from: f64, to: f64| {
        let segs = vec![solidcraft_kernel_api::SpaceSeg::Line { a: at(0.0, 30.0, from), b: at(20.0, 30.0, to) }];
        let wires = vec![crate::splitface::SweptCurve { segs, along: Vec3::Z, span: Some([-1.0, 1.0]), run_on: [None; 2] }];
        run_on_to_gaps(&a_u(), &[0], &[0], &SplitTool::Curves3d { wires }, 1e-5).unwrap()
    };
    let Some(SplitTool::Curves3d { wires }) = over_the_arm(-4.0, -2.0) else { panic!("not stopped") };
    let [crate::splitface::SweptCurve { run_on: [None, Some(room)], .. }] = wires.as_slice() else { panic!("{wires:?}") };
    assert!((room - 10.0).abs() < 1e-9, "{room}");
    assert!(over_the_arm(-2.0, -2.0).is_none());
}

/// Both arms of a U picked at once: the line y = 50 is past the left one's edge and 10 short of the right one's.
/// The right arm would have to be cut back from 60 to 50, no part of it past its edge: refused, whether the line is
/// drawn over both arms or over the left one alone.
#[test]
fn a_curve_past_one_picked_edge_and_short_of_another_is_refused() {
    let picks = [at(10.0, 40.0, 0.0), at(50.0, 60.0, 0.0)];
    for to in [60.0, 20.0] {
        let refused = up_to(&a_u(), &picks, &[line(at(0.0, 50.0, 0.0), at(to, 50.0, 0.0))], ExtendMode::Natural).map(|(b, n)| (area(&b), n));
        assert!(matches!(&refused, Err(KernelError::Invalid(_))), "to {to}: {refused:?}");
    }
}

/// Bad input is refused with its reason: no curve, pieces that don't join, a point that is not finite, and
/// an Angle extension. Two ends a ten-thousandth of a mm apart are no joint, and the gap is given.
#[test]
fn curves_that_are_not_one_curve_are_refused() {
    let whole = line(at(27.0, -1.0, 0.0), at(27.0, 21.0, 0.0));
    for (curves, mode, says) in [
        (vec![], ExtendMode::Natural, "pick a curve"),
        (vec![vec![]], ExtendMode::Natural, "no points"),
        (vec![line(at(27.0, 0.0, 0.0), at(27.0, f64::NAN, 0.0))], ExtendMode::Natural, "no points"),
        (vec![whole.clone(), line(at(30.0, 0.0, 0.0), at(30.0, 20.0, 0.0))], ExtendMode::Natural, "don't join"),
        (
            vec![line(at(27.0, -1.0, 0.0), at(27.0, 9.0, 0.0)), line(at(27.0, 9.0001, 0.0), at(27.0, 21.0, 0.0))],
            ExtendMode::Natural,
            "1.00e-4 mm apart",
        ),
        (vec![whole], ExtendMode::Law, "not supported yet"),
    ] {
        let e = up_to(&sheet(), &EDGE, &curves, mode).unwrap_err().to_string();
        assert!(e.contains(says), "{says}: {e}");
    }
}

/// A closed curve round a sheet. A disc of radius 10 goes out to the circle of radius 15 on its plane, 225 π:
/// the picked rim lies in the circle's plane, so the circle is swept upright. A tube goes up to the circle 6
/// above its rim, 20 π · 26: its normals cancel out round the circle, so the circle's plane cuts it. Two
/// arcs of that circle are the same curve.
#[test]
fn a_closed_curve_round_a_disc_or_a_tube() {
    let circle = |r: f64, z: f64| -> Vec<Vec<PathSeg>> {
        let c = at(0.0, 0.0, z);
        vec![vec![arc(at(r, 0.0, z), c, PI)], vec![arc(at(-r, 0.0, z), c, PI)]]
    };
    let disc = patch_region(&Plane::XY, &Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), 10.0), holes: vec![] }).unwrap();
    let (out, notes) = up_to(&disc, &[at(0.0, 10.0, 0.0)], &circle(15.0, 0.0), ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 225.0 * PI) < 1e-3, "{}", area(&out)); // (measured on meshes)
    assert!(notes.is_empty(), "{notes:?}");
    let (out, notes) = up_to(&cylinder(TAU), &[at(0.0, 10.0, 20.0)], &circle(10.0, 26.0), ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 20.0 * PI * 26.0) < 1e-3, "{}", area(&out)); // (measured on meshes)
    assert!(notes.is_empty(), "{notes:?}");
    // A wider circle there is off the tube by 2.
    let (_, notes) = up_to(&cylinder(TAU), &[at(0.0, 10.0, 20.0)], &circle(12.0, 26.0), ExtendMode::Natural).unwrap();
    assert!(matches!(notes.as_slice(), [ExtendNote::PassesCurveBy { distance, .. }] if (distance - 2.0).abs() < 1e-4), "{notes:?}");
}

/// A tube open along one side: the cylinder from 0° round to 270°. Its straight edge at 270° goes up to the
/// upright line at 300°, 10 · 300° · 20, though the line's sweep passes through the sheet at 120° too. Its
/// top goes up to the arc 6 above it, 10 · 270° · 26, though that arc's ends turn back from its middle.
#[test]
fn a_tube_open_along_one_side_goes_up_to_curves_on_it() {
    let c = cylinder(1.5 * PI);
    let y = -5.0 * 3f64.sqrt();
    let (round, notes) = up_to(&c, &[at(0.0, -10.0, 10.0)], &[line(at(5.0, y, -1.0), at(5.0, y, 21.0))], ExtendMode::Natural).unwrap();
    let want = 10.0 * (5.0 * PI / 3.0) * 20.0;
    assert!(rel(area(&round), want) < 1e-3, "{} vs {want}", area(&round)); // (measured on meshes)
    assert!(notes.is_empty(), "{notes:?}");
    let curve = vec![arc(at(10.0, 0.0, 26.0), at(0.0, 0.0, 26.0), 1.5 * PI)];
    let (up, notes) = up_to(&c, &[at(-10.0, 0.0, 20.0)], &[curve], ExtendMode::Natural).unwrap();
    let want = 10.0 * 1.5 * PI * 26.0;
    assert!(rel(area(&up), want) < 1e-3, "{} vs {want}", area(&up)); // (measured on meshes)
    assert!(notes.is_empty(), "{notes:?}");
}

/// A cylinder of 270° keeps all it was: up to the upright line 10° or 60° past its end, and from its start
/// back to -10°, it is one strip of four edges of 10 · 280° · 20 = 977.384 or 10 · 330° · 20 = 1151.917, its
/// other edge where it was. Tangent it runs flat from (0, -10), so up to the line x = 5 it gains 5 · 20: the
/// plane of that line's sweep meets the cylinder as it was too, at 60°. 10 · 270° · 20 + 100 = 1042.478.
#[test]
fn a_cylinder_of_270_degrees_keeps_its_other_edge() {
    let c = cylinder(1.5 * PI);
    let round = |deg: f64, z: f64| at(10.0 * deg.to_radians().det_cos(), 10.0 * deg.to_radians().det_sin(), z);
    let upright = |x: f64, y: f64| line(at(x, y, -1.0), at(x, y, 21.0));
    let on_it = |deg: f64| upright(round(deg, 0.0).x, round(deg, 0.0).y);
    let (whole, natural) = (200.0 * 1.5 * PI, ExtendMode::Natural);
    for (what, from, other, curve, mode, gain) in [
        ("270 + 10", 270.0, 0.0, on_it(280.0), natural, 200.0 * 10f64.to_radians()),
        ("270 + 60", 270.0, 0.0, on_it(330.0), natural, 200.0 * 60f64.to_radians()),
        ("back to -10", 0.0, 270.0, on_it(-10.0), natural, 200.0 * 10f64.to_radians()),
        ("flat", 270.0, 0.0, upright(5.0, -10.0), ExtendMode::Tangent, 100.0),
    ] {
        let (out, notes) = up_to(&c, &[round(from, 10.0)], &[curve], mode).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(rel(area(&out), whole + gain) < 1e-3, "{what}: {} vs {}", area(&out), whole + gain); // (measured on meshes)
        assert!(notes.is_empty(), "{what}: {notes:?}");
        for z in [0.0, 10.0, 20.0] {
            assert!(!out.faces_within(round(other, z), 1e-6).unwrap().is_empty(), "{what}: its other edge at {z}");
        }
        if mode == natural {
            assert_eq!((out.face_count(), out.edge_count()), (1, 4), "{what}");
        }
    }
}

/// A closed curve that goes round none of the extension: the square's extension meets the plane x = 27 along
/// y = 0 to 20, far from a circle of radius 1 there at y = 100, and beside one at z = 8. The circle round all of
/// that line ends the sheet at its plane, 27 · 20. A tube's rim lies beside a circle to its side, and outside one
/// a little smaller than itself, which it goes round.
#[test]
fn a_closed_curve_beside_the_extension_is_refused() {
    let ring = |c: Vec3, r: f64, axis: Vec3, out: Vec3| {
        let half = |a: Vec3| PathSeg::Arc { a, center: c, axis, angle: PI };
        vec![vec![half(c + out * r), half(c - out * r)]]
    };
    let upright = |y: f64, z: f64, r: f64| ring(at(27.0, y, z), r, Vec3::X, Vec3::Y);
    let level = |x: f64, r: f64| ring(at(x, 0.0, 26.0), r, Vec3::Z, Vec3::X);
    let rim = [at(0.0, 10.0, 20.0)];
    let told = [
        up_to(&sheet(), &EDGE, &upright(100.0, 0.0, 1.0), ExtendMode::Natural),
        up_to(&sheet(), &EDGE, &upright(10.0, 8.0, 5.0), ExtendMode::Natural),
        up_to(&cylinder(TAU), &rim, &level(40.0, 10.0), ExtendMode::Natural),
    ];
    for refused in told {
        let refused = refused.map(|(b, n)| (area(&b), n));
        assert!(matches!(&refused, Err(KernelError::Invalid(m)) if m.contains("goes round none of the extension")), "{refused:?}");
    }
    let (out, _) = up_to(&sheet(), &EDGE, &upright(10.0, 0.0, 30.0), ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 540.0) < 1e-9, "{}", area(&out));
    let (out, notes) = up_to(&cylinder(TAU), &rim, &level(0.0, 9.0), ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 520.0 * PI) < 1e-3, "{}", area(&out)); // (measured on meshes)
    assert!(matches!(notes.as_slice(), [ExtendNote::PassesCurveBy { distance, .. }] if (distance - 1.0).abs() < 1e-3), "{notes:?}");
}

/// A closed tube, 20 high, up to the slanted ellipse z = 26 + 0.3 x round it: 6 higher in the mean, 20 π · 26, up
/// to 29 at x = 10 and 23 at x = -10. Up to the circle round it at half its height, which would cut it, it is refused.
#[test]
fn a_closed_tube_goes_up_to_a_slanted_curve_round_it() {
    let tube = cylinder(TAU);
    // The ellipse as four conics: a quarter's control point is the sum of its ends' offsets from the centre.
    let p = |x: f64, y: f64, w: f64| HPoint { x: x * w, y: y * w, z: (26.0 + 0.3 * x) * w, w };
    let quarters = [(10.0, 0.0), (0.0, 10.0), (-10.0, 0.0), (0.0, -10.0), (10.0, 0.0)];
    let ellipse: Vec<PathSeg> = quarters
        .iter()
        .zip(quarters.iter().skip(1))
        .map(|((ax, ay), (bx, by))| [p(*ax, *ay, 1.0), p(ax + bx, ay + by, 0.5f64.sqrt()), p(*bx, *by, 1.0)])
        .map(|c| PathSeg::Bezier(crate::point_path::SpaceBezier::new(&c).unwrap()))
        .collect();
    let (out, notes) = up_to(&tube, &[at(0.0, 10.0, 20.0)], &[ellipse], ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 520.0 * PI) < 1e-3, "{}", area(&out)); // (measured on meshes)
    assert!(notes.is_empty(), "{notes:?}");
    for q in [at(10.0, 0.0, 0.0), at(-10.0, 0.0, 0.0), at(10.0, 0.0, 29.0), at(-10.0, 0.0, 23.0)] {
        assert!(!out.faces_within(q, 1e-5).unwrap().is_empty(), "{q:?}");
    }
    let half = vec![arc(at(10.0, 0.0, 10.0), at(0.0, 0.0, 10.0), PI), arc(at(-10.0, 0.0, 10.0), at(0.0, 0.0, 10.0), PI)];
    let refused = up_to(&tube, &[at(0.0, 10.0, 20.0)], &[half], ExtendMode::Natural).map(|(b, n)| (area(&b), n));
    assert!(matches!(&refused, Err(KernelError::Invalid(m)) if m.contains("crosses the sheet itself")), "{refused:?}");
}

/// The strip from 120° to 270° up to the line at 300°: its own edge at 120° lies in the plane of the line's sweep,
/// which is no new edge, so nothing is said of it. 10 · 180° · 20.
#[test]
fn an_old_edge_in_line_with_the_curve_is_not_measured() {
    let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 2.0 * PI / 3.0, sweep: 5.0 * PI / 6.0 }];
    let c = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
    let y = -5.0 * 3f64.sqrt();
    let (out, notes) = up_to(&c, &[at(0.0, -10.0, 10.0)], &[line(at(5.0, y, -1.0), at(5.0, y, 21.0))], ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 200.0 * PI) < 1e-3, "{} vs {}", area(&out), 200.0 * PI); // (measured on meshes)
    assert!(notes.is_empty(), "{notes:?}");
}

/// The quarter cylinder from 0° to 90° up to the line at 300°, 210° on: more than half a turn, so every shorter
/// strip has the line nearer its other edge. 10 · 300° · 20 = 1047.198.
#[test]
fn a_strip_goes_more_than_half_a_turn_to_a_curve() {
    let y = -5.0 * 3f64.sqrt();
    let curve = line(at(5.0, y, -1.0), at(5.0, y, 21.0));
    let (out, notes) = up_to(&cylinder(FRAC_PI_2), &[at(0.0, 10.0, 10.0)], &[curve], ExtendMode::Natural).unwrap();
    let want = 10.0 * (5.0 * PI / 3.0) * 20.0;
    assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
    assert!(notes.is_empty(), "{notes:?}");
}

/// A curve that starts at the corner of the picked edge and winds away: on the cylinder of the strip from 0° to
/// 270°, from 270° at its foot to 300° at its top, as the cubic whose seen-from-above shape is the arc (within
/// 4e-6). It turns as much before its middle as after, so the strip reaches 285° in the mean: 200 · 285° = 994.838.
#[test]
fn a_curve_from_the_edges_corner_round_a_tube() {
    let turn = PI / 6.0;
    let arm = 10.0 * 4.0 / 3.0 * (turn / 4.0).det_tan();
    let (from, to) = (1.5 * PI, 1.5 * PI + turn);
    let p =
        |a: f64, along: f64, z: f64| HPoint { x: 10.0 * a.det_cos() - along * a.det_sin(), y: 10.0 * a.det_sin() + along * a.det_cos(), z, w: 1.0 };
    let winds = [p(from, 0.0, 0.0), p(from, arm, 20.0 / 3.0), p(to, -arm, 40.0 / 3.0), p(to, 0.0, 20.0)];
    let curve = vec![PathSeg::Bezier(crate::point_path::SpaceBezier::new(&winds).unwrap())];
    let (out, notes) = up_to(&cylinder(1.5 * PI), &[at(0.0, -10.0, 10.0)], &[curve], ExtendMode::Natural).unwrap();
    let want = 200.0 * (from + 0.5 * turn);
    assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
    assert!(notes.is_empty(), "{notes:?}");
}

/// The tube up to the regular octagon drawn round it 6 above its rim. It touches the tube at the middle of each
/// side, where evenly spaced points of the rim lie too; the gap is largest at the corners between:
/// 10 (1 − cos 22.5°) = 0.761205 from the nearest side.
#[test]
fn the_largest_gap_is_found_between_the_places_the_curve_touches() {
    let corner = |i: i32| {
        let (a, r) = (FRAC_PI_4 * (f64::from(i) + 0.5), 10.0 / (PI / 8.0).det_cos());
        at(r * a.det_cos(), r * a.det_sin(), 26.0)
    };
    let ring: Vec<PathSeg> = (0..8).map(|i| PathSeg::Line { a: corner(i), b: corner((i + 1) % 8) }).collect();
    let (out, notes) = up_to(&cylinder(TAU), &[at(0.0, 10.0, 20.0)], &[ring], ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 520.0 * PI) < 1e-3, "{}", area(&out)); // (measured on meshes)
    let want = 10.0 * (1.0 - (PI / 8.0).det_cos());
    assert!(matches!(notes.as_slice(), [ExtendNote::PassesCurveBy { distance, .. }] if rel(*distance, want) < 1e-3), "{notes:?}, not {want}");
}

/// Two edges of the square picked together go up to one arc round their corner, of radius 40 about the corner
/// opposite: the quarter disc, 400 π.
#[test]
fn two_edges_go_up_to_one_curve_round_their_corner() {
    let over = 0.3f64;
    let curve = vec![arc(at(40.0 * over.det_cos(), -40.0 * over.det_sin(), 0.0), Vec3::ZERO, FRAC_PI_2 + 2.0 * over)];
    let (out, notes) = up_to(&sheet(), &[EDGE[0], at(10.0, 20.0, 0.0)], &[curve], ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 400.0 * PI) < 1e-3, "{}", area(&out)); // (measured on meshes)
    assert!(notes.is_empty(), "{notes:?}");
}

/// A sheet with a hole keeps it, 27 · 20 less 4 · 4 = 524, and one of two faces at a right angle (10 and 20 wide,
/// 20 high) grows the one picked, 200 + 27 · 20 = 740.
#[test]
fn a_hole_and_a_face_beside_are_kept() {
    let square = |lo: f64, hi: f64| Loop2::polygon(&[Vec2::new(lo, lo), Vec2::new(hi, lo), Vec2::new(hi, hi), Vec2::new(lo, hi)]);
    let holed = patch_region(&Plane::XY, &Region2 { outer: square(0.0, 20.0), holes: vec![square(8.0, 12.0)] }).unwrap();
    let (out, notes) = up_to(&holed, &EDGE, &[line(at(27.0, -1.0, 0.0), at(27.0, 21.0, 0.0))], ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 524.0) < 1e-9 && notes.is_empty(), "{} {notes:?}", area(&out));
    let run = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let bent = crate::extrude_sheet(&Plane::XY, &[vec![run([0.0, 10.0], [0.0, 0.0]), run([0.0, 0.0], [20.0, 0.0])]], 0.0, 20.0).unwrap();
    let (out, notes) = up_to(&bent, &[at(20.0, 0.0, 10.0)], &[line(at(27.0, 0.0, -1.0), at(27.0, 0.0, 21.0))], ExtendMode::Natural).unwrap();
    assert!(rel(area(&out), 740.0) < 1e-9 && notes.is_empty(), "{} {notes:?}", area(&out));
}

/// A closed curve round a tube that lies in no plane has no one direction to be swept in: refused, saying so.
#[test]
fn a_closed_curve_in_no_plane_is_refused() {
    let p = |a: f64, z: f64| at(10.0 * a.det_cos(), 10.0 * a.det_sin(), z);
    let corners = [p(FRAC_PI_4, 25.0), p(3.0 * FRAC_PI_4, 27.0), p(5.0 * FRAC_PI_4, 25.0), p(7.0 * FRAC_PI_4, 27.0)];
    let ring: Vec<PathSeg> = (0..4).map(|i| PathSeg::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
    let e = up_to(&cylinder(TAU), &[at(0.0, 10.0, 20.0)], &[ring], ExtendMode::Natural).unwrap_err().to_string();
    assert!(e.contains("lies in no plane"), "{e}");
}

/// Two sheets extended up to the one line their extensions meet on share it: the square to x = 27, 540, and
/// the upright sheet at x = 27, 20 wide and 10 high from z = 5, down to it, 300.
#[test]
fn two_sheets_up_to_the_curve_they_meet_on_share_that_edge() {
    let wall = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(27.0, 0.0), b: Vec2::new(27.0, 20.0) }]], 5.0, 15.0).unwrap();
    let seam = line(at(27.0, 0.0, 0.0), at(27.0, 20.0, 0.0));
    let (floor, floor_says) = up_to(&sheet(), &EDGE, std::slice::from_ref(&seam), ExtendMode::Natural).unwrap();
    let (wall, wall_says) = up_to(&wall, &[at(27.0, 10.0, 5.0)], &[seam], ExtendMode::Natural).unwrap();
    assert!(rel(area(&floor), 540.0) < 1e-9 && rel(area(&wall), 300.0) < 1e-9, "{} {}", area(&floor), area(&wall));
    assert!(floor_says.is_empty() && wall_says.is_empty(), "{floor_says:?} {wall_says:?}");
    let (f, w) = (measure(&floor).unwrap().bbox, measure(&wall).unwrap().bbox);
    assert!((f.max.x - w.min.x).abs() < 1e-6 && (f.max.z - w.min.z).abs() < 1e-6, "{f:?} {w:?}");
}
