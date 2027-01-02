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

/// [`match_surface_with_warning`]'s rebuilt sheet, which must come with no warning: every trim it
/// carries is kept, or the match is refused. The cases that warn call
/// [`match_surface_with_warning`] itself.
fn match_surface(body: &Body, faces: &[Vec3], target: &Body, target_pick: &[Vec3], order: Continuity) -> Result<Body> {
    match_surface_with_warning(body, faces, target, target_pick, order, true, true, true).map(|(made, warning)| {
        assert!(warning.is_none(), "no trim is lost: {warning:?}");
        made
    })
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

/// A target turned over by Reverse Normal gives its turned sense to the rebuilt face (#42459).
#[test]
fn a_match_takes_the_sense_of_a_turned_target() {
    let (_, picks) = cylinder_and_picks();
    let (sheet, pick) = sheet_and_pick();
    let wall = cylinder_sheet(R_TARGET, SEAM_ANGLE - SPAN, SEAM_ANGLE, 9);
    let turned = crate::reverse_faces(&wall, &[]).unwrap();
    // Which way the face shows at the seam: its surface's normal there, turned by its side.
    let facing = |body: &Body| {
        let side = if crate::surfaces::face_sides(body.record())[0] { 1.0 } else { -1.0 };
        Patch::of(body.record(), 0).unwrap().normal_near(at(SEAM_ANGLE, R_TARGET, HEIGHT * 0.5)).unwrap().0 * side
    };
    for target in [&wall, &turned] {
        let made = match_surface(&sheet, &pick, target, &picks, Continuity::G1).unwrap();
        let dot = facing(&made).dot(facing(target));
        assert!(dot > 0.99, "the rebuilt face turns with its target: {dot}");
    }
    // A match saved before keeps the side of the target's surface, turned over or not.
    let (made, _) = match_surface_with_warning(&sheet, &pick, &turned, &picks, Continuity::G1, false, true, true).unwrap();
    let dot = facing(&made).dot(facing(&wall));
    assert!(dot > 0.99, "a saved match rebuilds as it was: {dot}");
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
    let far = side_pool(r, 0, &original, near.opposite(), 1e-9).unwrap();
    side_trims(r, 0, &original, near, &far, body.size() * 1e-6 + 1e-9).carried.into_iter().map(|run| run.edges).collect()
}

/// The kinds of the runs [`side_trims`] carries, as [`side_trim_edges`] reads them.
fn side_trim_kinds(body: &Body, near_x: f64) -> Vec<Kind> {
    let r = body.record();
    let original = Patch::of(r, 0).unwrap();
    let near = Side::ALL.into_iter().find(|s| (original.at(*s, 0.5).unwrap().x - near_x).abs() < 1e-9).expect("the moving side");
    let far = side_pool(r, 0, &original, near.opposite(), 1e-9).unwrap();
    side_trims(r, 0, &original, near, &far, body.size() * 1e-6 + 1e-9).carried.into_iter().map(|run| run.kind).collect()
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
    assert_eq!(side_trim_kinds(&notched, 20.0), vec![Kind::Lateral, Kind::Lateral], "main carried both");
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

// ---- Trims at the kept side (#34302, part 2) ---------------------------------------------------

/// A plane sheet in XY over the polygon through `p`.
fn polygon_plate(p: &[(f64, f64)], holes: Vec<Loop2>) -> Body {
    let p: Vec<Vec2> = p.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
    plate(Loop2::polygon(&p), holes)
}

/// The 20 × 20 plate with a 4 × 4 bite out of its corner (0, 0): the corner of the kept side
/// x = 0 when its edge x = 20 moves.
const BITE: [(f64, f64); 6] = [(4.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0), (0.0, 4.0), (4.0, 4.0)];

/// Whether every one of `corners` (x, y in XY) is a corner of `made`'s edges, within `reach`.
fn has_corners(made: &Body, corners: &[(f64, f64)], reach: f64) {
    let pts: Vec<Vec3> = loop_points(made, 1).into_iter().flatten().flatten().collect();
    for &(x, y) in corners {
        let c = Vec3::new(x, y, 0.0);
        let off = pts.iter().map(|p| p.dist(c)).fold(f64::INFINITY, f64::min);
        assert!(off <= reach, "the corner ({x}, {y}) is {off:e} mm off");
    }
}

/// #34302: a corner cut where the outer loop leaves the kept side x = 0 between its corners is
/// kept where it was. 0.69.0 read the kept side as its edges, (0, 4)–(0, 20), and rebuilt the
/// side y = 0 straight from (0, 4) to the target's (25, 0): 25·20 − ½·25·4 = 450 mm², 4 edges, the
/// cut gone. Now the kept side is read whole, x = 0 from y = 0 to 20, so the rebuilt surface
/// between the two coplanar boundaries is the plane over x ∈ [0, 25], y ∈ [0, 20] (500 mm²), and
/// the run is dropped onto it where it was (a plane: in place). Each case is that rectangle less
/// the corner, with the cut lines within the drop's tolerance `tol` of the true ones, so the area
/// within (their length)·tol:
/// - a 4 × 4 bite: 500 − 16 = 484, 6 edges (the four sides, x = 0 and y = 0 each cut short, and
///   the bite's two), boundary 2·(25 + 20) = 90 (the bite's two walls replace the 4 + 4 of the
///   sides they cut off), corners (0, 4), (4, 4), (4, 0) where they were;
/// - a chamfer (0, 4)–(4, 0): 500 − ½·4·4 = 492, 5 edges, boundary 90 − 8 + 4√2;
/// - a quarter disc of radius 4 about (0, 0), an arc edge: 500 − ¼·π·4² = 500 − 4π, 5 edges
///   (the arc comes back as one curve), boundary 90 − 8 + ¼·2π·4 = 82 + 2π.
#[test]
fn a_match_keeps_a_corner_cut_at_the_kept_side() {
    let (target, picks, pick) = coplanar_target();
    let bite = polygon_plate(&BITE, vec![]);
    assert_eq!(side_trim_runs(&bite, 20.0), vec![2], "the bite: one run of two edges");
    assert_eq!(side_trim_kinds(&bite, 20.0), vec![Kind::CornerCut]);
    let chamfer = polygon_plate(&[(4.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0), (0.0, 4.0)], vec![]);
    let pi = std::f64::consts::PI;
    let arc = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(4.0, 0.0), b: Vec2::new(20.0, 0.0) },
            Seg2::Line { a: Vec2::new(20.0, 0.0), b: Vec2::new(20.0, 20.0) },
            Seg2::Line { a: Vec2::new(20.0, 20.0), b: Vec2::new(0.0, 20.0) },
            Seg2::Line { a: Vec2::new(0.0, 20.0), b: Vec2::new(0.0, 4.0) },
            Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 4.0, start: 0.5 * pi, sweep: -0.5 * pi },
        ],
    };
    let quarter = plate(arc, vec![]);
    let cases = [
        ("bite", bite, 484.0, 6, 90.0, 8.0),
        ("chamfer", chamfer, 492.0, 5, 82.0 + 4.0 * 2f64.sqrt(), 4.0 * 2f64.sqrt()),
        ("quarter disc", quarter, 500.0 - 4.0 * pi, 5, 82.0 + 2.0 * pi, 2.0 * pi),
    ];
    for (what, sheet, want, edges, boundary, cut) in cases {
        let made = match_surface(&sheet, &pick, &target, &picks, Continuity::G1).unwrap();
        let tol = crate::smlib_sweeps::curve_tolerance(&made);
        let area = the_area(&made);
        println!("{what} at the kept corner: area {area} (want {want}), {} edges", made.edge_count());
        assert!((area - want).abs() <= cut * tol + 1e-9 * want, "{what}: area {area} vs {want}");
        assert_eq!(made.edge_count(), edges, "{what}");
        let loops = loop_points(&made, 64);
        assert_eq!(loops.len(), 1, "{what}: one loop");
        let total: f64 = loops.iter().flatten().map(|e| length(e)).sum();
        // The arc's 64 chords fall short of it by 2π·(π/2/64)²/24·4 < 1e-3 mm, the lines not at all.
        assert!((total - boundary).abs() <= 2.0 * edges as f64 * tol + 1e-3, "{what}: boundary {total} vs {boundary}");
        has_corners(&made, &[(0.0, 4.0), (4.0, 0.0), (0.0, 20.0), (25.0, 0.0), (25.0, 20.0)], 2.0 * tol);
        if what == "bite" {
            has_corners(&made, &[(4.0, 4.0)], 2.0 * tol);
        }
    }
}

