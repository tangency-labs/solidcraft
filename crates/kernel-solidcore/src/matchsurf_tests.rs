//! Tests of surface matching: a sheet is rebuilt to meet a cylinder's wall up to G1, G2 and G3,
//! its seam, its far boundary and its interior are measured, and what cannot be matched is
//! refused.

use super::*;
use crate::bridge::{Continuity, Frame};
use crate::build::SEAM_ANGLE;
use crate::{cylinder, stitch};
use cad_geom::det::DetMath;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

/// The radius of the cylinder a sheet is matched to, the radius the sheet starts at, its height,
/// and how far round the cylinder the sheet runs.
const R_TARGET: f64 = 10.0;
const R_SHEET: f64 = 11.0;
const HEIGHT: f64 = 30.0;
const SPAN: f64 = 0.6;

/// A point on the vertical line at radius `r`, angle `a`, height `z` (Z up).
fn at(a: f64, r: f64, z: f64) -> Vec3 {
    Vec3::new(r * a.det_cos(), r * a.det_sin(), z)
}

/// The outward radial and the circumferential unit directions at the angle `a`.
fn radial(a: f64) -> Vec3 {
    Vec3::new(a.det_cos(), a.det_sin(), 0.0)
}

fn circ(a: f64) -> Vec3 {
    Vec3::new(-a.det_sin(), a.det_cos(), 0.0)
}

/// A cylindrical sheet of radius `r` between the angles `a0` and `a1`, `stations` high: the body
/// a match rebuilds. Its near boundary is the vertical line at `a0`, its far boundary at `a1`.
fn cylinder_sheet(r: f64, a0: f64, a1: f64, stations: usize) -> Body {
    let mut a = Vec::new();
    let mut b = Vec::new();
    for i in 0..stations {
        let z = HEIGHT * i as f64 / (stations - 1) as f64;
        a.push(Frame { p: at(a0, r, z), leave: circ(a0), bend: radial(a0) * (-1.0 / r), bend_change: Vec3::ZERO });
        b.push(Frame { p: at(a1, r, z), leave: circ(a1) * -1.0, bend: radial(a1) * (-1.0 / r), bend_change: Vec3::ZERO });
    }
    bridge::bridge(&a, &b, [Continuity::G2, Continuity::G2], [0.0, 0.0]).unwrap()
}

/// The stock cylinder, and two picks on the vertical seam line of its wall.
fn cylinder_and_picks() -> (Body, [Vec3; 2]) {
    let c = cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), R_TARGET, HEIGHT).unwrap();
    (c, [at(SEAM_ANGLE, R_TARGET, 6.0), at(SEAM_ANGLE, R_TARGET, 24.0)])
}

/// The sheet of the usual shape, and a pick on its near boundary.
fn sheet_and_pick() -> (Body, [Vec3; 1]) {
    (cylinder_sheet(R_SHEET, SEAM_ANGLE, SEAM_ANGLE + SPAN, 9), [at(SEAM_ANGLE, R_SHEET, HEIGHT * 0.5)])
}

/// The edge of `body`'s first face whose middle is nearest `p`, as a one-edge chain.
fn edge_at(body: &Body, p: Vec3) -> Chain {
    let r = body.record();
    let b::Loop::Edges { edges } = &r.faces[0].loops[0] else { panic!("an edge loop") };
    let mut best: Option<(f64, usize)> = None;
    for u in edges {
        let e = &r.edges[u.edge as usize];
        let m = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).unwrap().point(0.5 * (e.interval[0] + e.interval[1])).unwrap();
        let d = m.dist(p);
        if best.is_none_or(|(b, _)| d < b) {
            best = Some((d, u.edge as usize));
        }
    }
    vec![(best.unwrap().1, true)]
}

/// How far the rebuilt face's far boundary lies from the original one, in mm: the far row of the
/// rebuilt surface sampled at its own stations, against the original boundary edge's own points.
fn far_drift(made: &Body, sheet: &Body, far_mid: Vec3) -> f64 {
    let patch = Patch::of(made.record(), 0).unwrap();
    let ((u0, u1), (_, v1)) = (patch.ranges[0], patch.ranges[1]);
    let poly = chain_polyline(sheet.record(), &edge_at(sheet, far_mid)).unwrap();
    let mut worst = 0.0f64;
    for k in 0..=8 {
        let p = patch.surface.point([u0 + (u1 - u0) * k as f64 / 8.0, v1]).unwrap();
        worst = worst.max(chain_distance(&poly, p));
    }
    worst
}

/// What the rebuilt sheet does at the normalized station `t` of its matching boundary: the
/// point, the unit tangent, the curvature vector and the change of that curvature, read off the
/// finished surface (never from the construction).
fn seam_at(body: &Body, t: f64) -> (Vec3, Vec3, Vec3, Vec3) {
    Patch::of(body.record(), 0).unwrap().seam_shape(Side::V0, t).unwrap()
}

/// The stations a seam is measured at, as fractions of its length.
fn stations() -> Vec<f64> {
    (0..9).map(|k| k as f64 / 8.0).collect()
}

#[test]
fn a_g2_match_meets_a_cylinder_with_its_own_curvature() {
    let (target, picks) = cylinder_and_picks();
    let (sheet, pick) = sheet_and_pick();
    let made = match_surface(&sheet, &pick, &target, &picks, Continuity::G2).unwrap();
    // The rebuilt boundary has moved onto the picked line: the seam is on the cylinder's wall.
    assert!(seam_at(&made, 0.5).0.dist(at(SEAM_ANGLE, R_TARGET, HEIGHT * 0.5)) < 1e-6, "the seam is on the picked line");
    let (gap, deg, order) = seam_continuity(&made, &target, &picks).unwrap();
    println!("g2: gap {gap:e} mm, normal {deg:e} deg, order {order:?}");
    assert!(gap < 1e-6, "position gap {gap:e}");
    assert!(deg < 0.01, "normal angle {deg}");
    assert!(order.conditions() >= Continuity::G2.conditions(), "{order:?}");
    // The curvature the cylinder bends with along the seam: matched to a thousandth of itself.
    let want = radial(SEAM_ANGLE) * (-1.0 / R_TARGET);
    let mut worst = 0.0f64;
    for t in stations() {
        worst = worst.max(seam_at(&made, t).2.dist(want) * R_TARGET);
    }
    println!("g2: worst curvature jump {worst:e} of the cylinder's own");
    assert!(worst < 1e-3, "curvature jump {worst:e}");
    // The far boundary did not move: it is built through the original boundary's own points and
    // stays on the original edge between them to round-off.
    let far = at(SEAM_ANGLE + SPAN, R_SHEET, HEIGHT * 0.5);
    let drift = far_drift(&made, &sheet, far);
    println!("g2: far boundary drift {drift:e} mm");
    assert!(drift < 1e-9, "the far boundary drifted {drift:e} mm");
    // The interior stays near the original: the crowning that leaves it closest.
    let stray = deviation(&Patch::of(made.record(), 0).unwrap(), &Patch::of(sheet.record(), 0).unwrap()).unwrap();
    println!("g2: interior stray {stray:.6} mm rms");
    // The seam moved 1 mm, so the face cannot be closer than that at the seam itself: over the
    // whole face the root mean square distance is well under half of it.
    assert!(stray < 0.6, "the interior strays {stray} mm");
}

#[test]
fn a_g1_match_holds_the_tangent_and_leaves_the_curvature_free() {
    let (target, picks) = cylinder_and_picks();
    let (sheet, pick) = sheet_and_pick();
    let made = match_surface(&sheet, &pick, &target, &picks, Continuity::G1).unwrap();
    let (gap, deg, order) = seam_continuity(&made, &target, &picks).unwrap();
    let want = radial(SEAM_ANGLE) * (-1.0 / R_TARGET);
    let worst = stations().into_iter().map(|t| seam_at(&made, t).2.dist(want) * R_TARGET).fold(0.0f64, f64::max);
    println!("g1: gap {gap:e} mm, normal {deg:e} deg, order {order:?}, curvature jump {worst:e}");
    assert!(gap < 1e-6 && deg < 0.01, "position {gap:e}, normal {deg}");
    assert_eq!(order, Continuity::G1, "a tangent match leaves the curvature free");
    assert!(worst > 1e-3, "a G1 match need not hold the curvature: {worst:e}");
    // The far boundary is kept whatever the order.
    let far = at(SEAM_ANGLE + SPAN, R_SHEET, HEIGHT * 0.5);
    assert!(far_drift(&made, &sheet, far) < 1e-9);
}

