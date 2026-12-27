//! [`super::offset_surface_varying`] (tangency-labs/solidcraft#34045). A flat face whose distance
//! changes by `m` per unit along it goes to a plane tilted by it, its area `√(1 + m²)` times the
//! face's: each value is worked out from that in its test's doc comment.

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use super::{offset_surface_each, offset_surface_varying};
use crate::body::Body;
use crate::history::{Change, FaceOrigin};
use crate::{FaceDistance, KernelError, OffsetCorners, cylinder, measure};

const BOTH: [OffsetCorners; 2] = [OffsetCorners::Extended, OffsetCorners::Apart];

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The chain of lines through `points` in the xy plane, 40 along z, a face for each line: its
/// normal is the line's direction crossed with z, so −Y for a line along +X. With the face of each
/// line, by place: the body's own order of them is not the lines'.
fn walls(points: &[(f64, f64)]) -> (Body, Vec<usize>) {
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
    let line = |w: &[(f64, f64)]| Seg2::Line { a: Vec2::new(w[0].0, w[0].1), b: Vec2::new(w[1].0, w[1].1) };
    let sheet = crate::surfaces::extrude_sheet(&plane, &[points.windows(2).map(line).collect()], 0.0, 40.0).unwrap();
    assert_eq!(sheet.face_count(), points.len() - 1, "a face for each line");
    let middle = |w: &[(f64, f64)]| v(0.5 * (w[0].0 + w[1].0), 0.5 * (w[0].1 + w[1].1), 20.0);
    let faces = points.windows(2).map(|w| crate::surfaces::nearest_face(&sheet, middle(w)).unwrap()).collect();
    (sheet, faces)
}

/// From `a` at x = `xa` to `b` at x = `xb`.
fn along_x(xa: f64, a: f64, xb: f64, b: f64) -> FaceDistance {
    FaceDistance::Varying { from: v(xa, 0.0, 0.0), from_distance: a, to: v(xb, 0.0, 0.0), to_distance: b }
}

fn area(b: &Body) -> f64 {
    measure(b).unwrap().area
}

fn near(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-9 * want.abs().max(1.0), "{got}, not {want}");
}

/// `b` is one sheet of `faces` faces and `edges` edges, each face the offset of its own source.
fn one_sheet(b: &Body, faces: usize, edges: usize) {
    assert_eq!((b.is_surface(), b.face_count(), b.edge_count(), b.shell_count()), (true, faces, edges, 1));
    let mut from: Vec<usize> = b
        .history()
        .expect("a history")
        .faces
        .iter()
        .map(|f| match f.origins.as_slice() {
            [FaceOrigin::Offset { operand: 0, face }] if f.change == Change::Generated => *face,
            other => panic!("a face from {other:?}"),
        })
        .collect();
    from.sort_unstable();
    assert_eq!(from, (0..faces).collect::<Vec<_>>());
}

fn refusal(b: &Body, faces: &[usize], distances: &[FaceDistance]) -> String {
    match offset_surface_varying(b, faces, distances, 0.01, OffsetCorners::Extended) {
        Err(KernelError::Invalid(why)) => why,
        other => panic!("not refused: {:?}", other.map(|(b, _)| b.face_count())),
    }
}

/// The issue's example: a flat sheet of three faces, x from 0 to 40, 80 and 120, moved by 3, by
/// 3 falling to 1.5, and by 1.5. The distances agree at x = 40 and at x = 80, so it stays one
/// sheet: 3 faces, 3·4 − 2 = 10 edges, from y = −3 to y = −1.5, its area
/// 40·(40 + √(40² + 1.5²) + 40). The same whichever way sharp corners are to go: there are none.
#[test]
fn a_distance_that_falls_between_two_constant_ones_keeps_one_sheet() {
    let (sheet, faces) = walls(&[(0.0, 0.0), (40.0, 0.0), (80.0, 0.0), (120.0, 0.0)]);
    let distances = [FaceDistance::Constant(3.0), along_x(40.0, 3.0, 80.0, 1.5), FaceDistance::Constant(1.5)];
    for corners in BOTH {
        let (out, kept_apart) = offset_surface_varying(&sheet, &faces, &distances, 0.01, corners).unwrap();
        assert!(kept_apart.is_empty(), "{kept_apart:?}");
        one_sheet(&out, 3, 10);
        near(area(&out), 40.0 * (80.0 + (40.0f64 * 40.0 + 1.5 * 1.5).sqrt()));
        let bb = measure(&out).unwrap().bbox;
        near(bb.min.y, -3.0);
        near(bb.max.y, -1.5);
    }
}