/// The path the corner cuts take: the bite plate's kept side x = 0 is read whole. The face
/// untrimmed to its span is the 20 × 20 square (a plane's span is its loops' box, the plate's
/// parameter box), and its edge along x = 0 runs from (0, 0) to (0, 20), the box side's two
/// corners, as one edge; the plate's own kept edge runs only from (0, 4).
#[test]
fn a_corner_cut_reads_the_kept_side_whole() {
    let bite = polygon_plate(&BITE, vec![]);
    let r = bite.record();
    let original = Patch::of(r, 0).unwrap();
    let near = Side::ALL.into_iter().find(|s| (original.at(*s, 0.5).unwrap().x - 20.0).abs() < 1e-9).unwrap();
    let far = near.opposite();
    let (side, edges) = kept_side_whole(&bite, 0, &original, far, bite.size() * 1e-6 + 1e-9).unwrap();
    assert_eq!(edges.len(), 1, "the untrimmed square's side x = 0");
    let poly = chain_polyline(side.record(), &edges).unwrap();
    let (a, z) = (poly[0], poly[poly.len() - 1]);
    let (lo, hi) = if a.y < z.y { (a, z) } else { (z, a) };
    assert!(lo.dist(Vec3::new(0.0, 0.0, 0.0)) < 1e-9 && hi.dist(Vec3::new(0.0, 20.0, 0.0)) < 1e-9, "{lo:?} to {hi:?}");
    let runs = side_trims(r, 0, &original, near, &side_pool(r, 0, &original, far, 1e-9).unwrap(), bite.size() * 1e-6 + 1e-9);
    assert!(runs.carried.len() == 1 && runs.carried[0].leaves_kept && !runs.kept_side_rebuilt);
}

/// A corner cut and a notch in a rebuilt side on one face: the bite at (0, 0) and a 4 × 4 notch
/// x 8..12 in y = 0. Main refused this: it read the kept side as its edge from (0, 4) and rebuilt
/// y = 0 straight from there to (25, 0), which passes above the notch's ends (8, 0) and (12, 0)
/// (at x = 8 it is at y = 4 − 8·4/25 = 2.72), so the notch's side "no longer runs through its
/// ends". That refusal came from losing the bite, not from the notch: read whole, the kept side
/// runs from (0, 0), the rebuilt surface is the plane over x ∈ [0, 25], y ∈ [0, 20] as for the
/// plain plate, and both cuts drop onto it where they were. So the match builds, the one
/// intended exception to main's refusals: 500 − 16 − 16 = 468 mm² (cut lines 8 + 12 = 20 long,
/// each within `tol`), 10 edges (x = 0 from (0, 4), y = 20, x = 25, y = 0 in two pieces, the
/// bite's two and the notch's three), every corner where it was, no warning.
#[test]
fn a_match_keeps_a_corner_cut_and_a_notch_main_refused() {
    let (target, picks, pick) = coplanar_target();
    let both = polygon_plate(
        &[(4.0, 0.0), (8.0, 0.0), (8.0, 4.0), (12.0, 4.0), (12.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0), (0.0, 4.0), (4.0, 4.0)],
        vec![],
    );
    let mut kinds = side_trim_kinds(&both, 20.0);
    kinds.sort_by_key(|k| *k != Kind::Lateral);
    assert_eq!(kinds, vec![Kind::Lateral, Kind::CornerCut]);
    let made = match_surface(&both, &pick, &target, &picks, Continuity::G1).unwrap();
    let tol = crate::smlib_sweeps::curve_tolerance(&made);
    let area = the_area(&made);
    println!("bite and a notch in a rebuilt side: area {area} (want 468)");
    assert!((area - 468.0).abs() <= 20.0 * tol + 1e-9 * 468.0, "area {area}");
    assert_eq!(made.edge_count(), 10);
    has_corners(&made, &[(0.0, 4.0), (4.0, 4.0), (4.0, 0.0), (8.0, 0.0), (8.0, 4.0), (12.0, 4.0), (12.0, 0.0), (25.0, 0.0), (25.0, 20.0)], 2.0 * tol);
}

/// A hole whose edge lies along the kept side, within the band a side's edges are read in (a
/// thousandth of the side's 20 mm, 0.02 mm), is a hole still: the bite plate with a square hole
/// x 0.01..4, y 8..12, whose edge x = 0.01 is in that band. 0.69.0 refused the match (the side's
/// edges "do not run on"); read as part of the outer boundary, the hole would be left out of
/// the cut. Only the outer loop's edges are the kept side's, so the hole is carried with the
/// bite: the 25 × 20 rectangle less both, 500 − 16 − 3.99·4 = 468.04 mm² (cut lines 8 + 15.98
/// long, each within `tol`), 6 + 4 = 10 edges in two loops.
#[test]
fn a_match_keeps_a_hole_along_the_kept_side_with_a_corner_cut() {
    let (target, picks, pick) = coplanar_target();
    let holed = polygon_plate(&BITE, vec![rect(0.01, 8.0, 4.0, 12.0)]);
    let r = holed.record();
    let original = Patch::of(r, 0).unwrap();
    let near = Side::ALL.into_iter().find(|s| (original.at(*s, 0.5).unwrap().x - 20.0).abs() < 1e-9).unwrap();
    let tol = holed.size() * 1e-6 + 1e-9;
    let (all, outer) = (side_pool(r, 0, &original, near.opposite(), tol).unwrap(), outer_side_pool(r, 0, &original, near.opposite(), tol).unwrap());
    assert_eq!((all.len(), outer.len()), (2, 1), "the hole's edge x = 0.01 lies in the band; the outer loop's x = 0 alone is the kept side's");
    let made = match_surface(&holed, &pick, &target, &picks, Continuity::G1).unwrap();
    let tol = crate::smlib_sweeps::curve_tolerance(&made);
    let area = the_area(&made);
    println!("bite and a hole along the kept side: area {area} (want 468.04)");
    assert!((area - 468.04).abs() <= 23.98 * tol + 1e-9 * 468.04, "area {area}");
    assert_eq!(made.edge_count(), 10);
    assert_eq!(loop_points(&made, 1).len(), 2, "the outer loop with its bite, and the hole");
}

/// A notch in the kept side x = 0 (y 8..12, 4 deep) breaks that side's edges in two, and 0.69.0
/// refused the match ("the face's edges along that boundary do not run on from one another").
/// Its run starts and ends on the kept side, so it is carried: the kept side is read whole, the
/// rebuilt surface is the plane over x ∈ [0, 25] as for the plain plate, and the face is that
/// rectangle less the notch: 500 − 16 = 484 (the three cut lines 12 long, each within `tol`),
/// 8 edges (the four sides, x = 0 in two pieces, the notch's three), its corners where they were.
#[test]
fn a_match_keeps_a_notch_in_the_kept_side() {
    let (target, picks, pick) = coplanar_target();
    let notched = polygon_plate(&[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0), (0.0, 12.0), (4.0, 12.0), (4.0, 8.0), (0.0, 8.0)], vec![]);
    assert_eq!(side_trim_runs(&notched, 20.0), vec![3]);
    assert_eq!(side_trim_kinds(&notched, 20.0), vec![Kind::KeptNotch]);
    let made = match_surface(&notched, &pick, &target, &picks, Continuity::G1).unwrap();
    let tol = crate::smlib_sweeps::curve_tolerance(&made);
    let area = the_area(&made);
    println!("notch in the kept side: area {area} (want 484)");
    assert!((area - 484.0).abs() <= 12.0 * tol + 1e-9 * 484.0, "area {area}");
    assert_eq!(made.edge_count(), 8);
    has_corners(&made, &[(0.0, 8.0), (4.0, 8.0), (4.0, 12.0), (0.0, 12.0), (25.0, 0.0), (25.0, 20.0)], 2.0 * tol);
}

/// A bite that starts at the kept corner itself, (0, 0)–(4, 4)–(8, 0): the kept side's edge runs
/// to that corner, so the side is read from its edges as before, but 0.69.0 read a run with an
/// end at a corner as the rebuilt side and lost the bite (500 mm², 4 edges). Its ends are the
/// kept corner and a point of y = 0, both on the rebuilt boundary, so it is carried: 500 − ½·8·4
/// = 484 (cut lines 8√2 long), 6 edges (four sides, y = 0 cut short, the bite's two).
#[test]
fn a_match_keeps_a_bite_from_the_kept_corner() {
    let (target, picks, pick) = coplanar_target();
    let bite = polygon_plate(&[(0.0, 0.0), (4.0, 4.0), (8.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)], vec![]);
    assert_eq!(side_trim_runs(&bite, 20.0), vec![2]);
    assert_eq!(side_trim_kinds(&bite, 20.0), vec![Kind::FromCorner]);
    let made = match_surface(&bite, &pick, &target, &picks, Continuity::G1).unwrap();
    let tol = crate::smlib_sweeps::curve_tolerance(&made);
    let area = the_area(&made);
    println!("bite from the kept corner: area {area} (want 484)");
    assert!((area - 484.0).abs() <= 8.0 * 2f64.sqrt() * tol + 1e-9 * 484.0, "area {area}");
    assert_eq!(made.edge_count(), 6);
    has_corners(&made, &[(0.0, 0.0), (4.0, 4.0), (8.0, 0.0)], 2.0 * tol);
}