#[test]
fn a_g3_match_holds_the_change_of_curvature() {
    let (target, picks) = cylinder_and_picks();
    let (sheet, pick) = sheet_and_pick();
    let made = match_surface(&sheet, &pick, &target, &picks, Continuity::G3).unwrap();
    let (gap, deg, order) = seam_continuity(&made, &target, &picks).unwrap();
    let want = radial(SEAM_ANGLE) * (-1.0 / R_TARGET);
    let (mut bend, mut change) = (0.0f64, 0.0f64);
    for t in stations() {
        let (_, _, b, c) = seam_at(&made, t);
        bend = bend.max(b.dist(want) * R_TARGET);
        // A cylinder's curvature does not change in its own surface: the normal part of the
        // change of curvature across the seam must be zero too.
        change = change.max(c.dot(radial(SEAM_ANGLE)).abs() * R_TARGET * R_TARGET);
    }
    println!("g3: gap {gap:e} mm, normal {deg:e} deg, order {order:?}, curvature jump {bend:e}, change {change:e}");
    assert!(gap < 1e-6 && deg < 0.01, "position {gap:e}, normal {deg}");
    assert_eq!(order, Continuity::G3, "the seam holds the change of curvature");
    assert!(bend < 1e-3, "curvature jump {bend:e}");
    assert!(change < 1e-3, "change of curvature {change:e}");
    let far = at(SEAM_ANGLE + SPAN, R_SHEET, HEIGHT * 0.5);
    assert!(far_drift(&made, &sheet, far) < 1e-9);
}

#[test]
fn a_match_refuses_what_it_cannot_hold() {
    let (target, picks) = cylinder_and_picks();
    let (sheet, pick) = sheet_and_pick();
    // No pick on the body's face, no pick on the target's edges, and picks that are not numbers.
    assert!(match_surface(&sheet, &[], &target, &picks, Continuity::G1).is_err());
    assert!(match_surface(&sheet, &[Vec3::new(0.0, 0.0, 100.0)], &target, &picks, Continuity::G1).is_err());
    assert!(match_surface(&sheet, &[Vec3::new(f64::NAN, 0.0, 0.0)], &target, &picks, Continuity::G1).is_err());
    assert!(match_surface(&sheet, &vec![Vec3::ZERO; MAX_PICKS + 1], &target, &picks, Continuity::G1).is_err());
    assert!(match_surface(&sheet, &pick, &target, &[], Continuity::G1).is_err());
    // A pick that is not on the target at all, and one in the middle of its wall: no chain there.
    assert!(match_surface(&sheet, &pick, &target, &[Vec3::new(100.0, 0.0, 15.0)], Continuity::G1).is_err());
    assert!(match_surface(&sheet, &pick, &target, &[Vec3::new(10.0, 0.0, 15.0)], Continuity::G1).is_err());
    // A body that is not a surface: the stock cylinder itself.
    assert!(match_surface(&target, &[at(SEAM_ANGLE, R_TARGET, 15.0)], &target, &picks, Continuity::G1).is_err());
}

#[test]
fn a_target_that_jumps_in_curvature_supplies_only_g1() {
    // Two sheets of the target meet along a line with the same tangent plane but different
    // curvature: a cylinder's wall and the plane tangent to it there. The target itself does not
    // hold the curvature along that line, so no match may be told to.
    let wall = cylinder_sheet(R_TARGET, SEAM_ANGLE, SEAM_ANGLE + 0.5, 5);
    let mut a = Vec::new();
    let mut b = Vec::new();
    for i in 0..5 {
        let z = HEIGHT * i as f64 / 4.0;
        let (p, q) = (at(SEAM_ANGLE, R_TARGET, z), at(SEAM_ANGLE, R_TARGET, z) + circ(SEAM_ANGLE) * 8.0);
        a.push(Frame { p, leave: circ(SEAM_ANGLE), bend: Vec3::ZERO, bend_change: Vec3::ZERO });
        b.push(Frame { p: q, leave: circ(SEAM_ANGLE) * -1.0, bend: Vec3::ZERO, bend_change: Vec3::ZERO });
    }
    let plane = bridge::bridge(&a, &b, [Continuity::G2, Continuity::G2], [0.0, 0.0]).unwrap();
    let joined = stitch(&[&wall, &plane], 1e-6).unwrap();
    assert_eq!(joined.face_count(), 2, "the two sheets sewed into one body");
    let picks = [at(SEAM_ANGLE, R_TARGET, 6.0), at(SEAM_ANGLE, R_TARGET, 24.0)];
    let (sheet, pick) = sheet_and_pick();
    // The seam is smooth enough to match, so G1 goes through; the curvature jumps there, so G2
    // and G3 do not.
    assert!(match_surface(&sheet, &pick, &joined, &picks, Continuity::G1).is_ok());
    let err = match_surface(&sheet, &pick, &joined, &picks, Continuity::G2).unwrap_err().to_string();
    println!("refused g2: {err}");
    assert!(err.contains("only g1"), "{err}");
    assert!(match_surface(&sheet, &pick, &joined, &picks, Continuity::G3).is_err());
    // The plain cylinder, whose two wall faces are the same surface, supplies G3.
    let (target, plain_picks) = cylinder_and_picks();
    assert!(match_surface(&sheet, &pick, &target, &plain_picks, Continuity::G3).is_ok());
}