/// One distance over three faces on one plane, 1 at x = 0 rising to 4 at x = 120: their images
/// lie on one plane, 40·√(120² + 3²), still three faces of one sheet. Turned by 30° about Z and
/// moved 1000 off, with its places, the same.
#[test]
fn one_varying_distance_over_a_flat_sheet_is_one_slanted_sheet() {
    let (sheet, faces) = walls(&[(0.0, 0.0), (40.0, 0.0), (80.0, 0.0), (120.0, 0.0)]);
    let want = 40.0 * (120.0f64 * 120.0 + 9.0).sqrt();
    let (out, _) = offset_surface_varying(&sheet, &faces, &[along_x(0.0, 1.0, 120.0, 4.0); 3], 0.01, OffsetCorners::Extended).unwrap();
    one_sheet(&out, 3, 10);
    near(area(&out), want);
    let (sin, cos) = (0.5, 0.75f64.sqrt());
    let m = [[cos, sin, 0.0, 0.0], [-sin, cos, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [1000.0, -1000.0, 1000.0, 1.0]];
    let moved = crate::transform_matrix(&sheet, m).unwrap();
    let along = FaceDistance::Varying {
        from: v(1000.0, -1000.0, 1000.0),
        from_distance: 1.0,
        to: v(1000.0 + 120.0 * cos, -1000.0 + 120.0 * sin, 1000.0),
        to_distance: 4.0,
    };
    let (out, _) = offset_surface_varying(&moved, &faces, &[along; 3], 0.01, OffsetCorners::Extended).unwrap();
    one_sheet(&out, 3, 10);
    near(area(&out), want);
}

/// A distance that is the same everywhere on its face is that distance: at equal sizes, and
/// where the line through the places is square to the face (1 at y = 0, where the face is, and 3
/// at y = −10), the record is the one [`offset_surface_each`] makes.
#[test]
fn a_distance_the_same_everywhere_is_todays_offset() {
    let (sheet, faces) = walls(&[(0.0, 0.0), (40.0, 0.0), (40.0, 30.0)]);
    let across = FaceDistance::Varying { from: v(5.0, 0.0, 5.0), from_distance: 1.0, to: v(5.0, -10.0, 5.0), to_distance: 3.0 };
    for corners in BOTH {
        let (today, _) = offset_surface_each(&sheet, &faces, &[1.0, 2.0], 0.01, corners).unwrap();
        for first in [FaceDistance::Constant(1.0), along_x(0.0, 1.0, 40.0, 1.0), across] {
            let (out, _) = offset_surface_varying(&sheet, &faces, &[first, FaceDistance::Constant(2.0)], 0.01, corners).unwrap();
            assert_eq!(out.record(), today.record(), "{first:?}");
        }
    }
}

/// The distance may pass through zero on a face: −1 at x = 0 to 1 at x = 40 puts it from y = 1 to
/// y = −1, through the face, 40·√(40² + 2²).
#[test]
fn a_distance_may_change_sides_across_a_face() {
    let (sheet, faces) = walls(&[(0.0, 0.0), (40.0, 0.0)]);
    let (out, _) = offset_surface_varying(&sheet, &faces, &[along_x(0.0, -1.0, 40.0, 1.0)], 0.01, OffsetCorners::Extended).unwrap();
    one_sheet(&out, 1, 4);
    near(area(&out), 40.0 * 1604.0f64.sqrt());
    let bb = measure(&out).unwrap().bbox;
    near(bb.min.y, -1.0);
    near(bb.max.y, 1.0);
}

/// A curved rim stays exact: a cylinder's flat end (radius 10) moved by 1 at x = −10 to 3 at
/// x = 10 is an ellipse of half axes 10 and 10·√1.01, 100π·√1.01, from z = 21 to z = 23.
#[test]
fn a_round_face_becomes_an_ellipse() {
    let c = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let end = crate::surfaces::nearest_face(&c, v(0.0, 0.0, 20.0)).unwrap();
    let (out, _) = offset_surface_varying(&c, &[end], &[along_x(-10.0, 1.0, 10.0, 3.0)], 0.01, OffsetCorners::Extended).unwrap();
    near(area(&out), 100.0 * std::f64::consts::PI * 1.01f64.sqrt());
    let bb = measure(&out).unwrap().bbox;
    assert!((bb.min.z - 21.0).abs() < 1e-6 && (bb.max.z - 23.0).abs() < 1e-6, "{bb:?}");
}

/// A flat face that runs smoothly into a round keeps its edge with it where the distances agree:
/// 4 at x = −20 to 2 at x = 0 beside a quarter round of radius 10 moved in by 2, to radius 8:
/// 2 faces, 7 edges, 40·√(20² + 2²) + 40·(π/2)·8.
#[test]
fn a_varying_distance_meets_a_round_at_its_own() {
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
    let segs = vec![
        Seg2::Line { a: Vec2::new(-20.0, 0.0), b: Vec2::new(0.0, 0.0) },
        Seg2::Arc { center: Vec2::new(0.0, -10.0), radius: 10.0, start: std::f64::consts::FRAC_PI_2, sweep: -std::f64::consts::FRAC_PI_2 },
    ];
    let sheet = crate::surfaces::extrude_sheet(&plane, &[segs], 0.0, 40.0).unwrap();
    let faces = [v(-10.0, 0.0, 20.0), v(7.0, -3.0, 20.0)].map(|p| crate::surfaces::nearest_face(&sheet, p).unwrap());
    let distances = [along_x(-20.0, 4.0, 0.0, 2.0), FaceDistance::Constant(2.0)];
    let (out, _) = offset_surface_varying(&sheet, &faces, &distances, 0.01, OffsetCorners::Extended).unwrap();
    one_sheet(&out, 2, 7);
    let want = 40.0 * 404.0f64.sqrt() + 160.0 * std::f64::consts::PI;
    assert!((area(&out) - want).abs() < 1e-3 * want, "{}, not {want}", area(&out)); // (a curved face is measured on a mesh)
}

/// Neighbours on one plane whose distances differ along their edge never meet: 3 against 2 falling
/// to 1 is refused, 1 mm apart; asked apart they build as two sheets of 40² and 40·√(40² + 1²).
#[test]
fn neighbours_whose_distances_differ_along_their_edge_are_refused_or_apart() {
    let (sheet, faces) = walls(&[(0.0, 0.0), (40.0, 0.0), (80.0, 0.0)]);
    let distances = [FaceDistance::Constant(3.0), along_x(40.0, 2.0, 80.0, 1.0)];
    let why = refusal(&sheet, &faces, &distances);
    assert!(why.contains("faces 0 and 1 meet smoothly") && why.contains("by 1 mm or more"), "{why}");
    let (out, _) = offset_surface_varying(&sheet, &faces, &distances, 0.01, OffsetCorners::Apart).unwrap();
    assert_eq!((out.face_count(), out.edge_count()), (2, 8));
    near(area(&out), 40.0 * (40.0 + 1601.0f64.sqrt()));
}

/// A square corner beside a varying distance is not extended yet: refused with sharp corners
/// kept, built with the faces apart (50·40 and 40·√(80² + 2²)). Where neither face moves along the
/// corner itself, it is still their edge and they stay one sheet: 7 edges, 50·40 and
/// 40·√(80² + 4²).
#[test]
fn a_sharp_corner_is_refused_unless_it_stays_put() {
    let (l, faces) = walls(&[(0.0, 50.0), (0.0, 0.0), (80.0, 0.0)]);
    let distances = [FaceDistance::Constant(1.0), along_x(0.0, 1.0, 80.0, 3.0)];
    let why = refusal(&l, &faces, &distances);
    assert!(why.starts_with("not supported yet: faces 0 and 1 turn"), "{why}");
    let (out, _) = offset_surface_varying(&l, &faces, &distances, 0.01, OffsetCorners::Apart).unwrap();
    assert_eq!((out.face_count(), out.edge_count()), (2, 8));
    near(area(&out), 2000.0 + 40.0 * 6404.0f64.sqrt());
    let still = [FaceDistance::Constant(0.0), along_x(0.0, 0.0, 80.0, 4.0)];
    let (out, _) = offset_surface_varying(&l, &faces, &still, 0.01, OffsetCorners::Extended).unwrap();
    one_sheet(&out, 2, 7);
    near(area(&out), 2000.0 + 40.0 * 6416.0f64.sqrt());
}

/// Faces that share no edge with a varying one move as without it: two separate corners, one of
/// constant distances, joined across its corner as [`offset_surface_each`] joins it (−1 at both
/// legs shortens each by 1: 40·(49 + 79)), and a flat face 200 below at 1 to 3 over its 80.
#[test]
fn faces_apart_from_a_varying_one_keep_their_corners() {
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
    let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let chains = [vec![line([0.0, 50.0], [0.0, 0.0]), line([0.0, 0.0], [80.0, 0.0])], vec![line([0.0, -200.0], [80.0, -200.0])]];
    let body = crate::surfaces::extrude_sheet(&plane, &chains, 0.0, 40.0).unwrap();
    let at = |p: Vec3| crate::surfaces::nearest_face(&body, p).unwrap();
    let faces = [at(v(0.0, 25.0, 20.0)), at(v(40.0, 0.0, 20.0)), at(v(40.0, -200.0, 20.0))];
    let distances = [FaceDistance::Constant(-1.0), FaceDistance::Constant(-1.0), along_x(0.0, 1.0, 80.0, 3.0)];
    let (out, kept_apart) = offset_surface_varying(&body, &faces, &distances, 0.01, OffsetCorners::Extended).unwrap();
    assert!(kept_apart.is_empty(), "{kept_apart:?}");
    assert_eq!((out.face_count(), out.edge_count(), out.shell_count()), (3, 7 + 4, 2));
    near(area(&out), 40.0 * (49.0 + 79.0) + 40.0 * 6404.0f64.sqrt());
}

/// What it does not take, by name: a curved face that varies (the cylinder's side, −10 to 10 along
/// x), two places that are one, a face given two distances, and a distance that is not a number.
#[test]
fn what_a_varying_distance_does_not_take() {
    let c = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let d = 10.0 / 2f64.sqrt();
    let side = crate::surfaces::nearest_face(&c, v(d, d, 10.0)).unwrap();
    let why = refusal(&c, &[side], &[along_x(-10.0, 1.0, 10.0, 3.0)]);
    assert!(why.starts_with("not supported yet: a distance that varies across a curved face"), "{why}");
    let (sheet, _) = walls(&[(0.0, 0.0), (40.0, 0.0)]);
    assert!(refusal(&sheet, &[0], &[along_x(5.0, 1.0, 5.0, 3.0)]).contains("two different points"));
    let twice = refusal(&sheet, &[0, 0], &[along_x(0.0, 1.0, 40.0, 3.0), FaceDistance::Constant(1.0)]);
    assert!(twice.contains("at 1 mm to 3 mm and at 1 mm"), "{twice}");
    assert!(refusal(&sheet, &[0], &[along_x(0.0, 1.0, 40.0, f64::NAN)]).contains("must be finite"));
    // Equal sizes on the curved side are one distance: radius 12, not a refusal.
    let (out, _) = offset_surface_varying(&c, &[side], &[along_x(-10.0, 2.0, 10.0, 2.0)], 0.01, OffsetCorners::Extended).unwrap();
    let want = 2.0 * std::f64::consts::PI * 12.0 * 20.0;
    assert!((area(&out) - want).abs() < 1e-3 * want);
}

/// Two flat faces on one plane, x from -20 to 20 and y from 0 to 40, sharing a wavy edge: one
/// Bézier of degree 5, y = 40t and x = 1024·t(t − 1/4)(t − 1/2)(t − 3/4)(t − 1), which is 0 at the
/// ends and the quarters and reaches 3.63 to both sides between them. With s = 4t, x is
/// s⁵ − 10s⁴ + 35s³ − 50s² + 24s, whose Bernstein coefficients are 0, 19.2, −41.6, 41.6, −19.2, 0.
/// It is odd about t = 1/2, so each face is 20 · 40 = 800. With the left face and the right one.
fn wavy_pair() -> (Body, [usize; 2]) {
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
    let wave = |up: bool| {
        let mut p = [Vec2::new(0.0, 0.0); solidcore_record::MAX_BEZIER_CTRL];
        for (i, x) in [0.0, 19.2, -41.6, 41.6, -19.2, 0.0].into_iter().enumerate() {
            p[if up { i } else { 5 - i }] = Vec2::new(x, 8.0 * i as f64);
        }
        Seg2::Bezier { n: 5, p }
    };
    let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let half = |segs: Vec<Seg2>| {
        let region = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
        let sheet = crate::surfaces::patch_region(&plane, &region).unwrap();
        near_mesh(area(&sheet), 800.0);
        sheet
    };
    let left = half(vec![line([-20.0, 0.0], [0.0, 0.0]), wave(true), line([0.0, 40.0], [-20.0, 40.0]), line([-20.0, 40.0], [-20.0, 0.0])]);
    let right = half(vec![line([0.0, 0.0], [20.0, 0.0]), line([20.0, 0.0], [20.0, 40.0]), line([20.0, 40.0], [0.0, 40.0]), wave(false)]);
    let sheet = crate::surfaces::stitch(&[&left, &right], 1e-3).unwrap();
    assert_eq!((sheet.face_count(), sheet.edge_count(), sheet.shell_count()), (2, 7, 1));
    let faces = [-15.0, 15.0].map(|x| crate::surfaces::nearest_face(&sheet, v(x, 20.0, 0.0)).unwrap());
    (sheet, faces)
}

/// `got` for `want` where a face with a curved rim may be measured on a mesh.
fn near_mesh(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-3 * want, "{got}, not {want}");
}