/// Corner cuts with a hole, and at both kept corners. The bite with a Ø6 hole at (10, 10): the
/// 25 × 20 rectangle less both, 500 − 16 − 9π (cut lines 8 + 6π), 6 + 1 = 7 edges in two loops.
/// Bites at (0, 0) and (0, 20), 4 × 4 each: 500 − 32 = 468 (cut lines 16), 8 edges (four sides,
/// x = 0 cut at both ends, y = 0 and y = 20 cut short, the bites' 2 + 2).
#[test]
fn a_match_keeps_corner_cuts_with_a_hole_and_at_both_corners() {
    let (target, picks, pick) = coplanar_target();
    let pi = std::f64::consts::PI;
    let holed = polygon_plate(&BITE, vec![Loop2::circle(Vec2::new(10.0, 10.0), 3.0)]);
    let made = match_surface(&holed, &pick, &target, &picks, Continuity::G1).unwrap();
    let tol = crate::smlib_sweeps::curve_tolerance(&made);
    let want = 484.0 - 9.0 * pi;
    let area = the_area(&made);
    println!("bite and hole: area {area} (want {want})");
    assert!((area - want).abs() <= (8.0 + 6.0 * pi) * tol + 1e-9 * want, "area {area} vs {want}");
    assert_eq!(made.edge_count(), 7);
    assert_eq!(loop_points(&made, 1).len(), 2, "the outer loop with its bite, and the hole");
    let both = polygon_plate(&[(4.0, 0.0), (20.0, 0.0), (20.0, 20.0), (4.0, 20.0), (4.0, 16.0), (0.0, 16.0), (0.0, 4.0), (4.0, 4.0)], vec![]);
    assert_eq!(side_trim_runs(&both, 20.0), vec![2, 2]);
    let made = match_surface(&both, &pick, &target, &picks, Continuity::G1).unwrap();
    let tol = crate::smlib_sweeps::curve_tolerance(&made);
    let area = the_area(&made);
    println!("bites at both kept corners: area {area} (want 468)");
    assert!((area - 468.0).abs() <= 16.0 * tol + 1e-9 * 468.0, "area {area}");
    assert_eq!(made.edge_count(), 8);
    assert_eq!(loop_points(&made, 1).len(), 1, "both bites in the outer loop");
}

/// A corner cut whose rebuilt side moves at its end cannot be kept, and the match is main's,
/// the cut named in the warning: the target edge x = 25 from y = −5 to 25 makes the rebuilt side
/// from the kept corner (0, 0) out to (25, −5), which at x = 4 is at y = −0.8, so the bite's end
/// (4, 0) drops inside the rebuilt face, not onto its boundary. Main read the kept side as its
/// edge, x = 0 from y = 4 to 20, and built the plane between it and the target's edge, the
/// trapezoid with parallel sides 16 and 30, 25 apart: 25·(16 + 30)/2 = 575 mm², 4 edges, without
/// the bite; so it is built now, with the warning.
///
/// The same holds wherever the rebuilt side leaves the plate's own: the sheet that leaves x = 15
/// downwards at 45° (as in `a_match_keeps_a_corner_cut_where_it_bends_the_surface`), turned 10°
/// about the vertical through (15, 0, 0). Its edge runs from (15, 0, 0) along (sin 10°, cos 10°, 0),
/// so the match leaves the kept side along (cos 10°, −sin 10°, 0) at the seam and the rebuilt
/// side from (0, 0) runs out of the plane y = 0 (its cross-section's tangent there has a y part of
/// −sin 10°·√½ ≈ −0.12): the bite's end (4, 0) drops inside the face. Main's result there has no
/// closed form, but main read the bite plate exactly as the plate whose side y = 0 runs straight
/// from (0, 4) to the moved corner (20, 0) (a taper, which a match rebuilds): the same kept edge,
/// x = 0 from y = 4 to 20, the same plane over the same 20 × 20 box, and no trim to carry. So the
/// two give the same face, areas within 1e-9 relative, 4 edges each, the taper with no warning.
#[test]
fn a_match_warns_of_a_corner_cut_whose_side_moves() {
    let target = plate(rect(25.0, -5.0, 35.0, 25.0), vec![]);
    let picks = [Vec3::new(25.0, 10.0, 0.0)];
    let pick = [Vec3::new(15.0, 15.0, 0.0)];
    let (made, warning) =
        match_surface_with_warning(&polygon_plate(&BITE, vec![]), &pick, &target, &picks, Continuity::G1, true, true, true).unwrap();
    let warning = warning.expect("the lost bite is named");
    println!("corner cut on a moving side: {warning}");
    assert!(warning.starts_with("the corner cut at the kept side could not be kept: "), "{warning}");
    assert!(warning.contains("the rebuilt side no longer runs through its ends"), "{warning}");
    let area = the_area(&made);
    assert!((area - 575.0).abs() <= 1e-9 * 575.0, "main's trapezoid: {area}");
    assert_eq!(made.edge_count(), 4);
    let (sn, cs) = (10f64.to_radians().det_sin(), 10f64.to_radians().det_cos());
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let turned = Plane { origin: Vec3::new(15.0, 0.0, 0.0), x: Vec3::new(cs * s, -sn * s, -s), y: Vec3::new(sn, cs, 0.0) };
    let slope = crate::patch_region(&turned, &Region2 { outer: rect(0.0, 0.0, 200f64.sqrt(), 20.0), holes: vec![] }).unwrap();
    let at = [Vec3::new(15.0 + 10.0 * sn, 10.0 * cs, 0.0)];
    let pick = [Vec3::new(2.0, 15.0, 0.0)];
    let (made, warning) = match_surface_with_warning(&polygon_plate(&BITE, vec![]), &pick, &slope, &at, Continuity::G1, true, true, true).unwrap();
    let warning = warning.expect("the lost bite is named");
    println!("corner cut on a turned slope: {warning}");
    assert!(
        warning.contains("the corner cut at the kept side could not be kept") && warning.contains("the rebuilt side no longer runs through its ends"),
        "{warning}"
    );
    let taper = polygon_plate(&[(0.0, 4.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)], vec![]);
    let main = match_surface(&taper, &pick, &slope, &at, Continuity::G1).unwrap();
    let (got, want) = (the_area(&made), the_area(&main));
    println!("corner cut on a turned slope: {got} mm² (the taper's {want})");
    assert!((got - want).abs() <= 1e-9 * want, "{got} vs {want}");
    assert_eq!((made.edge_count(), main.edge_count()), (4, 4));
}

/// The warning names what was lost by kind, counted: a corner cut, two notches in the kept side
/// and a cut from its corner, with a notch in a lateral side (which main carried, and which is
/// never named: it is kept or refused).
#[test]
fn a_warning_names_each_kind_of_lost_trim() {
    let run = |kind| Run { edges: Vec::new(), leaves_kept: false, kind };
    let runs = [run(Kind::KeptNotch), run(Kind::Lateral), run(Kind::CornerCut), run(Kind::KeptNotch), run(Kind::FromCorner)];
    assert_eq!(lost(&runs), "the corner cut at the kept side and the 2 notches in the kept side and the cut from a corner of the kept side");
    assert_eq!(lost(&runs[..3]), "the corner cut at the kept side and the notch in the kept side");
}

/// The corner cut where the match bends the surface: the bite plate's edge x = 20 matched G1 to
/// the sheet that leaves x = 15 downwards at 45° (as in
/// `a_match_keeps_a_notch_where_it_bends_the_surface`). Read whole, the kept side is x = 0 from
/// y = 0 to 20, the plain plate's own kept side, so the rebuilt surface is the plain plate's
/// match (the same stations, the same original plane), a cross-section swept along y: the foot of
/// (0, 4) is itself (on the kept side) and the foot of (4, 0) has y = 0 (on the rebuilt side), and
/// the face is the plain match cut along the bite dropped the same way (areas within 1e-6
/// relative), 6 edges, each bite corner as far from the face's nearest corner as from the
/// rebuilt surface (to the drop's tolerance, under 1e-4 mm).
#[test]
fn a_match_keeps_a_corner_cut_where_it_bends_the_surface() {
    let (target, picks) = slope_at_15();
    let pick = [Vec3::new(2.0, 15.0, 0.0)];
    let bite = polygon_plate(&BITE, vec![]);
    let plain = match_surface(&plate(rect(0.0, 0.0, 20.0, 20.0), vec![]), &pick, &target, &picks, Continuity::G1).unwrap();
    let made = match_surface(&bite, &pick, &target, &picks, Continuity::G1).unwrap();
    assert_eq!(made.edge_count(), 6);
    let corners: Vec<Vec3> = loop_points(&made, 1).into_iter().flatten().flatten().collect();
    let patch = Patch::of(plain.record(), 0).unwrap();
    for (x, y) in [(0.0, 4.0), (4.0, 4.0), (4.0, 0.0)] {
        let p = Vec3::new(x, y, 0.0);
        let to_surface = patch.normal_near(p).unwrap().1;
        let to_corner = corners.iter().map(|c| c.dist(p)).fold(f64::INFINITY, f64::min);
        assert!((to_corner - to_surface).abs() < 1e-4, "corner ({x}, {y}): {to_corner} to the face's corner, {to_surface} to the surface");
    }
    let runs = side_trim_edges(&bite, 20.0);
    assert_eq!(runs.len(), 1);
    let chain = loop_curves(bite.record(), &runs[0], "the trims along the face's sides").unwrap();
    let cut = crate::surface_trim::trim_dropped_curves("test", &plain, &[chain], &[Vec3::new(0.0, 12.0, 0.0)], side_trim_refusal).unwrap();
    let (got, want) = (the_area(&made), the_area(&cut));
    println!("corner cut on a bent surface: {got} mm² (match then cut {want}, plain {})", the_area(&plain));
    assert!((got - want).abs() <= 1e-6 * want, "{got} vs {want}");
}