/// Regression test for #34799: a target edge parallel to Y crossing over a 20x20 XY plate must
/// move the aligned X side (`x = 20` when `x = 12`, `x = 0` when `x = 6`) rather than a
/// perpendicular Y side that happens to cross under the target, and must refuse when the target
/// sits midway between the two opposite sides (`x = 10`).
#[test]
fn target_edge_crossing_plate_moves_aligned_side_and_refuses_ambiguous_midpoint() {
    let planar_sheet = |p00: Vec3, p10: Vec3, p01: Vec3, p11: Vec3| -> Body {
        let mut a = Vec::new();
        let mut b = Vec::new();
        for i in 0..5 {
            let t = i as f64 / 4.0;
            let pa = p00 + (p01 - p00) * t;
            let pb = p10 + (p11 - p10) * t;
            let dir = (pb - pa).normalized().unwrap();
            a.push(Frame { p: pa, leave: dir, bend: Vec3::ZERO, bend_change: Vec3::ZERO });
            b.push(Frame { p: pb, leave: dir * -1.0, bend: Vec3::ZERO, bend_change: Vec3::ZERO });
        }
        bridge::bridge(&a, &b, [Continuity::G1, Continuity::G1], [0.0, 0.0]).unwrap()
    };

    let plate = planar_sheet(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0), Vec3::new(0.0, 20.0, 0.0), Vec3::new(20.0, 20.0, 0.0));
    let target_at = |x: f64| planar_sheet(Vec3::new(x, -5.0, 3.0), Vec3::new(x, -5.0, 13.0), Vec3::new(x, 25.0, 3.0), Vec3::new(x, 25.0, 13.0));

    // x = 14, 12 -> side x = 20 moves, side x = 0 stays fixed; x = 8, 6 -> side x = 0 moves, side x = 20 stays fixed.
    for (x, kept_x) in [(14.0, 0.0), (12.0, 0.0), (8.0, 20.0), (6.0, 20.0)] {
        let tgt = target_at(x);
        let made = match_surface(&plate, &[Vec3::new(10.0, 10.0, 0.0)], &tgt, &[Vec3::new(x, 10.0, 3.0)], Continuity::G1)
            .unwrap_or_else(|e| panic!("x={x}: expected match to succeed, got {e}"));
        let drift = far_drift(&made, &plate, Vec3::new(kept_x, 10.0, 0.0));
        assert!(drift < 1e-6, "x={x}: kept side x={kept_x} must not move (drift={drift})");
        let (gap, deg, order) = seam_continuity(&made, &tgt, &[Vec3::new(x, 10.0, 3.0)]).unwrap();
        assert!(gap < 1e-5 && deg < 0.05 && order.conditions() >= Continuity::G1.conditions(), "x={x}: gap={gap} deg={deg} order={order:?}");
        let patch = Patch::of(made.record(), 0).unwrap();
        let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
        for i in 0..=8 {
            let u = patch.ranges[0].0 + (patch.ranges[0].1 - patch.ranges[0].0) * i as f64 / 8.0;
            for j in 0..=8 {
                let v = patch.ranges[1].0 + (patch.ranges[1].1 - patch.ranges[1].0) * j as f64 / 8.0;
                let p = patch.surface.point([u, v]).unwrap();
                min_y = min_y.min(p.y);
                max_y = max_y.max(p.y);
            }
        }
        assert!(min_y >= -5.05 && max_y <= 25.05, "x={x}: y bounds must not overshoot/twist: [{min_y}, {max_y}]");
    }

    // x = 10 sits midway between x = 0 and x = 20: refuse instead of guessing or twisting a perpendicular side.
    let tgt_mid = target_at(10.0);
    let err = match_surface(&plate, &[Vec3::new(10.0, 10.0, 0.0)], &tgt_mid, &[Vec3::new(10.0, 10.0, 3.0)], Continuity::G1)
        .expect_err("target midway between opposite sides must be refused");
    assert!(matches!(err, KernelError::Invalid(_)), "expected Invalid refusal, got {err:?}");

    // A 45-degree diagonal crossing through the plate's centre is equally close to all four sides: refuse.
    let diag = planar_sheet(Vec3::new(-5.0, -5.0, 3.0), Vec3::new(-5.0, -5.0, 13.0), Vec3::new(25.0, 25.0, 3.0), Vec3::new(25.0, 25.0, 13.0));
    let diag_err = match_surface(&plate, &[Vec3::new(10.0, 10.0, 0.0)], &diag, &[Vec3::new(10.0, 10.0, 3.0)], Continuity::G1)
        .expect_err("centred 45-degree diagonal target must be refused as ambiguous");
    assert!(matches!(diag_err, KernelError::Invalid(_)), "expected Invalid refusal, got {diag_err:?}");

    // Curved targets along side y = 0 (arch standing in XZ, in-plane arc in XY, arc offset to
    // z = 5, and S-wave of amplitude 6) must move y = 0 and keep the opposite side y = 20 fixed.
    let curved_target = |pts: &[Vec3], extrude_dir: Vec3| -> Body {
        let mut a = Vec::new();
        let mut b = Vec::new();
        for &p in pts {
            a.push(Frame { p, leave: extrude_dir, bend: Vec3::ZERO, bend_change: Vec3::ZERO });
            b.push(Frame { p: p + extrude_dir * 5.0, leave: extrude_dir * -1.0, bend: Vec3::ZERO, bend_change: Vec3::ZERO });
        }
        bridge::bridge(&a, &b, [Continuity::G1, Continuity::G1], [0.0, 0.0]).unwrap()
    };
    let n = 16;
    let arch_xz: Vec<Vec3> = (0..=n)
        .map(|i| {
            let a = std::f64::consts::PI * (i as f64) / (n as f64);
            Vec3::new(10.0 - 10.0 * cad_geom::det::cos(a), 0.0, 10.0 * cad_geom::det::sin(a))
        })
        .collect();
    let arc_xy: Vec<Vec3> = (0..=n)
        .map(|i| {
            let a = std::f64::consts::PI * (i as f64) / (n as f64);
            Vec3::new(10.0 - 10.0 * cad_geom::det::cos(a), 10.0 * cad_geom::det::sin(a), 0.0)
        })
        .collect();
    let arc_z5: Vec<Vec3> = arc_xy.iter().map(|&p| Vec3::new(p.x, p.y, 5.0)).collect();
    let s_wave: Vec<Vec3> = (0..=n)
        .map(|i| {
            let t = (i as f64) / (n as f64);
            Vec3::new(20.0 * t, 6.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * t), 0.0)
        })
        .collect();

    for (label, pts, ext_dir, max_gap) in [
        ("arch_xz", &arch_xz, Vec3::new(0.0, -1.0, 0.0), 1e-4),
        ("arc_xy", &arc_xy, Vec3::new(0.0, -1.0, 0.0), 1e-4),
        ("arc_z5", &arc_z5, Vec3::new(0.0, -1.0, 0.0), 1e-4),
        ("s_wave", &s_wave, Vec3::new(0.0, -1.0, 0.0), 0.05),
    ] {
        let tgt = curved_target(pts, ext_dir);
        let pick = pts[n / 2];
        let made = match_surface(&plate, &[Vec3::new(10.0, 10.0, 0.0)], &tgt, &[pick], Continuity::G1)
            .unwrap_or_else(|e| panic!("{label}: expected curved target match to succeed, got {e}"));
        let kept_drift = far_drift(&made, &plate, Vec3::new(10.0, 20.0, 0.0));
        assert!(kept_drift < 1e-6, "{label}: opposite side y = 20 must stay fixed (drift={kept_drift})");
        let (gap, _, _) = seam_continuity(&made, &tgt, &[pick]).unwrap();
        assert!(gap < max_gap, "{label}: seam gap={gap} > {max_gap}");
    }
}