/// Distances that agree at an edge's ends and quarters but not between them do not meet along it:
/// on [`wavy_pair`] the left face by 2 and the right by 2 at x = 0 rising by 0.1 per mm are 0.36
/// apart at the wave's crests, where the stitch's tolerance is 0.01. Refused, saying no size it
/// did not find; apart, two sheets of 800 and 800·√1.01. One distance over both keeps the wavy
/// edge theirs: 2 faces, 7 edges, 1600·√1.01.
#[test]
fn a_wavy_edge_is_not_joined_where_its_distances_agree_only_here_and_there() {
    let (sheet, [left, right]) = wavy_pair();
    let rising = along_x(0.0, 2.0, 10.0, 3.0);
    let distances = [FaceDistance::Constant(2.0), rising];
    let why = refusal(&sheet, &[left, right], &distances);
    assert!(why.contains("meet smoothly") && why.contains("differ along the edge they share") && !why.contains(" 0 mm"), "{why}");
    let (out, _) = offset_surface_varying(&sheet, &[left, right], &distances, 0.01, OffsetCorners::Apart).unwrap();
    assert_eq!((out.face_count(), out.edge_count(), out.shell_count()), (2, 8, 2));
    near_mesh(area(&out), 800.0 + 800.0 * 1.01f64.sqrt());
    let (out, _) = offset_surface_varying(&sheet, &[left, right], &[rising; 2], 0.01, OffsetCorners::Extended).unwrap();
    one_sheet(&out, 2, 7);
    near_mesh(area(&out), 1600.0 * 1.01f64.sqrt());
}