/// Where another run leaves the kept side into the moved side, a corner cut cannot be kept, and
/// the match is main's, the cut named in the warning: a plate with the bite at (0, 0) whose top
/// side is a taper from (0, 16) on the kept side to the moved corner (20, 20). The taper is the
/// side the match rebuilds from the kept edge's end (0, 16) (main's path, kept for a taper alone),
/// which reading the kept side whole, as the bite needs, would replace by the box's side y = 20.
/// Main built the plane between the kept edge, x = 0 from y = 4 to 16, and the target's x = 25
/// from y = 0 to 20, without the bite: the trapezoid 25·(12 + 20)/2 = 400 mm², 4 edges; so it is
/// built now, with the warning. The taper alone still matches as there, with no warning: the
/// plane between x = 0, y 0..16 and x = 25, y 0..20, area 25·(16 + 20)/2 = 450, 4 edges.
#[test]
fn a_match_warns_of_a_corner_cut_beside_a_taper_from_the_kept_side() {
    let (target, picks, pick) = coplanar_target();
    let mixed = polygon_plate(&[(4.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 16.0), (0.0, 4.0), (4.0, 4.0)], vec![]);
    let r = mixed.record();
    let original = Patch::of(r, 0).unwrap();
    let near = Side::ALL.into_iter().find(|s| (original.at(*s, 0.5).unwrap().x - 20.0).abs() < 1e-9).unwrap();
    let far = side_pool(r, 0, &original, near.opposite(), 1e-9).unwrap();
    let runs = side_trims(r, 0, &original, near, &far, mixed.size() * 1e-6 + 1e-9);
    assert_eq!(runs.carried.len(), 1, "the bite");
    assert!(runs.carried[0].leaves_kept && runs.kept_side_rebuilt, "the taper leaves the kept side into the moved corner");
    let (made, warning) = match_surface_with_warning(&mixed, &pick, &target, &picks, Continuity::G1, true, true, true).unwrap();
    let warning = warning.expect("the lost bite is named");
    println!("bite and taper: {warning}");
    assert!(warning.starts_with("the corner cut at the kept side could not be kept: "), "{warning}");
    assert!(warning.contains("the kept side cannot be read whole"), "{warning}");
    let area = the_area(&made);
    println!("bite and taper: area {area} (want 400, as on main)");
    assert!((area - 400.0).abs() <= 1e-9 * 400.0, "main's trapezoid: {area}");
    assert_eq!(made.edge_count(), 4);
    let taper = polygon_plate(&[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 16.0)], vec![]);
    assert!(side_trim_runs(&taper, 20.0).is_empty(), "a taper into the moved corner is the rebuilt side");
    let made = match_surface(&taper, &pick, &target, &picks, Continuity::G1).unwrap();
    let area = the_area(&made);
    println!("taper alone: area {area} (want 450, as on main)");
    assert!((area - 450.0).abs() <= 1e-9 * 450.0, "area {area}");
    assert_eq!(made.edge_count(), 4);
}

/// A failure inside the kernel while the kept side is built closer (its stations and the target's)
/// costs that only: the face built through 33 stations stays, as 0.74.0 gives it. A stop ends the
/// match. The distance asked for here is below any, so closer stations are always tried.
#[test]
fn a_kernel_failure_in_a_closer_build_leaves_the_face_as_built() {
    let sheet = cylinder_sheet(R_SHEET, 0.0, SPAN, 9);
    let patch = Patch::of(sheet.record(), 0).unwrap();
    let far = bridge::chain(&sheet, &[at(SPAN, R_SHEET, 0.5 * HEIGHT)]).unwrap();
    let (near_mid, far_mid) = (at(0.0, R_SHEET, 0.5 * HEIGHT), at(SPAN, R_SHEET, 0.5 * HEIGHT));
    let refined = |fails: fn() -> KernelError| {
        let asked = std::cell::Cell::new(0);
        let closer = |stations: usize| -> Result<[Vec<Frame>; 2]> {
            asked.set(stations);
            Err(fails())
        };
        let seam = Seam {
            near: (&sheet, crate::bridge::Beside::Face(0), &far),
            hold: Some(-1.0),
            leave: (far_mid - near_mid).normalized().unwrap(),
            order: Continuity::G1,
            original: &patch,
            mid: near_mid,
            opposes: &|_| false,
        };
        let out = seam.refined(sheet.clone(), [0.0, 0.0], (&sheet, &far), -1.0, &closer);
        assert_eq!(asked.get(), 2 * STATIONS - 1, "closer stations are asked for once");
        out
    };
    let out = refined(|| KernelError::Internal("stations".into())).unwrap();
    assert_eq!(out.record().faces[0].parameters(), sheet.record().faces[0].parameters());
    assert!(matches!(refined(|| KernelError::Stopped("stations".into())), Err(KernelError::Stopped(_))));
}

/// Of two coplanar faces, over x ∈ [−10, 0] and [0, 10], the pick at (5, 5) is on the second. Where
/// the distances to the faces as trimmed fail, that can't be told, and it is said; on a floor with a
/// wall 5 mm away the floor is the nearest by its surface alone, and there is nothing to say. A stop
/// is passed on.
#[test]
fn a_pick_that_cannot_be_told_from_another_face_is_said() {
    let plate = |plane: Plane, x: f64| {
        let outer = Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 10.0, 0.0), Vec2::new(x + 10.0, 10.0), Vec2::new(x, 10.0)]);
        crate::patch_region(&plane, &Region2 { outer, holes: vec![] }).unwrap()
    };
    let pick = Vec3::new(5.0, 5.0, 0.0);
    let flat = stitch(&[&plate(Plane::XY, -10.0), &plate(Plane::XY, 0.0)], 1e-6).unwrap();
    let distances: Trimmed = &|p| flat.faces_within(p, 1.0);
    let told = face_near(&flat, &[pick], 1.0, Some(distances)).unwrap();
    assert_eq!(told, (flat.face_at(pick, 1e-6).unwrap(), None));
    let fails: Trimmed = &|_| Err(KernelError::Internal("distances".into()));
    let (_, note) = face_near(&flat, &[pick], 1.0, Some(fails)).unwrap();
    let note = note.expect("a note");
    assert!(note.contains("could not be told") && note.contains("distances"), "{note}");

    let upright = Plane { origin: Vec3::ZERO, x: Vec3::new(0.0, 0.0, 1.0), y: Vec3::new(0.0, 1.0, 0.0) };
    let bent = stitch(&[&plate(upright, 0.0), &plate(Plane::XY, 0.0)], 1e-6).unwrap();
    let floor = bent.face_at(pick, 1e-6).unwrap();
    assert_eq!(face_near(&bent, &[pick], 1.0, Some(fails)).unwrap(), (floor, None));

    let stopped: Trimmed = &|_| Err(KernelError::Stopped("distances".into()));
    assert!(matches!(face_near(&flat, &[pick], 1.0, Some(stopped)), Err(KernelError::Stopped(_))));
}

/// The four quarters of an ellipse of half axes `a` and `b` about the origin, from the point at
/// `start` radians, counter-clockwise or `back`.
fn ellipse(a: f64, b: f64, start: f64, back: bool) -> Vec<Seg2> {
    let turn = if back { -std::f64::consts::FRAC_PI_2 } else { std::f64::consts::FRAC_PI_2 };
    let sign = if back { -1.0 } else { 1.0 };
    let point = |t: f64| Vec2::new(a * t.det_cos(), b * t.det_sin());
    (0..4)
        .map(|i| {
            let t = start + turn * f64::from(i);
            let p = point(t);
            let apex = Vec2::new(p.x - sign * a * t.det_sin(), p.y + sign * b * t.det_cos());
            Seg2::Conic { a: p, apex, b: point(t + turn), w: std::f64::consts::FRAC_1_SQRT_2 }
        })
        .collect()
}

/// The wall an ellipse of half axes 10 and 6 sweeps from `z0` to `z1`, one face, its rims
/// starting at `start` radians.
fn elliptical_wall(start: f64, back: bool, z0: f64, z1: f64) -> Body {
    crate::extrude_sheet_whole_curves(&Plane::XY, &[ellipse(10.0, 6.0, start, back)], z0, z1, &|_, _| true).unwrap()
}