/// Regression test for #34799 when the target edge is much longer than the face side:
/// - A 100 x 2 strip matched G1 to a 300-long edge 1 mm beside its long side (y = -1) and 3 mm
///   up must move side y = 0 and keep side y = 2 fixed (not refuse as ambiguous).
/// - A quarter cylinder sheet (r = 10, z in [0, 20]) matched G1 to a full circular rim (r = 12
///   at z = 25) must move the top arc z = 20 and keep the bottom arc z = 0 fixed (not refuse as
///   unaligned).
#[test]
fn long_target_edge_matches_narrow_strip_and_quarter_cylinder_sheet() {
    // 1. 100 x 2 strip on XY, target edge 300 long at y = -1, z = 3.
    let strip = plate(rect(0.0, 0.0, 100.0, 2.0), vec![]);
    let target_plane = Plane { origin: Vec3::new(-100.0, -1.0, 3.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let strip_target = crate::patch_region(&target_plane, &Region2 { outer: rect(0.0, 0.0, 300.0, 10.0), holes: vec![] }).unwrap();
    let strip_pick = [Vec3::new(50.0, -1.0, 3.0)];
    let strip_made = match_surface(&strip, &[Vec3::new(50.0, 1.0, 0.0)], &strip_target, &strip_pick, Continuity::G1)
        .expect("100 x 2 strip with 300-long target edge must build");
    let strip_kept_drift = far_drift(&strip_made, &strip, Vec3::new(50.0, 2.0, 0.0));
    assert!(strip_kept_drift < 1e-6, "strip kept side y = 2 drifted {strip_kept_drift:e} mm");
    let (gap, deg, order) = seam_continuity(&strip_made, &strip_target, &strip_pick).unwrap();
    assert!(gap < 1e-4 && deg < 0.05 && order.conditions() >= Continuity::G1.conditions(), "strip seam: gap={gap} deg={deg} order={order:?}");

    // 2. Quarter cylinder sheet (r = 10, z in [0, 20]), target full circular rim r = 12 at z = 25.
    let quarter_arc = vec![Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 }];
    let quarter = crate::extrude_sheet(&Plane::XY, &[quarter_arc], 0.0, 20.0).unwrap();
    let full_circle = vec![Seg2::Arc { center: Vec2::ZERO, radius: 12.0, start: 0.0, sweep: std::f64::consts::TAU }];
    let rim_cyl = crate::extrude_sheet(&Plane::XY, &[full_circle], 25.0, 35.0).unwrap();
    let mid_angle = std::f64::consts::FRAC_PI_4;
    let quarter_pick = [at(mid_angle, 10.0, 10.0)];
    let rim_pick = [Vec3::new(0.0, 12.0, 25.0)];
    let cyl_made = match_surface(&quarter, &quarter_pick, &rim_cyl, &rim_pick, Continuity::G1)
        .expect("quarter cylinder sheet with full circular rim target must build");
    let cyl_patch = Patch::of(cyl_made.record(), 0).unwrap();
    let ((u0, u1), (v0, v1)) = (cyl_patch.ranges[0], cyl_patch.ranges[1]);
    for k in 0..=8 {
        let u = u0 + (u1 - u0) * k as f64 / 8.0;
        let kept = cyl_patch.surface.point([u, v1]).unwrap();
        assert!(
            kept.z.abs() < 1e-6 && (kept.x.det_hypot(kept.y) - 10.0).abs() < 1e-4 && kept.x >= -1e-6 && kept.y >= -1e-6,
            "quarter cylinder kept bottom arc drifted at k={k}: {kept:?}"
        );
        let moved = cyl_patch.surface.point([u, v0]).unwrap();
        assert!(
            (moved.z - 25.0).abs() < 1e-4 && (moved.x.det_hypot(moved.y) - 12.0).abs() < 1e-4,
            "quarter cylinder matched top arc off rim at k={k}: {moved:?}"
        );
    }
    let (gap, deg, _) = seam_continuity(&cyl_made, &rim_cyl, &rim_pick).unwrap();
    assert!(gap < 0.05 && deg < 0.2, "quarter cyl seam: gap={gap} deg={deg}");
}

// ---- A target cut at a spline knot (#36839) --------------------------------------------------

/// The spline with the control points `points` in the xy plane, raised [`HEIGHT`] along z.
fn raised(degree: usize, knots: Vec<f64>, points: &[(f64, f64)]) -> Body {
    let controls: Vec<Vec3> = [0.0, HEIGHT].iter().flat_map(|z| points.iter().map(|(x, y)| Vec3::new(*x, *y, *z)).collect::<Vec<_>>()).collect();
    let weights = vec![1.0; controls.len()];
    let knots = [knots, vec![0.0, 0.0, 1.0, 1.0]];
    crate::surfaces::tensor_sheet(&solidcraft_geom::bspline::NurbsSurface::new([degree, 1], knots, &controls, &weights).unwrap()).unwrap()
}

/// The part at `keep` of a degree 2 sheet cut along its knot. Two parabolas meet there, at
/// (11.5, 1), with r' = (5, 6) on both sides, but r'' = (0, 11) below it and (0, -10) above.
fn part_cut_at_the_knot(keep: (f64, f64)) -> Body {
    let whole = raised(2, vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0], &[(6.5, 0.5), (9.0, -2.0), (14.0, 4.0), (16.5, 2.0)]);
    let plane = Plane { origin: Vec3::new(11.5, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
    crate::trim(&whole, &crate::SplitTool::Plane(plane), Vec3::new(keep.0, keep.1, 15.0)).unwrap()
}

/// A flat sheet between two points of the xy plane, raised the same way.
fn flat(near: (f64, f64), far: (f64, f64)) -> Body {
    raised(1, vec![0.0, 0.0, 1.0, 1.0], &[near, far])
}

/// A G2 match to the free edge of a sheet cut at a knot takes the curvature of the side the sheet
/// kept. The curvature vector is N (r' x r'') / |r'|^3 with N = (-6, 5) / |r'| and |r'|^2 = 61:
/// 55 (-6, 5) / 61^2 below the knot and -50 (-6, 5) / 61^2 above.
#[test]
fn a_g2_match_to_a_free_edge_cut_at_a_knot_holds_the_kept_sides_curvature() {
    let picks = [Vec3::new(11.5, 1.0, 15.0)];
    // Each flat sheet runs on from the cut along the tangent there, (5, 6), away from the part.
    let cases = [
        ("below", (6.5, 0.5), flat((12.0, 1.6), (21.5, 13.0)), Vec3::new(16.5, 7.0, 15.0), 55.0),
        ("above", (16.5, 2.0), flat((11.0, 0.4), (1.5, -11.0)), Vec3::new(6.5, -5.0, 15.0), -50.0),
    ];
    for (name, keep, sheet, pick, turn) in cases {
        let target = part_cut_at_the_knot(keep);
        let made = match_surface(&sheet, &[pick], &target, &picks, Continuity::G2).unwrap();
        let want = Vec3::new(-6.0, 5.0, 0.0) * (turn / (61.0 * 61.0));
        for t in stations() {
            let (p, _, bend, _) = seam_at(&made, t);
            assert!((p - Vec3::new(11.5, 1.0, p.z)).len() < 1e-6, "{name} {t}: {p:?}");
            assert!(bend.dist(want) < 1e-6, "{name} {t}: curvature {bend:?}, {want:?} expected");
        }
    }
}

/// The two parts sewn again are one surface, though its curvature jumps at the knot. Both faces
/// must read their shared edge alike, or a G2 match to it is refused as one to a target whose
/// surfaces part company.
#[test]
fn a_g2_match_to_an_edge_two_faces_share_at_a_knot_builds() {
    let target = stitch(&[&part_cut_at_the_knot((6.5, 0.5)), &part_cut_at_the_knot((16.5, 2.0))], 1e-6).unwrap();
    let picks = [Vec3::new(11.5, 1.0, 15.0)];
    let (edge, _) = bridge::chain(&target, &picks).unwrap()[0];
    assert_eq!((target.face_count(), target.record().edges[edge].uses.len()), (2, 2), "two faces share the edge");
    let sheet = flat((12.0, 1.6), (21.5, 13.0));
    let made = match_surface(&sheet, &[Vec3::new(16.5, 7.0, 15.0)], &target, &picks, Continuity::G2).unwrap();
    let (gap, deg, order) = seam_continuity(&made, &target, &picks).unwrap();
    assert!(gap < 1e-6 && deg < 0.01, "position {gap:e}, normal {deg}");
    assert!(order.conditions() >= Continuity::G2.conditions(), "{order:?}");
}

/// Inspect Continuity reads each face on its own side of such a knot: the sewn parts' curvatures
/// there, 55 / 61^1.5 and -50 / 61^1.5 (above), differ by 105 / 61^1.5, though they lie on one
/// surface, and a sheet matched to one part has the curvature of that part.
#[test]
fn the_continuity_of_a_seam_at_a_knot_is_that_of_the_faces_beside_it() {
    let jump = |a: &Body, b: &Body| {
        let sewn = stitch(&[a, b], 1e-6).unwrap();
        let report = crate::continuity::seam_diagnostics(&sewn, &[], 9, Default::default()).unwrap();
        assert_eq!((report.seams.len(), report.unmeasured), (1, 0));
        let seam = &report.seams[0];
        assert!(seam.normal_angle_deg.value < 1e-3, "{:?}", seam.normal_angle_deg);
        seam.curvature_jump_per_mm.value
    };
    let (below, above) = (part_cut_at_the_knot((6.5, 0.5)), part_cut_at_the_knot((16.5, 2.0)));
    let got = jump(&below, &above);
    assert!((got - 105.0 / (61.0 * 61f64.sqrt())).abs() < 1e-9, "{got}");
    let cases = [
        (&below, flat((12.0, 1.6), (21.5, 13.0)), Vec3::new(16.5, 7.0, 15.0)),
        (&above, flat((11.0, 0.4), (1.5, -11.0)), Vec3::new(6.5, -5.0, 15.0)),
    ];
    for (part, sheet, pick) in cases {
        let made = match_surface(&sheet, &[pick], part, &[Vec3::new(11.5, 1.0, 15.0)], Continuity::G2).unwrap();
        let got = jump(&made, part);
        assert!(got < 1e-6, "{pick:?}: {got}");
    }
}

// ---- Holes (#34058) -------------------------------------------------------------------------

/// A rectangle in XY from `(x0, y0)` to `(x1, y1)`.
fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop2 {
    Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)])
}

/// A plane sheet in XY over `outer` with `holes`.
fn plate(outer: Loop2, holes: Vec<Loop2>) -> Body {
    crate::patch_region(&Plane::XY, &Region2 { outer, holes }).unwrap()
}