/// However fast the distance changes, a flat face only leans: 0 at x = 0 to 4000 at x = 40, its
/// area 40·√(40² + 4000²), beside one that stays (0) and one moved by 4000, still one sheet.
#[test]
fn a_distance_that_changes_fast_only_leans_the_face() {
    let (sheet, faces) = walls(&[(-40.0, 0.0), (0.0, 0.0), (40.0, 0.0), (80.0, 0.0)]);
    let distances = [FaceDistance::Constant(0.0), along_x(0.0, 0.0, 40.0, 4000.0), FaceDistance::Constant(4000.0)];
    let (out, _) = offset_surface_varying(&sheet, &faces, &distances, 0.01, OffsetCorners::Extended).unwrap();
    one_sheet(&out, 3, 10);
    near(area(&out), 40.0 * (80.0 + (1600.0f64 + 1.6e7).sqrt()));
    near(measure(&out).unwrap().bbox.min.y, -4000.0);
}

/// The issue's example a hundred times smaller and larger, its places and distances with it: the
/// same sheet, its area by the square of the scale.
#[test]
fn a_varying_distance_scales_with_the_sheet() {
    let (sheet, faces) = walls(&[(0.0, 0.0), (40.0, 0.0), (80.0, 0.0), (120.0, 0.0)]);
    for s in [0.01, 100.0] {
        let m = [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let scaled = crate::transform_matrix(&sheet, m).unwrap();
        let distances = [FaceDistance::Constant(3.0 * s), along_x(40.0 * s, 3.0 * s, 80.0 * s, 1.5 * s), FaceDistance::Constant(1.5 * s)];
        let (out, _) = offset_surface_varying(&scaled, &faces, &distances, 0.01 * s, OffsetCorners::Extended).unwrap();
        one_sheet(&out, 3, 10);
        near(area(&out) / (s * s), 40.0 * (80.0 + (40.0f64 * 40.0 + 1.5 * 1.5).sqrt()));
    }
}

/// A biquadratic patch over x and y from 0 to 40 at z = x/2, its middle control point `bow` above.
fn patch(bow: f64) -> Body {
    let places = [0.0, 20.0, 40.0];
    let net: Vec<Vec3> = places.iter().flat_map(|y| places.map(|x| v(x, *y, 0.5 * x + if x == 20.0 && *y == 20.0 { bow } else { 0.0 }))).collect();
    let knots = [vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
    crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([2, 2], knots, &net, &[1.0; 9]).unwrap()).unwrap()
}

/// A spline whose net is on one plane is that plane: [`patch`], √2000 long up
/// its slope, moved by 1 at x = 0 to 3 at x = 40 is 40·√(2000 + 2²). Its middle point 1e-8 mm
/// up, the kernel still finds it flat within the face's tolerance, but its normals turn, which a
/// distance of 900000 mm would show: refused by name. One distance offsets it as before.
#[test]
fn a_face_flat_only_within_its_tolerance_does_not_vary() {
    let (out, _) = offset_surface_varying(&patch(0.0), &[0], &[along_x(0.0, 1.0, 40.0, 3.0)], 0.01, OffsetCorners::Extended).unwrap();
    let want = 40.0 * 2004.0f64.sqrt();
    assert!((area(&out) - want).abs() < 1e-6 * want, "{}", area(&out));
    let bowed = patch(1e-8);
    assert!(bowed.planar_face(0).is_some(), "flat to the kernel");
    let why = refusal(&bowed, &[0], &[along_x(0.0, 1e5, 40.0, 9e5)]);
    assert!(why.contains("flat only to within its tolerance"), "{why}");
    let (out, _) = offset_surface_varying(&bowed, &[0], &[FaceDistance::Constant(1.0)], 0.01, OffsetCorners::Extended).unwrap();
    assert!((area(&out) - 40.0 * 2000.0f64.sqrt()).abs() < 1e-3, "{}", area(&out));
}

/// A face given one distance twice, from other places of its line, is given one: 1 at x = 0 to 3 at
/// x = 16 is 1 + x/8, as is 3 at x = 16 to 1 at x = 0. Over 40 it rises by 5: 40·√(40² + 5²).
#[test]
fn a_face_given_one_varying_distance_from_two_pairs_of_places_takes_it() {
    let (sheet, _) = walls(&[(0.0, 0.0), (40.0, 0.0)]);
    let twice = [along_x(0.0, 1.0, 16.0, 3.0), along_x(16.0, 3.0, 0.0, 1.0)];
    let (out, _) = offset_surface_varying(&sheet, &[0, 0], &twice, 0.01, OffsetCorners::Extended).unwrap();
    near(area(&out), 40.0 * 1625.0f64.sqrt());
}