/// The circumference of [`ellipse`] of half axes 10 and 6, by its exact arc length at 4096 even
/// angles (periodic, so exact to rounding): 51.054 mm.
fn around_the_ellipse() -> f64 {
    let steps = 4096;
    (0..steps)
        .map(|k| std::f64::consts::TAU * f64::from(k) / f64::from(steps))
        .map(|t| (10.0 * t.det_sin()).det_hypot(6.0 * t.det_cos()))
        .sum::<f64>()
        * std::f64::consts::TAU
        / f64::from(steps)
}

/// The wall [`elliptical_wall`] from z = 0 to 20 stitched to its floor, the floor or the wall first.
/// Floor first, its kept rim is the floor's four arcs, which start a quarter turn from the wall's own
/// seam.
fn elliptical_cup(floor_first: bool) -> Body {
    let floor = crate::patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs: ellipse(10.0, 6.0, 0.0, false) }, holes: Vec::new() }).unwrap();
    let wall = elliptical_wall(0.0, false, 0.0, 20.0);
    let cup = stitch(&if floor_first { [&floor, &wall] } else { [&wall, &floor] }, 1e-3).unwrap();
    assert_eq!((cup.face_count(), cup.is_surface()), (2, true));
    cup
}

/// The face of `made`, a match of `body`, that is the rebuilt one, the face of `body` under `pick`.
fn rebuilt_face(made: &Body, body: &Body, pick: Vec3) -> usize {
    let was = body.face_at(pick, 1e-6).unwrap();
    crate::match_sheet::origins(made).unwrap().iter().position(|f| *f == was).unwrap()
}

/// Whether a match's `warning` says no more than that the faces joined to the rebuilt one were turned
/// over with it, as they are where the target faces against the sheet
/// ([`crate::match_sheet::TURNED`]): nothing lost, come apart or crossed.
fn only_turned(warning: Option<&str>) -> bool {
    warning.is_none_or(|w| w == crate::match_sheet::TURNED)
}

/// How far the sections of a rebuilt wall, face `face` of `made`, lean from the z axis, at most: the
/// distance in x and y between the two ends of a section (one parameter line across the wall), in
/// mm. Stations are placed by a chain's length along 64 chords an edge, so two rims' partners lie a
/// few microns apart round these walls; a twisted wall's lie millimetres apart.
fn worst_lean(made: &Body, face: usize) -> f64 {
    let patch = Patch::of(made.record(), face).unwrap();
    (0..=64)
        .map(|k| f64::from(k) / 64.0)
        .map(|t| patch.at(Side::V1, t).unwrap() - patch.at(Side::V0, t).unwrap())
        .map(|d| Vec3::new(d.x, d.y, 0.0).len())
        .fold(0.0, f64::max)
}

/// A closed wall matched to a rim of its own section 5 mm above it is the straight wall 25 high,
/// wherever its own rim and the target's start and whichever way round they run (#41929). Stitched
/// to its floor, floor first, its kept rim is the floor's four arcs, which start a quarter turn
/// from the wall's own seam: the first case came out 1136.2 mm², twisted, without a word.
#[test]
fn a_closed_wall_is_matched_straight_wherever_the_two_rims_start() {
    // The rebuilt wall is 51.054·25 = 1276.35 mm²; with the floor it stands on, which stays
    // (#36287), π·10·6 = 188.50 mm² more: 1464.85.
    let walls = around_the_ellipse() * 25.0;
    let floor = std::f64::consts::PI * 60.0;
    let (wall, cup) = (elliptical_wall(0.0, false, 0.0, 20.0), elliptical_cup(true));
    let (on, rim) = (Vec3::new(0.0, 6.0, 10.0), Vec3::new(0.0, 6.0, 25.0));
    for (name, body, expected) in [("the wall", &wall, walls), ("the wall on its floor", &cup, walls + floor)] {
        for degrees in [0.0f64, 37.0, 180.0, 250.0] {
            for back in [false, true] {
                let target = elliptical_wall(degrees.to_radians(), back, 25.0, 40.0);
                for order in [Continuity::G1, Continuity::G2] {
                    let case = format!("{name}, target from {degrees} back {back}, {order:?}");
                    let (made, warning) =
                        match_surface_with_warning(body, &[on], &target, &[rim], order, true, true, true).unwrap_or_else(|e| panic!("{case}: {e}"));
                    assert!(only_turned(warning.as_deref()), "{case}: {warning:?}");
                    let (area, lean) = (the_area(&made), worst_lean(&made, rebuilt_face(&made, body, on)));
                    assert!((area - expected).abs() < 0.1, "{case}: {area} mm², not {expected}");
                    assert!(lean < 0.01, "{case}: a section leans {lean} mm");
                }
            }
        }
    }
}

/// A closed wall on a floor it shares its kept rim with, the two stitched in either order, matched to
/// rims that start where the wall's does or elsewhere and run either way round (#36287 with #41929).
/// Through 33 stations the kept side misses the ellipse by more than the floor is sewn within, so it
/// is built again through more, and each of those builds pairs the two rims as the first does: the
/// wall is straight, sewn to the floor along all four of its arcs, and the two are 51.054·25 + π·10·6
/// = 1464.85 mm². A match saved before the other faces were kept gives the wall alone, 1276.35 mm²,
/// as straight, through its 33 stations.
#[test]
fn a_closed_wall_built_closer_to_its_floor_is_straight_and_still_sewn() {
    let cups = [("floor, wall", elliptical_cup(true)), ("wall, floor", elliptical_cup(false))];
    let (on, rim) = (Vec3::new(0.0, 6.0, 10.0), Vec3::new(0.0, 6.0, 25.0));
    let walls = around_the_ellipse() * 25.0;
    let targets = [(0.0f64, false), (0.0, true), (37.0, false), (37.0, true), (250.0, false), (250.0, true)];
    for (i, (degrees, back)) in (0..2).flat_map(|i| targets.map(|t| (i, t))) {
        let (stitched, cup) = &cups[i];
        let case = format!("{stitched}, target from {degrees} back {back}");
        let target = elliptical_wall(degrees.to_radians(), back, 25.0, 40.0);
        let matched = |keep_others: bool| match_surface_with_warning(cup, &[on], &target, &[rim], Continuity::G1, true, keep_others, true).unwrap();
        let (made, warning) = matched(true);
        assert!(only_turned(warning.as_deref()), "{case}: {warning:?}");
        assert_eq!(made.face_count(), 2, "{case}");
        let wall = rebuilt_face(&made, cup, on);
        let r = made.record();
        assert_eq!(crate::surface_extend::shared_edges(r, wall, 1 - wall).len(), 4, "{case}: sewn along the floor's four arcs");
        let open = r.edges.iter().filter(|e| e.uses.iter().any(|u| u.face as usize != wall) && e.uses.len() != 2).count();
        assert_eq!(open, 0, "{case}: the floor has no free edge");
        let (area, lean) = (the_area(&made), worst_lean(&made, wall));
        assert!((area - walls - std::f64::consts::PI * 60.0).abs() < 0.1, "{case}: {area} mm²");
        assert!(lean < 0.01, "{case}: a section leans {lean} mm");

        let (alone, warning) = matched(false);
        assert_eq!((alone.face_count(), warning), (1, None), "{case}");
        let (area, lean) = (the_area(&alone), worst_lean(&alone, 0));
        assert!((area - walls).abs() < 0.1, "{case}, alone: {area} mm², not {walls}");
        assert!(lean < 0.01, "{case}, alone: a section leans {lean} mm");
        assert_ne!(alone.record().faces[0].parameters(), r.faces[wall].parameters(), "{case}: built closer where the floor is kept");
    }
}

/// A round wall matched to the lower rim of a solid cylinder of its own radius continues the
/// cylinder's wall down to it, wherever that rim starts (#41929): the wall's other side stands
/// straight below the rim, square to the cylinder's flat end, so only its wall can be continued.
/// Read towards the point opposite the rim's start, the two faces could not be told apart, and the
/// match was refused or continued the end.
#[test]
fn a_round_wall_is_matched_to_a_solids_rim_wherever_it_starts() {
    let around = || vec![vec![Seg2::Arc { center: Vec2::ZERO, radius: R_TARGET, start: 0.0, sweep: std::f64::consts::TAU }]];
    let wall = crate::extrude_sheet(&Plane::XY, &around(), 0.0, 6.0).unwrap();
    // The wall over z in [0, 8]: the solid's rim is 2 above the wall's own.
    let expected = std::f64::consts::TAU * R_TARGET * 8.0;
    for degrees in [0.0f64, 90.0, 180.0, 250.0] {
        let solid = cylinder(Vec3::new(0.0, 0.0, 8.0), Vec3::Z, R_TARGET, 15.0).unwrap();
        let solid = crate::transform(&solid, Vec3::ZERO, Vec3::ZERO, Vec3::Z, degrees.to_radians()).unwrap();
        for order in [Continuity::G1, Continuity::G2] {
            let made = match_surface(&wall, &[at(1.0, R_TARGET, 3.0)], &solid, &[at(1.0, R_TARGET, 8.0)], order)
                .unwrap_or_else(|e| panic!("the solid turned {degrees}, {order:?}: {e}"));
            let (area, lean) = (the_area(&made), worst_lean(&made, 0));
            assert!((area - expected).abs() < 0.01, "the solid turned {degrees}, {order:?}: {area} mm², not {expected}");
            assert!(lean < 0.01, "the solid turned {degrees}, {order:?}: a section leans {lean} mm");
        }
    }
}