/// Points along each edge of each loop of `body`'s one face, `n` chords an edge, loop by loop.
fn loop_points(body: &Body, n: usize) -> Vec<Vec<Vec<Vec3>>> {
    let r = body.record();
    assert_eq!(r.faces.len(), 1, "one face");
    r.faces[0]
        .loops
        .iter()
        .filter_map(|l| match l {
            b::Loop::Edges { edges } => Some(edges),
            _ => None,
        })
        .map(|edges| {
            edges
                .iter()
                .map(|u| {
                    let e = &r.edges[u.edge as usize];
                    let c = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).unwrap();
                    let [t0, t1] = e.interval;
                    (0..=n).map(|k| c.point(t0 + (t1 - t0) * k as f64 / n as f64).unwrap()).collect()
                })
                .collect()
        })
        .collect()
}

/// The length of a polyline.
fn length(poly: &[Vec3]) -> f64 {
    poly.windows(2).map(|w| w[0].dist(w[1])).sum()
}

/// The points of every hole of `body`'s face, each edge as its own polyline: every loop but the
/// longest (a hole lies inside the outer boundary, so it is shorter).
fn holes_of(body: &Body, n: usize) -> Vec<Vec<Vec3>> {
    let mut loops = loop_points(body, n);
    let total = |l: &Vec<Vec<Vec3>>| l.iter().map(|e| length(e)).sum::<f64>();
    loops.sort_by(|a, b| total(b).total_cmp(&total(a)));
    loops.into_iter().skip(1).flatten().collect()
}

/// How far a hole of `made` lies from where dropping `before`'s holes square onto `made`'s
/// surface puts them: for each point p of an original hole, the foot q of p on the rebuilt
/// surface is on the carried hole (within the drop's tolerance), and every point of the carried
/// hole is on that surface, so the distance from p to the carried hole equals the distance from p
/// to the surface, up to that tolerance and the chords' sag. The worst difference, in mm.
fn drop_error(before: &Body, made: &Body, n: usize) -> f64 {
    let patch = Patch::of(made.record(), 0).unwrap();
    let carried = holes_of(made, n);
    let mut worst = 0.0f64;
    for p in holes_of(before, 64).into_iter().flatten() {
        let to_surface = patch.normal_near(p).unwrap().1;
        let to_hole = carried.iter().map(|e| chain_distance(e, p)).fold(f64::INFINITY, f64::min);
        worst = worst.max((to_hole - to_surface).abs());
    }
    worst
}

/// The two ends of an SMLib curve, as it runs.
fn curve_ends(c: &Curve) -> (Vec3, Vec3) {
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    match c {
        Curve::Line { start, end } => (v(*start), v(*end)),
        Curve::Nurbs { points, .. } => {
            let (a, z) = (points[0], points[points.len() - 1]);
            (Vec3::new(a[0], a[1], a[2]), Vec3::new(z[0], z[1], z[2]))
        }
        Curve::Arc { center, axis, reference, radius, start, end } => {
            let (c, k, x) = (v(*center), v(*axis), v(*reference));
            let y = k.cross(x);
            let at = |t: f64| c + (x * t.det_cos() + y * t.det_sin()) * *radius;
            (at(*start), at(*end))
        }
    }
}

/// The area of `body`.
fn the_area(body: &Body) -> f64 {
    crate::measure(body).unwrap().area
}

/// A 20 × 20 plate with a Ø6 hole at (10, 10) and a 4 × 4 square hole from (3, 3), its edge
/// x = 20 matched G1 to the edge x = 25 of a coplanar plate. The rebuilt surface between two
/// coplanar boundaries that both leave along the plane is that plane, over x ∈ [0, 25] (the
/// plate without holes comes out 25 × 20), so the matched face is the 25 × 20 rectangle less the
/// two holes where they were:
/// - area 25·20 − π·3² − 4² (each cut line within the drop's tolerance `tol` of the true one, so
///   within (2π·3 + 4·4)·tol of it);
/// - the holed plate's own edges, 4 + 1 + 4 in three loops: the four sides of the 25 × 20
///   rectangle, and each hole edge carried as one curve, so cut back as one edge;
/// - the edges 2·(25 + 20) + 4·4 + 2π·3 long: the sides are the rebuilt plane's own lines; a cut
///   line within `tol` of the circle (radius 3 ± tol) is within 2π·tol of its length, and the
///   square's four within 2·tol each; the circle sampled at 4096 chords falls short by
///   2π·3·(π/4096)²/6, under 1e-5 mm. So within (2π + 8)·tol + 1e-5.
#[test]
fn a_match_keeps_the_faces_holes_where_they_were() {
    let target = plate(rect(25.0, 0.0, 35.0, 20.0), vec![]);
    let picks = [Vec3::new(25.0, 10.0, 0.0)];
    let pick = [Vec3::new(15.0, 15.0, 0.0)];
    // Without holes the match is the 25 × 20 plane, as before.
    let plain = match_surface(&plate(rect(0.0, 0.0, 20.0, 20.0), vec![]), &pick, &target, &picks, Continuity::G1).unwrap();
    assert!((the_area(&plain) - 500.0).abs() < 1e-9 * 500.0, "plain: {}", the_area(&plain));
    assert_eq!(plain.edge_count(), 4);
    let holed = plate(rect(0.0, 0.0, 20.0, 20.0), vec![Loop2::circle(Vec2::new(10.0, 10.0), 3.0), rect(3.0, 3.0, 7.0, 7.0)]);
    let made = match_surface(&holed, &pick, &target, &picks, Continuity::G1).unwrap();
    let tol = crate::smlib_sweeps::curve_tolerance(&plain);
    let pi = std::f64::consts::PI;
    let want = 500.0 - 9.0 * pi - 16.0;
    let area = the_area(&made);
    println!("holes kept: area {area} (want {want}), tolerance {tol:e}");
    assert!((area - want).abs() <= (6.0 * pi + 16.0) * tol + 1e-9 * want, "area {area} vs {want}");
    assert_eq!(holed.edge_count(), 9, "the plate: four sides, the circle and the square's four");
    assert_eq!(made.edge_count(), holed.edge_count(), "four sides, the circle and the square's four");
    assert_eq!(loop_points(&made, 1).len(), 3, "the outer loop and the two holes");
    let total: f64 = loop_points(&made, 4096).iter().flatten().map(|e| length(e)).sum();
    let want_len = 90.0 + 16.0 + 6.0 * pi;
    println!("holes kept: edges {total} mm long (want {want_len})");
    assert!((total - want_len).abs() <= (2.0 * pi + 8.0) * tol + 1e-5, "edge length {total} vs {want_len}");
    // Each loop the cut is given runs head to tail, the square's and the circle's edges turned
    // round where the loop runs against them.
    for edges in holed.record().faces[0].loops.iter().filter_map(|l| match l {
        b::Loop::Edges { edges } => Some(edges),
        _ => None,
    }) {
        let curves = loop_curves(holed.record(), edges, "the face's holes").unwrap();
        assert_eq!(curves.len(), edges.len(), "one curve an edge");
        let ends: Vec<(Vec3, Vec3)> = curves.iter().map(curve_ends).collect();
        for (k, (_, end)) in ends.iter().enumerate() {
            let next = ends[(k + 1) % ends.len()].0;
            assert!(end.dist(next) < 1e-9, "curve {k} ends {:e} mm from the next one's start", end.dist(next));
        }
    }
    // Each hole is where it was: on the plane the drop moves nothing.
    let off = drop_error(&holed, &made, 512);
    assert!(off < 1e-4, "the holes moved {off:e} mm");
}

/// A cylindrical sheet (a B-spline face) with a Ø4 hole dropped onto it from its tangent plane
/// at its middle, matched G2 to the stock cylinder. The hole changes nothing of the match: the
/// rebuilt surface is the one the sheet without the hole gets, to round-off, and still meets the
/// cylinder at G2. The hole is carried by the drop: each point of the original hole is as far
/// from the carried one as from the rebuilt surface, to within the drop's tolerance (a millionth
/// of the size) and the chords' sag (2·(1 − cos(π/512)) < 4e-5 mm), so 1e-4 mm. The face loses
/// the hole's area once more: the rebuilt surface stays within the seam's 1 mm move of the
/// original, where the curvature is 1/11 to 1/10 a millimetre, so the foot map scales areas by
/// (1 ± 1·0.1)² at most: the area cut out is within 0.8 to 1.25 of the original hole's.
#[test]
fn a_match_keeps_a_hole_of_a_curved_face() {
    let (target, picks) = cylinder_and_picks();
    let (sheet, pick) = sheet_and_pick();
    let mid = SEAM_ANGLE + SPAN * 0.5;
    let plane = Plane { origin: at(mid, R_SHEET, HEIGHT * 0.5), x: circ(mid), y: Vec3::new(0.0, 0.0, 1.0) };
    let circle = vec![Seg2::Arc { center: Vec2::ZERO, radius: 2.0, start: 0.0, sweep: std::f64::consts::TAU }];
    let far = at(SEAM_ANGLE + SPAN, R_SHEET, HEIGHT * 0.5);
    let holed = crate::surface_trim::trim_dropped_keep(&sheet, &plane, &[circle], crate::TrimKeep::Side(far)).unwrap();
    assert_eq!(loop_points(&holed, 1).len(), 2, "the sheet has its hole");
    let plain = match_surface(&sheet, &pick, &target, &picks, Continuity::G2).unwrap();
    let made = match_surface(&holed, &pick, &target, &picks, Continuity::G2).unwrap();
    assert_eq!(loop_points(&made, 1).len(), 2, "the hole is kept");
    assert_eq!(made.edge_count(), plain.edge_count() + holed.edge_count() - sheet.edge_count(), "the hole's edges come back");
    let same = deviation(&Patch::of(made.record(), 0).unwrap(), &Patch::of(plain.record(), 0).unwrap()).unwrap();
    assert!(same < 1e-9, "the hole changed the rebuilt surface by {same:e} mm");
    let (gap, deg, order) = seam_continuity(&made, &target, &picks).unwrap();
    assert!(gap < 1e-6 && deg < 0.01 && order.conditions() >= Continuity::G2.conditions(), "{gap:e} {deg} {order:?}");
    let off = drop_error(&holed, &made, 512);
    println!("curved hole: carried within {off:e} mm of the drop");
    assert!(off < 1e-4, "the hole is {off:e} mm off its drop");
    let (cut_before, cut_after) = (the_area(&sheet) - the_area(&holed), the_area(&plain) - the_area(&made));
    println!("curved hole: {cut_before} mm² before, {cut_after} mm² after");
    assert!(cut_after > 0.8 * cut_before && cut_after < 1.25 * cut_before, "{cut_after} vs {cut_before}");
    // And it is the face the match makes without the hole, cut along the hole's own edges dropped
    // the same way: the hole changes nothing but the cut.
    let r = holed.record();
    let loops: Vec<&Vec<b::OrientedEdge>> = r.faces[0]
        .loops
        .iter()
        .filter_map(|l| match l {
            b::Loop::Edges { edges } => Some(edges),
            _ => None,
        })
        .collect();
    // The hole is the shorter loop (loop_points lists the loops in the same order).
    let lengths: Vec<f64> = loop_points(&holed, 8).iter().map(|l| l.iter().map(|e| length(e)).sum()).collect();
    let k = if lengths[0] < lengths[1] { 0 } else { 1 };
    let hole = loop_curves(r, loops[k], "the face's holes").unwrap();
    let cut = crate::surface_trim::trim_dropped_curves("test", &plain, &[hole], &[far], hole_refusal).unwrap();
    let (got, want) = (the_area(&made), the_area(&cut));
    assert!((got - want).abs() <= 1e-6 * want, "{got} vs match then cut {want}");
}

/// A hole the rebuilt face cannot hold is refused with the reason, never dropped: a 20 × 20 plate
/// whose edge x = 20 is matched to a sheet that leaves x = 15 downwards, so the rebuilt face ends
/// at x = 15. A Ø4 hole at (16, 10) (x from 14 to 18) would cross that boundary, a Ø2 one at
/// (17.5, 10) lands past it; the same plate without a hole matches. The rebuilt surface ends at
/// x = 15. The first hole's circle, one curve, drops onto the face only over x < 15, so its cut
/// runs out across the boundary and makes no hole loop of the face. The second lies wholly
/// beyond x = 15, so it drops onto no face, and solidcore's drop refuses it. Both are refused as
/// a hole that does not fit, each with its own reason.
#[test]
fn a_match_refuses_a_hole_the_rebuilt_face_cannot_hold() {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let slope = Plane { origin: Vec3::new(15.0, 0.0, 0.0), x: Vec3::new(s, 0.0, -s), y: Vec3::new(0.0, 1.0, 0.0) };
    let target = crate::patch_region(&slope, &Region2 { outer: rect(0.0, 0.0, 200f64.sqrt(), 20.0), holes: vec![] }).unwrap();
    let picks = [Vec3::new(15.0, 10.0, 0.0)];
    let pick = [Vec3::new(2.0, 2.0, 0.0)];
    assert!(match_surface(&plate(rect(0.0, 0.0, 20.0, 20.0), vec![]), &pick, &target, &picks, Continuity::G1).is_ok());
    for (c, r, why) in [(16.0, 2.0, "crosses the surface's boundary"), (17.5, 1.0, "drops onto no face")] {
        let holed = plate(rect(0.0, 0.0, 20.0, 20.0), vec![Loop2::circle(Vec2::new(c, 10.0), r)]);
        let err = match_surface(&holed, &pick, &target, &picks, Continuity::G1).unwrap_err().to_string();
        println!("hole at x = {c}: {err}");
        assert!(err.contains("a hole of the face does not fit on the matched surface"), "{err}");
        assert!(err.contains(why), "{err}");
    }
}

// ---- Trims along the sides a match rebuilds (#34302) ----------------------------------------

/// The 20 × 20 plate of #34302: a 4 × 4 notch cut into its side y = 0 at x 8..12 and, when
/// `top`, a 2 × 3 notch cut into its side y = 20 at x 3..5; with `holes`.
fn notched_plate(top: bool, holes: Vec<Loop2>) -> Body {
    let mut p = vec![(0.0, 0.0), (8.0, 0.0), (8.0, 4.0), (12.0, 4.0), (12.0, 0.0), (20.0, 0.0), (20.0, 20.0)];
    if top {
        p.extend([(5.0, 20.0), (5.0, 17.0), (3.0, 17.0), (3.0, 20.0)]);
    }
    p.push((0.0, 20.0));
    let p: Vec<Vec2> = p.into_iter().map(|(x, y)| Vec2::new(x, y)).collect();
    plate(Loop2::polygon(&p), holes)
}

/// The coplanar target of the plate tests: the 10 × 20 plate at x = 25, its edge x = 25 picked,
/// and a pick on the plate to match.
fn coplanar_target() -> (Body, [Vec3; 1], [Vec3; 1]) {
    (plate(rect(25.0, 0.0, 35.0, 20.0), vec![]), [Vec3::new(25.0, 10.0, 0.0)], [Vec3::new(15.0, 15.0, 0.0)])
}

/// The runs [`side_trims`] finds on `body`'s face, the side through x = `near_x` moving.
fn side_trim_edges(body: &Body, near_x: f64) -> Vec<Vec<b::OrientedEdge>> {
    let r = body.record();
    let original = Patch::of(r, 0).unwrap();
    let near = Side::ALL.into_iter().find(|s| (original.at(*s, 0.5).unwrap().x - near_x).abs() < 1e-9).expect("the moving side");
    let far_edges = side_edges(r, 0, &original, near.opposite(), 1e-9).unwrap();
    side_trims(r, 0, &original, near, &far_edges, body.size() * 1e-6 + 1e-9)
}

/// The edge counts of the runs [`side_trim_edges`] finds.
fn side_trim_runs(body: &Body, near_x: f64) -> Vec<usize> {
    side_trim_edges(body, near_x).iter().map(Vec::len).collect()
}