/// A mirrored edge that leaves its plane between the points it is read at is refused with the
/// distance, by Match and by Patch (#40202): along x = 0 the sheet's edge is straight but for the
/// control point 4, 0.1 off it, which its cubic follows over five even knots 5e-4 apart, up to 2/3
/// of it.
#[test]
fn a_narrow_bump_off_the_mirror_plane_is_refused() {
    let inner = (0..5).map(|i| 0.500_953 + 5e-4 * f64::from(i));
    let knots: Vec<f64> = [0.0; 4].into_iter().chain(inner).chain([1.0; 4]).collect();
    let row = |x: f64, bump: f64| -> Vec<Vec3> {
        let y = |i: usize| 10.0 * knots.iter().skip(i + 1).take(3).sum::<f64>();
        (0..9).map(|i| Vec3::new(if i == 4 { x + bump } else { x }, y(i), 0.0)).collect()
    };
    let plane = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
    let pick = Vec3::new(0.0, 7.5, 0.0);
    for bump in [0.0, 0.1] {
        let controls = [row(0.0, bump), row(15.0, 0.0)].concat();
        let surface = solidcraft_geom::bspline::NurbsSurface::new([3, 1], [knots.clone(), vec![0.0, 0.0, 1.0, 1.0]], &controls, &[1.0; 18]).unwrap();
        let sheet = crate::surfaces::tensor_sheet(&surface).unwrap();
        let matched =
            match_surface_with_warning(&sheet, &[Vec3::new(7.5, 7.5, 0.0)], &sheet, &[pick], MatchSeam::Mirror(Some(plane)), true, true, true);
        let spec = solidcraft_kernel_api::op_values::PatchSpec { mirrors: vec![(pick, Some(plane))], ..Default::default() };
        let rim = [pick, Vec3::new(15.0, 7.5, 0.0), Vec3::new(7.5, 0.0, 0.0), Vec3::new(7.5, 30.0, 0.0)];
        let patched = crate::fill::patch_edges_report(&sheet, &rim, &spec);
        let said = [matched.err(), patched.err()].map(|e| e.map(|e| e.to_string()));
        let refused = said.each_ref().map(|e| e.as_ref().is_some_and(|e| e.contains("0.067 mm off it")));
        assert_eq!((refused, said.iter().flatten().count()), if bump > 0.0 { ([true; 2], 2) } else { ([false; 2], 0) }, "{bump}: {said:?}");
    }
}

// ---- A target edge that runs unevenly (#46635) ------------------------------------------------

/// The patch over `x` in [x0, x1] and `y` in [0, 30] (times `size`) of the surface
/// z = -x²/200 + x (0.1 + y / 300) + e(y), where e is the parabola with the control heights
/// (`ends`.0, 0, `ends`.1), so that the edge at x = 0 is z = e(y). Degree 2 both ways holds it
/// exactly: a quadratic's three control values over [a, b] are f(a), f(a) + f'(a)(b - a)/2, f(b).
fn beside_an_uneven_edge(ends: (f64, f64), [x0, x1]: [f64; 2], size: f64) -> Body {
    // The height's control values along x at the control heights and slopes of one column in y.
    let column = |e: f64, slope: f64| {
        let f = |x: f64| -x * x / 200.0 + x * slope + e;
        [f(x0), f(x0) + (slope - x0 / 100.0) * (x1 - x0) / 2.0, f(x1)]
    };
    let heights = [column(ends.0, 0.1), column(0.0, 0.15), column(ends.1, 0.2)];
    let mut controls = Vec::new();
    for (y, heights) in [0.0, 15.0, 30.0].into_iter().zip(heights) {
        for (x, z) in [x0, 0.5 * (x0 + x1), x1].into_iter().zip(heights) {
            controls.push(Vec3::new(x, y, z) * size);
        }
    }
    let knots = || vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    crate::surfaces::tensor_sheet(&solidcraft_geom::bspline::NurbsSurface::new([2, 2], [knots(), knots()], &controls, &[1.0; 9]).unwrap()).unwrap()
}

/// A flat 30 x 30 sheet beside that edge, 2 above it, and a pick on it (times `size`).
fn flat_beside(size: f64) -> (Body, [Vec3; 1]) {
    let corner = |x: f64, y: f64| Vec3::new(x, y, 2.0) * size;
    let controls = [corner(0.0, 0.0), corner(30.0, 0.0), corner(0.0, 30.0), corner(30.0, 30.0)];
    let knots = || vec![0.0, 0.0, 1.0, 1.0];
    let surface = solidcraft_geom::bspline::NurbsSurface::new([1, 1], [knots(), knots()], &controls, &[1.0; 4]).unwrap();
    (crate::surfaces::tensor_sheet(&surface).unwrap(), [corner(15.0, 15.0)])
}

/// The sheet `made`'s seam against the surface of [`beside_an_uneven_edge`], by its equation: at
/// (0, y, e(y)) the gradient of the height is (0.1 + y / 300, e'(y)) and its second derivatives are
/// z_xx = -1/100, z_xy = 1/300 and z_yy = e'' = (`ends`.0 + `ends`.1) / 450. With W the length of
/// N = (-z_x, -z_y, 1), a curve leaving along the unit tangent t has the normal curvature
/// (z_xx t_x² + 2 z_xy t_x t_y + z_yy t_y²) / W.
fn assert_continues_the_uneven_edge(made: &Body, ends: (f64, f64), size: f64, what: &str) {
    let patch = Patch::of(made.record(), 0).unwrap();
    for t in stations() {
        let (p, leave, bend, _) = seam_at(made, t);
        let y = p.y / size;
        let s = y / 30.0;
        let e = ends.0 * (1.0 - s) * (1.0 - s) + ends.1 * s * s;
        assert!((p - Vec3::new(0.0, y, e) * size).len() < 1e-5 * size, "{what}, {t}: the seam at {p:?}, height {e} expected");
        let slopes = (0.1 + y / 300.0, (ends.1 * s - ends.0 * (1.0 - s)) / 15.0);
        let normal = Vec3::new(-slopes.0, -slopes.1, 1.0);
        let (n, _) = patch.normal_near(p).unwrap();
        let angle = angle_deg(n, normal);
        assert!(angle < 0.01, "{what}, {t}: the normal leans {angle}");
        let second = -leave.x * leave.x / 100.0 + leave.x * leave.y / 150.0 + leave.y * leave.y * (ends.0 + ends.1) / 450.0;
        let want = second / normal.len() / size;
        let got = bend.dot(normal) / normal.len();
        assert!((got - want).abs() < 1e-4 / size, "{what}, {t}: curvature {got}, {want} expected");
    }
}

/// The ends of the edge's parabola: even, and two uneven ones of the same middle, -1.125.
const UNEVEN: [(f64, f64); 3] = [(-2.25, -2.25), (-2.025, -2.475), (-1.50075, -2.99925)];

/// A match continues a curved edge whose two halves differ in length as it does an even one, at
/// any size. The middle of the edge's 32 chords then lies between two of its points, up to
/// (30/32)² / 8 · 0.01 = 0.0011 off the surface at size 1, and no face was found there. So a match
/// saved before (`edge_middle` off) was refused; it builds too, and the same.
#[test]
fn a_g2_match_continues_an_uneven_curved_edge() {
    for size in [0.01, 1.0, 100.0] {
        for ends in UNEVEN {
            let what = format!("size {size}, ends {ends:?}");
            let target = beside_an_uneven_edge(ends, [-20.0, 0.0], size);
            let (sheet, pick) = flat_beside(size);
            let picks = [Vec3::new(0.0, 15.0, -1.125) * size];
            let chain = bridge::chain(&target, &picks).unwrap();
            let poly = chain_polyline(target.record(), &chain).unwrap();
            // The edge's own middle is on the face; the chord's is too only where the edge is even.
            let off = |p: Vec3| Patch::of(target.record(), 0).unwrap().normal_near(p).unwrap().1 / size;
            assert!(off(edge_mid(target.record(), &chain, &poly).unwrap()) < 1e-8, "{what}");
            assert_eq!(off(chain_mid(&poly).unwrap()) < 1e-6, ends.0 == ends.1, "{what}");
            let made = match_surface(&sheet, &pick, &target, &picks, Continuity::G2).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_continues_the_uneven_edge(&made, ends, size, &what);
            if ends == UNEVEN[2] {
                let on_chord = support_faces(&target, &chain, &poly, Vec3::X, Middle::Chord);
                let why = on_chord.err().map(|e| e.to_string()).unwrap_or_default();
                assert!(why.contains("no face of the target holds the picked edges"), "{what}: {why}");
            }
            let (saved, warning) = match_surface_with_warning(&sheet, &pick, &target, &picks, Continuity::G2, true, true, false)
                .unwrap_or_else(|e| panic!("{what}, saved: {e}"));
            assert_eq!(warning, None, "{what}, saved");
            assert!(saved.record().faces[0].parameters() == made.record().faces[0].parameters(), "{what}: a saved match is the same");
            let (gap, deg, order) = seam_continuity(&made, &target, &picks).unwrap();
            // `seam_continuity` measures the gap to the edge's chords, 0.0011 off the edge at most.
            assert!(gap < 0.0012 * size && deg < 0.01 && order.conditions() >= 2, "{what}: {gap} {deg} {order:?}");
        }
    }
}