/// The sheet of `a_match_refuses_a_hole_the_rebuilt_face_cannot_hold`: the plane that leaves the
/// line x = 15 of XY downwards at 45°, 20 wide, with a pick on that line.
fn slope_at_15() -> (Body, [Vec3; 1]) {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let slope = Plane { origin: Vec3::new(15.0, 0.0, 0.0), x: Vec3::new(s, 0.0, -s), y: Vec3::new(0.0, 1.0, 0.0) };
    let target = crate::patch_region(&slope, &Region2 { outer: rect(0.0, 0.0, 200f64.sqrt(), 20.0), holes: vec![] }).unwrap();
    (target, [Vec3::new(15.0, 10.0, 0.0)])
}

/// #34302: notches cut into the two sides a match rebuilds between its ends are kept where they
/// were. The plate's edge x = 20 is matched G1 to the coplanar plate's edge x = 25; the rebuilt
/// surface between two coplanar boundaries that leave along the plane is that plane over
/// x ∈ [0, 25] (the plate without notches comes out 25 × 20, area 500), and its sides y = 0 and
/// y = 20 are the plate's own, so each notch's ends drop onto them. The matched face is the
/// 25 × 20 rectangle less the two notches:
/// - area 500 − 4·4 − 2·3 = 478 (each cut line within the drop's tolerance `tol` of the true one:
///   the six notch edges are 4 + 4 + 4 + 3 + 2 + 3 = 20 long, so within 20·tol);
/// - 12 kernel edges, as the notched plate has: the four sides, y = 0 and y = 20 each in two
///   pieces either side of its notch, and the notches' 3 + 3, in one loop;
/// - the boundary 2·(25 + 20) + 4 + 4 + 3 + 3 = 104 long (each notch adds its two walls; its
///   floor replaces the piece of side it cuts out), within 2·tol an edge;
/// - every notch corner where it was, within the drop's tolerance.
#[test]
fn a_match_keeps_the_notches_in_the_sides_it_rebuilds() {
    let (target, picks, pick) = coplanar_target();
    let notched = notched_plate(true, vec![]);
    assert_eq!(notched.edge_count(), 12, "the notched plate");
    assert_eq!(side_trim_runs(&notched, 20.0), vec![3, 3], "the two notches, three edges each");
    let made = match_surface(&notched, &pick, &target, &picks, Continuity::G1).unwrap();
    let tol = crate::smlib_sweeps::curve_tolerance(&made);
    let area = the_area(&made);
    println!("notches kept: area {area} (want 478), tolerance {tol:e}");
    assert!((area - 478.0).abs() <= 20.0 * tol + 1e-9 * 478.0, "area {area}");
    assert_eq!(made.edge_count(), 12, "four sides, two of them in two pieces, and the notches' 3 + 3");
    let loops = loop_points(&made, 1);
    assert_eq!(loops.len(), 1, "one loop: the notches are in the outer boundary");
    let total: f64 = loops.iter().flatten().map(|e| length(e)).sum();
    assert!((total - 104.0).abs() <= 2.0 * 12.0 * tol + 1e-9, "boundary {total} mm long");
    let corners: Vec<Vec3> = loops.iter().flatten().flatten().copied().collect();
    for (x, y) in [(8.0, 4.0), (12.0, 4.0), (8.0, 0.0), (12.0, 0.0), (3.0, 17.0), (5.0, 17.0), (3.0, 20.0), (5.0, 20.0)] {
        let c = Vec3::new(x, y, 0.0);
        let off = corners.iter().map(|p| p.dist(c)).fold(f64::INFINITY, f64::min);
        assert!(off <= 2.0 * tol, "the notch corner ({x}, {y}) is {off:e} mm off");
    }
}

/// A notch and a hole together: the issue's notched plate with a Ø6 hole at (10, 10) (clear of
/// the notch, which reaches y = 4; the hole starts at y = 7), matched as above: the 25 × 20
/// rectangle less the notch and the hole, area 500 − 16 − 9π (the cut lines 12 + 6π long, each
/// within `tol`), 4 + 1 + 3 + 1 = 9 kernel edges (y = 0 in two pieces, the notch's three, the
/// circle as one), in two loops.
#[test]
fn a_match_keeps_a_notch_and_a_hole() {
    let (target, picks, pick) = coplanar_target();
    let holed = notched_plate(false, vec![Loop2::circle(Vec2::new(10.0, 10.0), 3.0)]);
    let made = match_surface(&holed, &pick, &target, &picks, Continuity::G1).unwrap();
    let tol = crate::smlib_sweeps::curve_tolerance(&made);
    let pi = std::f64::consts::PI;
    let want = 500.0 - 16.0 - 9.0 * pi;
    let area = the_area(&made);
    println!("notch and hole kept: area {area} (want {want})");
    assert!((area - want).abs() <= (12.0 + 6.0 * pi) * tol + 1e-9 * want, "area {area} vs {want}");
    assert_eq!(made.edge_count(), 9);
    assert_eq!(loop_points(&made, 1).len(), 2, "the outer loop with its notch, and the hole");
}

/// What the match replaces stays replaced, as on main. A notch cut into the moved side x = 20
/// (y 8..12, 4 deep) runs from that side back to it: the target takes the whole side's place,
/// so the face is what the plate without the notch gives (the same far boundary, the same
/// target: the same surface), area 500 and 4 edges. A tapered plate whose moved side is the
/// slanted edge (20, 0)–(25, 20) has a run from the side y = 0 to the corner (25, 20): two
/// different sides, so it is the moved boundary, and the match is the 30 × 20 plane between the
/// far side x = 0 and the coplanar target's edge x = 30, area 600, 4 edges.
#[test]
fn a_match_still_replaces_the_moved_side_whatever_its_shape() {
    let (target, picks, pick) = coplanar_target();
    let plain = match_surface(&plate(rect(0.0, 0.0, 20.0, 20.0), vec![]), &pick, &target, &picks, Continuity::G1).unwrap();
    let p: Vec<Vec2> = [(0.0, 0.0), (20.0, 0.0), (20.0, 8.0), (16.0, 8.0), (16.0, 12.0), (20.0, 12.0), (20.0, 20.0), (0.0, 20.0)]
        .into_iter()
        .map(|(x, y)| Vec2::new(x, y))
        .collect();
    let moved = plate(Loop2::polygon(&p), vec![]);
    assert!(side_trim_runs(&moved, 20.0).is_empty(), "a notch in the moved side is not a trim to keep");
    let made = match_surface(&moved, &pick, &target, &picks, Continuity::G1).unwrap();
    assert_eq!(made.edge_count(), 4);
    assert!((the_area(&made) - the_area(&plain)).abs() <= 1e-9 * 500.0, "{} vs {}", the_area(&made), the_area(&plain));
    let tapered = plate(Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(25.0, 20.0), Vec2::new(0.0, 20.0)]), vec![]);
    assert!(side_trim_runs(&tapered, 25.0).is_empty(), "the slanted moved side is not a trim to keep");
    let wide = plate(rect(30.0, 0.0, 40.0, 20.0), vec![]);
    let made = match_surface(&tapered, &pick, &wide, &[Vec3::new(30.0, 10.0, 0.0)], Continuity::G1).unwrap();
    assert_eq!(made.edge_count(), 4);
    assert!((the_area(&made) - 600.0).abs() <= 1e-9 * 600.0, "tapered: {}", the_area(&made));
    // A side that dips from corner to corner, (20, 20) to (10, 18) to (0, 20): its run ends at the
    // moved and the kept corners, so it is the rebuilt side itself, not a notch in it, and the
    // match is the plain plate's (the same kept side x = 0, the same target), even where the
    // rebuilt side moves at those corners (the target x = 25 running from y = −5 to y = 25).
    let dipped = plate(
        Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(10.0, 18.0), Vec2::new(0.0, 20.0)]),
        vec![],
    );
    assert!(side_trim_runs(&dipped, 20.0).is_empty(), "a run from corner to corner is the rebuilt side");
    let tall = plate(rect(25.0, -5.0, 35.0, 25.0), vec![]);
    let plain_tall = match_surface(&plate(rect(0.0, 0.0, 20.0, 20.0), vec![]), &pick, &tall, &picks, Continuity::G1).unwrap();
    let made = match_surface(&dipped, &[Vec3::new(5.0, 5.0, 0.0)], &tall, &picks, Continuity::G1).unwrap();
    assert_eq!(made.edge_count(), 4);
    assert!((the_area(&made) - the_area(&plain_tall)).abs() <= 1e-9 * 625.0, "{} vs {}", the_area(&made), the_area(&plain_tall));
}

/// The drop that carries a notch where the match bends the surface: the issue's notched plate,
/// its edge x = 20 matched G1 to the sheet that leaves x = 15 downwards at 45°. Every station of
/// the match is the same up to a move along y (the kept side x = 0 and the target's edge both
/// run along y, straight, with the same cross-section), so the rebuilt surface is that one
/// cross-section swept along y, its sides y = 0 and y = 20 lie in those planes, and the foot of
/// a point with y = 0 has y = 0: the notch's ends (8, 0) and (12, 0) drop onto the rebuilt side
/// y = 0, and the notch is kept, 8 kernel edges in one loop as the notched plate had. It is the
/// notch dropped: each notch corner of the plate is as far from the nearest corner of the matched
/// face as from the rebuilt surface (to the drop's tolerance, a millionth of the size, under
/// 1e-4 mm), and the face is the plain match cut along the notch's own edges dropped the same
/// way (areas within 1e-6 relative).
#[test]
fn a_match_keeps_a_notch_where_it_bends_the_surface() {
    let (target, picks) = slope_at_15();
    let pick = [Vec3::new(2.0, 15.0, 0.0)];
    let notched = notched_plate(false, vec![]);
    let plain = match_surface(&plate(rect(0.0, 0.0, 20.0, 20.0), vec![]), &pick, &target, &picks, Continuity::G1).unwrap();
    let made = match_surface(&notched, &pick, &target, &picks, Continuity::G1).unwrap();
    assert_eq!(made.edge_count(), 8, "four sides, y = 0 in two pieces, the notch's three");
    let loops = loop_points(&made, 1);
    assert_eq!(loops.len(), 1);
    let corners: Vec<Vec3> = loops.iter().flatten().flatten().copied().collect();
    let patch = Patch::of(plain.record(), 0).unwrap();
    for (x, y) in [(8.0, 0.0), (8.0, 4.0), (12.0, 4.0), (12.0, 0.0)] {
        let p = Vec3::new(x, y, 0.0);
        let to_surface = patch.normal_near(p).unwrap().1;
        let to_corner = corners.iter().map(|c| c.dist(p)).fold(f64::INFINITY, f64::min);
        assert!((to_corner - to_surface).abs() < 1e-4, "corner ({x}, {y}): {to_corner} to the face's corner, {to_surface} to the surface");
    }
    let runs = side_trim_edges(&notched, 20.0);
    assert_eq!(runs.len(), 1);
    let chain = loop_curves(notched.record(), &runs[0], "the trims along the face's sides").unwrap();
    let cut = crate::surface_trim::trim_dropped_curves("test", &plain, &[chain], &[Vec3::new(0.0, 10.0, 0.0)], side_trim_refusal).unwrap();
    let (got, want) = (the_area(&made), the_area(&cut));
    println!("notch on a bent surface: {got} mm² (match then cut {want}, plain {})", the_area(&plain));
    assert!((got - want).abs() <= 1e-6 * want, "{got} vs {want}");
}

/// A notch whose side the match moves at the notch's ends is refused with the reason, never
/// dropped: the target's edge x = 25 runs from y = −5 to y = 25, so the rebuilt sides run from
/// the kept corners (0, 0) and (0, 20) out to (25, −5) and (25, 25), and the side the issue's
/// notch is cut into no longer passes through its ends (8, 0) and (12, 0): they drop inside the
/// rebuilt face. The same plate without the notch matches.
#[test]
fn a_match_refuses_a_notch_whose_side_moves() {
    let target = plate(rect(25.0, -5.0, 35.0, 25.0), vec![]);
    let picks = [Vec3::new(25.0, 10.0, 0.0)];
    let pick = [Vec3::new(15.0, 15.0, 0.0)];
    assert!(match_surface(&plate(rect(0.0, 0.0, 20.0, 20.0), vec![]), &pick, &target, &picks, Continuity::G1).is_ok());
    let err = match_surface(&notched_plate(false, vec![]), &pick, &target, &picks, Continuity::G1).unwrap_err().to_string();
    println!("notch on a moving side: {err}");
    assert!(err.contains("a trim along a side of the face does not fit on the matched surface"), "{err}");
    assert!(err.contains("the rebuilt side no longer runs through its ends"), "{err}");
    // A coplanar target whose edge is x = 18 puts the moved side through the end (18, 0) of a
    // 4 × 4 notch at x 14..18 in y = 0. The picked edge is nearest the side x = 20 (mean distance
    // of that side's points 2, of y = 0's about ∫₀²⁰|x − 18|dx / 20 = (162 + 2) / 20 = 8.2, of
    // x = 0's 18), so that side moves and the rebuilt face is the plane over 0..18 × 0..20. The
    // end (18, 0) drops onto its corner, not between the corners of y = 0, so the notch would lie
    // along the new moved side: refused the same way. (A target edge at x = 12, through the end
    // of the issue's notch at x 8..12, sits nearer y = 0 and y = 20, a mean of about 5.2 against
    // x = 20's 8: the match then moves the notched side y = 0 itself, and the target replaces
    // the notch, as for any notch in the moved side.)
    let p: Vec<Vec2> = [(0.0, 0.0), (14.0, 0.0), (14.0, 4.0), (18.0, 4.0), (18.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)]
        .into_iter()
        .map(|(x, y)| Vec2::new(x, y))
        .collect();
    let late = plate(Loop2::polygon(&p), vec![]);
    assert_eq!(side_trim_runs(&late, 20.0), vec![3]);
    let short = plate(rect(18.0, 0.0, 28.0, 20.0), vec![]);
    let at18 = [Vec3::new(18.0, 10.0, 0.0)];
    let pick = [Vec3::new(5.0, 15.0, 0.0)];
    assert!(match_surface(&plate(rect(0.0, 0.0, 20.0, 20.0), vec![]), &pick, &short, &at18, Continuity::G1).is_ok());
    let err = match_surface(&late, &pick, &short, &at18, Continuity::G1).unwrap_err().to_string();
    println!("notch at the moved side: {err}");
    assert!(err.contains("the rebuilt side no longer runs through its ends"), "{err}");
}

/// A notch far shallower than the parameter band the kept side is picked by (a thousandth of
/// the 20 mm side, 0.02 mm) is still a notch: the runs are read at modelling tolerance (twice
/// the edges' own tolerance or a millionth of the size, both far under 0.01 mm). A 4 × 0.01
/// notch at x 8..12 in the side y = 0, matched as in the issue: one run of three edges, and the
/// face is the 25 × 20 rectangle less 0.04 mm², the three cut lines (4.02 mm) each within the
/// drop's tolerance `tol`, 8 kernel edges.
#[test]
fn a_match_keeps_a_shallow_notch() {
    let (target, picks, pick) = coplanar_target();
    let p: Vec<Vec2> = [(0.0, 0.0), (8.0, 0.0), (8.0, 0.01), (12.0, 0.01), (12.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)]
        .into_iter()
        .map(|(x, y)| Vec2::new(x, y))
        .collect();
    let shallow = plate(Loop2::polygon(&p), vec![]);
    assert_eq!(side_trim_runs(&shallow, 20.0), vec![3]);
    let made = match_surface(&shallow, &pick, &target, &picks, Continuity::G1).unwrap();
    let tol = crate::smlib_sweeps::curve_tolerance(&made);
    let area = the_area(&made);
    println!("shallow notch kept: area {area} (want 499.96)");
    assert!((area - 499.96).abs() <= 4.02 * tol + 1e-9 * 500.0, "area {area}");
    assert_eq!(made.edge_count(), 8);
}