/// The same where that edge is two curves, cut at y = 12 by the sheets sewn to its other side: the
/// middle falls on the second.
#[test]
fn a_g2_match_continues_an_uneven_edge_of_two_curves() {
    let ends = UNEVEN[2];
    let target = beside_an_uneven_edge(ends, [-20.0, 0.0], 1.0);
    let beyond = beside_an_uneven_edge(ends, [0.0, 10.0], 1.0);
    let cut = crate::SplitTool::Plane(Plane { origin: Vec3::new(0.0, 12.0, 0.0), x: Vec3::X, y: Vec3::Z });
    let part = |y: f64| crate::trim(&beyond, &cut, Vec3::new(5.0, y, 0.0)).unwrap();
    let target = stitch(&[&target, &part(5.0), &part(20.0)], 1e-6).unwrap();
    let height = |y: f64| ends.0 * (1.0 - y / 30.0) * (1.0 - y / 30.0) + ends.1 * y * y / 900.0;
    let picks = [Vec3::new(0.0, 6.0, height(6.0)), Vec3::new(0.0, 21.0, height(21.0))];
    let chain = bridge::chain(&target, &picks).unwrap();
    assert_eq!((target.face_count(), chain.len()), (3, 2), "three faces, the edge in two curves");
    let poly = chain_polyline(target.record(), &chain).unwrap();
    let mid = edge_mid(target.record(), &chain, &poly).unwrap();
    assert!((mid.z - height(mid.y)).abs() < 1e-9 && mid.y > 14.0 && mid.y < 16.0, "on the second curve: {mid:?}");
    let (sheet, pick) = flat_beside(1.0);
    let made = match_surface(&sheet, &pick, &target, &picks, Continuity::G2).unwrap();
    assert_continues_the_uneven_edge(&made, ends, 1.0, "two curves");
}

/// An edge that is not on the face it bounds (here 0.01 above it all along, as a file may hold it)
/// still gives a match nothing to go on from.
#[test]
fn a_match_refuses_an_uneven_edge_off_its_face() {
    let target = beside_an_uneven_edge(UNEVEN[2], [-20.0, 0.0], 1.0);
    let lifted = crate::transform(&target, Vec3::Z * 0.01, Vec3::ZERO, Vec3::Z, 0.0).unwrap();
    let mut record = target.record().clone();
    record.vertices.clone_from(&lifted.record().vertices);
    record.edges.clone_from(&lifted.record().edges);
    let target = Body::from_record(record).unwrap();
    let (sheet, pick) = flat_beside(1.0);
    let refused = match_surface_with_warning(&sheet, &pick, &target, &[Vec3::new(0.0, 15.0, -1.115)], Continuity::G2, true, true, true);
    let why = refused.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(why.contains("no face of the target holds the picked edges"), "{why}");
}

/// A solid 20 deep under z = 0 whose edge in the plane z = 0 from (0, 0) to (30, 0) is the cubic with
/// the inner control points `inner`: a curved wall and the flat top share it.
fn wall_under_a_flat_top(inner: [(f64, f64); 2]) -> Body {
    let v = Vec2::new;
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let [p2, p1] = inner.map(|(x, y)| v(x, y));
    let segs = vec![
        line(v(0.0, 0.0), v(0.0, -25.0)),
        line(v(0.0, -25.0), v(30.0, -25.0)),
        line(v(30.0, -25.0), v(30.0, 0.0)),
        Seg2::Cubic { p0: v(30.0, 0.0), p1, p2, p3: v(0.0, 0.0) },
    ];
    crate::extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], -20.0, 0.0).unwrap().pop().unwrap()
}

/// A flat sheet over x in [0, 30] from y = 3 at z = 1 to y = 3 + `lean` at z = 31, and a pick on it.
fn leaning_sheet(lean: f64) -> (Body, [Vec3; 1]) {
    let corner = |x: f64, k: f64| Vec3::new(x, 3.0 + lean * k, 1.0 + 30.0 * k);
    let controls = [corner(0.0, 0.0), corner(30.0, 0.0), corner(0.0, 1.0), corner(30.0, 1.0)];
    let knots = || vec![0.0, 0.0, 1.0, 1.0];
    let surface = solidcraft_geom::bspline::NurbsSurface::new([1, 1], [knots(), knots()], &controls, &[1.0; 4]).unwrap();
    (crate::surfaces::tensor_sheet(&surface).unwrap(), [corner(15.0, 0.5)])
}

/// An even and an uneven edge of a curved wall and a flat top, as the cubics' inner control points, a
/// point of the edge, and its direction at x. Both are parabolas raised by one degree, whose inner
/// points lie 2/3 of the way from an end to the parabola's own:
/// - even, (0, 0), (15, 8), (30, 0): x = 30 s, y = 16 s (1 - s), direction (30, 16 - 32 s);
/// - uneven, (0, 0), (10, 10), (30, 0): x = 20 s + 10 s², y = 20 s (1 - s), so s = √(1 + x / 10) - 1,
///   direction (20 + 20 s, 20 - 40 s).
type TopEdge = ([(f64, f64); 2], Vec3, fn(f64) -> Vec3);
const EVEN_TOP: TopEdge =
    ([(10.0, 16.0 / 3.0), (20.0, 16.0 / 3.0)], Vec3 { x: 15.0, y: 4.0, z: 0.0 }, |x| Vec3::new(30.0, 16.0 - 32.0 * x / 30.0, 0.0));
const UNEVEN_TOP: TopEdge = ([(20.0 / 3.0, 20.0 / 3.0), (50.0 / 3.0, 20.0 / 3.0)], Vec3 { x: 12.5, y: 5.0, z: 0.0 }, |x| {
    let s = (1.0 + x / 10.0).sqrt() - 1.0;
    Vec3::new(20.0 + 20.0 * s, 20.0 - 40.0 * s, 0.0)
});

/// An edge a curved wall shares with a flat top is matched from the wall, also where its halves
/// differ in length: the sheet stands over it and leans 10 over 30. The chords of such an edge lie in
/// the top, which alone was found, so the match left flat, 90° from the wall.
///
/// The match leaves from the edge's middle towards the middle of the kept side, (15, 13, 31), turned
/// into the wall's tangent plane. So the seam's direction has no part along the wall's normal, the
/// edge's own turned by 90°. What is left of it beside z is at most (15 - 12, 13 - 4), 9.5, against 31
/// up: it rises by 31 / √(31² + 9.5²) = 0.956 at least. In the top it would rise by 0.
///
/// A match saved before keeps the flat one; one from an even edge is the same to the bit.
#[test]
fn a_match_goes_on_from_the_wall_beside_a_flat_top() {
    let (sheet, pick) = leaning_sheet(10.0);
    for (what, (inner, on, direction)) in [("even", EVEN_TOP), ("uneven", UNEVEN_TOP)] {
        let target = wall_under_a_flat_top(inner);
        for order in [Continuity::G1, Continuity::G2] {
            let matched = |edge_middle: bool| {
                let made = match_surface_with_warning(&sheet, &pick, &target, &[on], order, true, true, edge_middle);
                let (made, warning) = made.unwrap_or_else(|e| panic!("{what}, {order:?}: {e}"));
                assert_eq!(warning, None, "{what}, {order:?}");
                made
            };
            let (made, before) = (matched(true), matched(false));
            for t in stations() {
                let (p, leave, _, _) = seam_at(&made, t);
                let along = direction(p.x).normalized().unwrap();
                let normal = Vec3::new(along.y, -along.x, 0.0);
                assert!(p.z.abs() < 1e-5 && leave.dot(normal).abs() < 1e-4, "{what}, {order:?}, {t}: {leave:?} at {p:?}, off the wall");
                assert!(leave.z > 0.95, "{what}, {order:?}, {t}: leaves along {leave:?}");
                let rise = seam_at(&before, t).1.z;
                assert!(if what == "even" { rise > 0.95 } else { rise.abs() < 1e-6 }, "{what}, {order:?}, {t}: a saved match rises by {rise}");
            }
            let same = made.record().faces[0].parameters() == before.record().faces[0].parameters();
            assert_eq!(same, what == "even", "{what}, {order:?}");
        }
    }
}

/// Where the sheet leans 20 over 30, its direction is about as near the flat top as the wall: from the
/// uneven edge's middle, near (13.6, 4.9), towards (15, 23, 31) the top holds 18.2 / 36 = 0.50 of it and
/// the wall 0.86, and more than half the best counts ([`supply_order`]). The two part company there, so
/// the match from an even edge is refused. From an uneven one it was built, from the top its chords lie
/// in: it still is, the same, and says so.
#[test]
fn a_match_between_a_wall_and_a_flat_top_still_builds_and_says_so() {
    let (sheet, pick) = leaning_sheet(20.0);
    let matched = |(inner, on, _): TopEdge, edge_middle: bool| {
        match_surface_with_warning(&sheet, &pick, &wall_under_a_flat_top(inner), &[on], Continuity::G1, true, true, edge_middle)
    };
    for edge_middle in [true, false] {
        let why = matched(EVEN_TOP, edge_middle).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(why.contains("the target's own surfaces part company at the picked edges"), "{why}");
    }
    let ((made, warning), (before, said)) = (matched(UNEVEN_TOP, true).unwrap(), matched(UNEVEN_TOP, false).unwrap());
    assert_eq!((warning.as_deref(), said), (Some(FROM_ONE_FACE), None));
    assert_eq!(made.record().faces[0].parameters(), before.record().faces[0].parameters());
    assert!(stations().into_iter().all(|t| seam_at(&made, t).1.z.abs() < 1e-6), "it leaves in the top");
}

/// The same as one of two sides: the uneven edge of wall and top, and a flat upright sheet that ends on
/// the line above the edge's start, in the wall's own tangent plane there, which the edge leaves along
/// (20, 20, 0). Both sides hold G1: under the sheet the match stands on the wall, square to the edge's
/// own normal and rising, and beside it it goes on in the plane x = y.
#[test]
fn one_of_several_sides_goes_on_from_the_wall_beside_a_flat_top() {
    let (sheet, pick) = leaning_sheet(10.0);
    let (inner, on, direction) = UNEVEN_TOP;
    let wall = wall_under_a_flat_top(inner);
    let corner = |k: f64, z: f64| Vec3::new(-10.0 * k, -10.0 * k, z);
    let upright = flat_on([corner(1.0, 0.0), corner(1.0, 30.0), corner(0.0, 0.0), corner(0.0, 30.0)]);
    let sides = [
        sides::SideTarget { target: &wall, pick: &[on], order: Continuity::G1 },
        sides::SideTarget { target: &upright, pick: &[Vec3::new(0.0, 0.0, 15.0)], order: Continuity::G1 },
    ];
    let (made, warning) = sides::match_sides_with_warning(&sheet, &pick, &sides).unwrap();
    assert_eq!(warning, None);
    let patch = Patch::of(made.record(), 0).unwrap();
    let side_by = |off: fn(Vec3) -> f64| {
        let far = |s: &Side| off(patch.at(*s, 0.5).unwrap());
        Side::ALL.into_iter().min_by(|a, b| far(a).total_cmp(&far(b))).unwrap()
    };
    let (under, beside) = (side_by(|p| p.z.abs()), side_by(|p| p.x.det_hypot(p.y)));
    // The sine of the 0.05 degrees within which a seam holds G1.
    let held = 8.8e-4;
    for t in stations() {
        let (p, leave, _, _) = patch.seam_shape(under, t).unwrap();
        let along = direction(p.x).normalized().unwrap();
        assert!(p.z.abs() < 1e-4 && leave.dot(Vec3::new(along.y, -along.x, 0.0)).abs() < held, "{t}: {leave:?} at {p:?}, off the wall");
        assert!(leave.z > 0.5, "{t}: leaves along {leave:?}");
        let (p, leave, _, _) = patch.seam_shape(beside, t).unwrap();
        assert!(p.x.det_hypot(p.y) < 1e-4 && (leave.x - leave.y).abs() / 2.0f64.sqrt() < held, "{t}: {leave:?} at {p:?}, off the sheet");
    }
}

/// A flat sheet on four corners, two along u first.
fn flat_on(corners: [Vec3; 4]) -> Body {
    let knots = || vec![0.0, 0.0, 1.0, 1.0];
    let surface = solidcraft_geom::bspline::NurbsSurface::new([1, 1], [knots(), knots()], &corners, &[1.0; 4]).unwrap();
    crate::surfaces::tensor_sheet(&surface).unwrap()
}

/// Where the sheet leans as near the top as the wall, one of two sides is built from the top and says
/// so, as it is alone; the other, held in place only by a sheet that goes straight on, needs nothing.
#[test]
fn one_of_several_sides_between_a_wall_and_a_flat_top_says_so() {
    let (sheet, pick) = leaning_sheet(20.0);
    let (inner, on, _) = UNEVEN_TOP;
    let wall = wall_under_a_flat_top(inner);
    let corner = |x: f64, k: f64| Vec3::new(x, 3.0 + 20.0 * k, 1.0 + 30.0 * k);
    let beyond = flat_on([corner(0.0, 1.0), corner(30.0, 1.0), corner(0.0, 2.0), corner(30.0, 2.0)]);
    let sides = [
        sides::SideTarget { target: &wall, pick: &[on], order: Continuity::G1 },
        sides::SideTarget { target: &beyond, pick: &[corner(15.0, 1.0)], order: Continuity::G0 },
    ];
    let (_, warning) = sides::match_sides_with_warning(&sheet, &pick, &sides).unwrap();
    assert_eq!(warning, Some(format!("side 1: {FROM_ONE_FACE}")));
}

/// The closed uniform cubic spline of seven control points, as its seven Bézier pieces from piece
/// `start` on: a loop with no symmetry, so its halves differ in length wherever it starts.
fn uneven_loop(start: usize) -> Vec<Seg2> {
    let q = [(20.0, 0.0), (12.0, 14.0), (-3.0, 12.0), (-14.0, 6.0), (-16.0, -5.0), (-4.0, -13.0), (10.0, -9.0)];
    let mix = |i: usize, w: [f64; 3]| {
        let at = |k: usize| q[(i + k) % 7];
        let sum = |of: fn((f64, f64)) -> f64| (0..3).map(|k| w[k] * of(at(k))).sum::<f64>() / 6.0;
        Vec2::new(sum(|p| p.0), sum(|p| p.1))
    };
    (start..start + 7)
        .map(|i| Seg2::Cubic {
            p0: mix(i, [1.0, 4.0, 1.0]),
            p1: mix(i, [0.0, 4.0, 2.0]),
            p2: mix(i, [0.0, 2.0, 4.0]),
            p3: mix(i + 1, [1.0, 4.0, 1.0]),
        })
        .collect()
}

/// A tube over z in [1, 31] matched to the closed rim of a solid of its own section under z = 0 stands
/// straight on it, wherever the two start: the kept side is right above the rim, so the seam leaves
/// along z, and the wall is 31 high where the tube is 30. Read on the rim's chords, which lie in the
/// flat end, the wall was not found, and the match left flat from that end.
#[test]
fn a_tube_stands_on_an_uneven_closed_rim_wherever_it_starts() {
    let region = Region2 { outer: Loop2 { segs: uneven_loop(0) }, holes: vec![] };
    let solid = crate::extrude_whole_sides(&Plane::XY, &[region], -20.0, 0.0, &|_, _| true).unwrap().pop().unwrap();
    assert_eq!(solid.face_count(), 3, "one wall between two flat ends");
    let Seg2::Cubic { p0, .. } = uneven_loop(2)[0] else { panic!("a cubic") };
    let (rim, on) = (Vec3::new(p0.x, p0.y, 0.0), Vec3::new(p0.x, p0.y, 16.0));
    for start in [1, 3, 5] {
        let tube = crate::extrude_sheet_whole_curves(&Plane::XY, &[uneven_loop(start)], 1.0, 31.0, &|_, _| true).unwrap();
        let matched = |edge_middle: bool| {
            let made = match_surface_with_warning(&tube, &[on], &solid, &[rim], Continuity::G1, true, true, edge_middle);
            made.unwrap_or_else(|e| panic!("start {start}, {edge_middle}: {e}"))
        };
        let (made, warning) = matched(true);
        assert_eq!(warning, None, "start {start}");
        for t in stations() {
            let (p, leave, _, _) = seam_at(&made, t);
            assert!(p.z.abs() < 1e-5 && leave.z > 0.9999, "start {start}, {t}: leaves {p:?} along {leave:?}");
        }
        let (area, expected) = (the_area(&made), the_area(&tube) * 31.0 / 30.0);
        assert!((area - expected).abs() < 1e-3 * expected, "start {start}: {area} mm², not {expected}");
        // A match saved before, which went on from the flat end, still does.
        let (before, _) = matched(false);
        assert!(stations().into_iter().all(|t| seam_at(&before, t).1.z.abs() < 1e-6), "start {start}: a saved match stays flat at the rim");
    }
}
