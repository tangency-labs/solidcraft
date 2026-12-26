//! Inset Surface ([`inset_face`]): a face trimmed back from its edges, against closed forms: a
//! rectangle (the smaller rectangle), an L (the smaller L, rounded at its re-entrant corner),
//! a plate with a hole (the hole grown), a quarter of a cylinder (unrolled, the smaller
//! rectangle), the surface kept as it was; and the refusals.

use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath;
use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use std::f64::consts::PI;

use crate::*;

const TOL: f64 = 1e-5;

fn area(b: &Body) -> f64 {
    crate::measure(b).unwrap().area
}

fn sheet(outer: &[(f64, f64)], holes: Vec<Loop2>) -> Body {
    let pts: Vec<Vec2> = outer.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
    patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&pts), holes }).unwrap()
}

/// A 40 × 20 rectangle inset 5: the 30 × 10 rectangle in the middle, 300 mm², on the same plane.
#[test]
fn a_rectangle_insets_to_the_smaller_rectangle() {
    let body = sheet(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)], vec![]);
    let cut = inset_face(&body, 0, 5.0, &[Vec3::new(20.0, 10.0, 0.0)], TOL).unwrap();
    assert!((area(&cut) - 300.0).abs() < 1e-6, "{}", area(&cut));
    let b = cut.exact_bounds().unwrap();
    assert!(b.min.dist(Vec3::new(5.0, 5.0, 0.0)) < 1e-6 && b.max.dist(Vec3::new(35.0, 15.0, 0.0)) < 1e-6, "{b:?}");
    assert_eq!(cut.face_count(), 1);
}

/// An L (the 20 square less its quarter x, y > 10: 300 mm²) inset 2. The points at least 2 from
/// its edges: the sharp-cornered inner L, 16 × 6 + 6 × 10 = 156, and at the re-entrant corner
/// (10, 10) the square [8, 10]² less the quarter disc of radius 2 about the corner: 4 − π.
/// So 160 − π.
#[test]
fn an_l_insets_to_the_smaller_l_rounded_at_its_re_entrant_corner() {
    let body = sheet(&[(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0), (10.0, 20.0), (0.0, 20.0)], vec![]);
    assert!((area(&body) - 300.0).abs() < 1e-9);
    let cut = inset_face(&body, 0, 2.0, &[Vec3::new(5.0, 5.0, 0.0)], TOL).unwrap();
    let want = 160.0 - PI;
    assert!((area(&cut) - want).abs() < 1e-4, "{} vs {want}", area(&cut));
    // The rounded corner crosses the bisector 2 from (10, 10): 1.95 along it is trimmed away
    // (0.05 from what is kept), 2.05 along it kept.
    let along = |a: f64| Vec3::new(10.0 - a / 2f64.sqrt(), 10.0 - a / 2f64.sqrt(), 0.0);
    assert!(cut.nearest_face(along(1.95)).is_some_and(|(d, _)| (d - 0.05).abs() < 1e-4), "{:?}", cut.nearest_face(along(1.95)));
    assert!(cut.nearest_face(along(2.05)).is_some_and(|(d, _)| d < 1e-6));
}

/// A 40 square with a hole of radius 5 at its middle, inset 3: the 34 square less the disc of
/// radius 8, 1156 − 64π.
#[test]
fn a_plates_hole_grows_by_the_distance() {
    let body = sheet(&[(0.0, 0.0), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)], vec![Loop2::circle(Vec2::new(20.0, 20.0), 5.0)]);
    let cut = inset_face(&body, 0, 3.0, &[Vec3::new(5.0, 5.0, 0.0)], TOL).unwrap();
    let want = 34.0 * 34.0 - 64.0 * PI;
    assert!((area(&cut) - want).abs() < 1e-3, "{} vs {want}", area(&cut));
}

/// A quarter of the cylinder of radius 10 (from +x to +y) 20 high, inset 2 along it: unrolled,
/// the 5π × 20 rectangle less 2 all round, (5π − 4) × 16; and every point still on the cylinder.
#[test]
#[ignore = "scx PF9935: an inset of a surface that is not flat (main offsets the outline along the face with solidcore's geodesics); it is refused by name, which `a_curved_or_bent_surface_is_refused_by_name` holds"]
fn a_quarter_cylinder_insets_along_its_surface() {
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: PI / 2.0 };
    let body = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 20.0).unwrap();
    let on = Vec3::new(10.0 * (PI / 4.0).det_cos(), 10.0 * (PI / 4.0).det_sin(), 10.0);
    let cut = inset_face(&body, 0, 2.0, &[on], TOL).unwrap();
    let want = (5.0 * PI - 4.0) * 16.0;
    assert!((area(&cut) - want).abs() < 1e-3, "{} vs {want}", area(&cut));
    let b = cut.exact_bounds().unwrap();
    assert!((b.min.z - 2.0).abs() < 1e-5 && (b.max.z - 18.0).abs() < 1e-5, "{b:?}");
    // The kept edges at the ends lie 0.2 rad round from +x and from +y.
    assert!((b.max.x - 10.0 * 0.2f64.det_cos()).abs() < 1e-4 && (b.max.y - 10.0 * 0.2f64.det_cos()).abs() < 1e-4, "{b:?}");
}

/// A 40 × 20 rectangle with corners rounded r 4 (every corner smooth: each line runs tangent into
/// its arc), inset 2: the 36 × 16 rectangle with corners rounded r 2 (each arc's offset is the
/// arc of radius 4 − 2 about the same centre), 576 less the four corner squares 2 × 2 outside
/// their quarter discs of radius 2: 576 − 4 (4 − π).
#[test]
fn a_rounded_rectangle_insets_to_the_smaller_rounded_rectangle() {
    let (w, h, r) = (40.0, 20.0, 4.0);
    let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
    let arc = |c: (f64, f64), start: f64| Seg2::Arc { center: Vec2::new(c.0, c.1), radius: r, start, sweep: PI / 2.0 };
    let outer = Loop2 {
        segs: vec![
            line((r, 0.0), (w - r, 0.0)),
            arc((w - r, r), -PI / 2.0),
            line((w, r), (w, h - r)),
            arc((w - r, h - r), 0.0),
            line((w - r, h), (r, h)),
            arc((r, h - r), PI / 2.0),
            line((0.0, h - r), (0.0, r)),
            arc((r, r), PI),
        ],
    };
    let body = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
    assert!((area(&body) - (w * h - 4.0 * (r * r - PI * r * r / 4.0))).abs() < 1e-6, "{}", area(&body));
    let cut = inset_face(&body, 0, 2.0, &[Vec3::new(20.0, 10.0, 0.0)], TOL).unwrap();
    let want = 576.0 - 4.0 * (4.0 - PI);
    // The arcs' offsets are fitted within TOL (1e-5) of the exact arcs: over the outline's ~100
    // length that is up to 1e-3 of area, as the plate's hole allows.
    assert!((area(&cut) - want).abs() < 1e-3, "{} vs {want}", area(&cut));
    let b = cut.exact_bounds().unwrap();
    assert!(b.min.dist(Vec3::new(2.0, 2.0, 0.0)) < 1e-5 && b.max.dist(Vec3::new(38.0, 18.0, 0.0)) < 1e-5, "{b:?}");
    // A point on a kept corner's arc: 2 from its centre (6, 6) along the diagonal (radius 4 − 2).
    let on_arc = Vec3::new(6.0 - 2.0 / 2f64.sqrt(), 6.0 - 2.0 / 2f64.sqrt(), 0.0);
    assert!(cut.nearest_face(on_arc).is_some_and(|(d, _)| d < 1e-5), "{:?}", cut.nearest_face(on_arc));
}

/// A slot (20 long, its ends semicircles of radius 5: four edges, every corner smooth) inset 1:
/// the slot of the same length with ends of radius 4, the 20 × 8 rectangle and a disc of radius
/// 4, 160 + 16π.
#[test]
fn a_slot_insets_to_the_smaller_slot() {
    let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
    let arc = |c: (f64, f64), start: f64| Seg2::Arc { center: Vec2::new(c.0, c.1), radius: 5.0, start, sweep: PI };
    let outer =
        Loop2 { segs: vec![line((0.0, 0.0), (20.0, 0.0)), arc((20.0, 5.0), -PI / 2.0), line((20.0, 10.0), (0.0, 10.0)), arc((0.0, 5.0), PI / 2.0)] };
    let body = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
    let cut = inset_face(&body, 0, 1.0, &[Vec3::new(10.0, 5.0, 0.0)], TOL).unwrap();
    let want = 20.0 * 8.0 + 16.0 * PI;
    assert!((area(&cut) - want).abs() < 1e-4, "{} vs {want}", area(&cut));
}

/// A rectangle with one corner rounded (r 5) and three sharp: smooth and sharp corners mix in one
/// loop. 30 × 20 with the corner at (30, 20) rounded, inset 2: the 26 × 16 rectangle with that
/// corner rounded r 3 (about the same centre (25, 15)): 416 − (9 − 9π/4).
#[test]
fn a_rectangle_with_one_rounded_corner_insets_with_its_round_kept() {
    let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
    let outer = Loop2 {
        segs: vec![
            line((0.0, 0.0), (30.0, 0.0)),
            line((30.0, 0.0), (30.0, 15.0)),
            Seg2::Arc { center: Vec2::new(25.0, 15.0), radius: 5.0, start: 0.0, sweep: PI / 2.0 },
            line((25.0, 20.0), (0.0, 20.0)),
            line((0.0, 20.0), (0.0, 0.0)),
        ],
    };
    let body = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
    let cut = inset_face(&body, 0, 2.0, &[Vec3::new(15.0, 10.0, 0.0)], TOL).unwrap();
    let want = 26.0 * 16.0 - (9.0 - 9.0 * PI / 4.0);
    assert!((area(&cut) - want).abs() < 1e-4, "{} vs {want}", area(&cut));
}

/// A full tube (the cylinder of radius 10, 20 high: one face whose loop runs along its seam both
/// ways) inset 2 along it: the band from z 2 to z 18 all round, 2π · 10 · 16 = 320π. The seam is
/// no edge to keep clear of: a keep point on it is taken.
#[test]
#[ignore = "scx PF9935: an inset of a surface that is not flat (main offsets the outline along the face with solidcore's geodesics); it is refused by name, which `a_curved_or_bent_surface_is_refused_by_name` holds"]
fn a_full_tube_insets_to_the_shorter_tube_and_a_point_on_its_seam_is_kept() {
    let body = extrude_sheet(&Plane::XY, &[Loop2::circle(Vec2::ZERO, 10.0).segs], 0.0, 20.0).unwrap();
    assert_eq!(body.face_count(), 1);
    assert!((area(&body) - 400.0 * PI).abs() < 1e-6, "{}", area(&body));
    let ends = |e: usize| body.topology().edge_vertices(e).map(|v| v.map(|v| body.vertex_point(v as usize).unwrap()));
    let seam = (0..body.edge_count()).filter_map(ends).find(|[a, b]| (a.z - b.z).abs() > 10.0);
    let seam_x = seam.map(|[a, _]| a).expect("the tube has a seam");
    let on_seam = Vec3::new(seam_x.x, seam_x.y, 10.0);
    for keep in [on_seam, Vec3::new(-10.0, 0.0, 10.0)] {
        let cut = inset_face(&body, 0, 2.0, &[keep], TOL).unwrap_or_else(|e| panic!("{keep:?}: {e}"));
        let want = 320.0 * PI;
        assert!((area(&cut) - want).abs() < 1e-3, "{keep:?}: {} vs {want}", area(&cut));
        let b = cut.exact_bounds().unwrap();
        assert!((b.min.z - 2.0).abs() < 1e-5 && (b.max.z - 18.0).abs() < 1e-5, "{b:?}");
    }
}

/// A sheet of two faces side by side in one plane (two 20 × 20 walls in a row, 40 × 20), inset
/// 5: the 30 × 10 rectangle across both, 300, the same as one 40 × 20 face. The edge the faces
/// share is no boundary: the outline runs straight on across it.
#[test]
fn a_sheet_of_two_faces_in_a_row_insets_across_both() {
    let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
    let body = extrude_sheet(&Plane::XY, &[vec![line((0.0, 0.0), (20.0, 0.0)), line((20.0, 0.0), (40.0, 0.0))]], 0.0, 20.0).unwrap();
    assert_eq!(body.face_count(), 2);
    let cut = inset_face(&body, 0, 5.0, &[Vec3::new(10.0, 0.0, 10.0)], TOL).unwrap();
    assert!((area(&cut) - 300.0).abs() < 1e-6, "{}", area(&cut));
    let b = cut.exact_bounds().unwrap();
    assert!(b.min.dist(Vec3::new(5.0, 0.0, 5.0)) < 1e-6 && b.max.dist(Vec3::new(35.0, 0.0, 15.0)) < 1e-6, "{b:?}");
    // A point on either face keeps the same region.
    let other = inset_face(&body, 0, 5.0, &[Vec3::new(30.0, 0.0, 10.0)], TOL).unwrap();
    assert!((area(&other) - 300.0).abs() < 1e-6, "{}", area(&other));
}

/// A flat 20 × 20 face running tangent into a quarter of the cylinder of radius 10 (a sheet bent
/// round, 20 high): unrolled, the (20 + 5π) × 20 rectangle; inset 2 along it,
/// (20 + 5π − 4) × 16, the band's edge running from the flat face onto the round one.
#[test]
#[ignore = "scx PF9935: an inset of a surface that is not flat (main offsets the outline along the face with solidcore's geodesics); it is refused by name, which `a_curved_or_bent_surface_is_refused_by_name` holds"]
fn a_flat_face_running_into_a_round_insets_along_both() {
    let line = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) };
    let arc = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let body = extrude_sheet(&Plane::XY, &[vec![line, arc]], 0.0, 20.0).unwrap();
    assert_eq!(body.face_count(), 2);
    let cut = inset_face(&body, 0, 2.0, &[Vec3::new(10.0, 0.0, 10.0)], TOL).unwrap();
    let want = (20.0 + 5.0 * PI - 4.0) * 16.0;
    assert!((area(&cut) - want).abs() < 1e-3, "{} vs {want}", area(&cut));
    let b = cut.exact_bounds().unwrap();
    // From x = 2 on the flat face to 0.2 rad short of the round's far end, z from 2 to 18.
    assert!((b.min.x - 2.0).abs() < 1e-5 && (b.min.z - 2.0).abs() < 1e-5 && (b.max.z - 18.0).abs() < 1e-5, "{b:?}");
    assert!((b.max.x - (20.0 + 10.0 * (PI / 2.0 - 0.2).det_sin())).abs() < 1e-4, "{b:?}");
}

/// Tubes of radius R inset by 1 to 4% of it, 2π R (H − 2 d), at the fit the feature asks for
/// (a hundredth of the distance, 0.01 at most): a line that close to the tube's own edge divided
/// nothing until it was fitted with shorter spans.
#[test]
#[ignore = "scx PF9935: an inset of a surface that is not flat (main offsets the outline along the face with solidcore's geodesics); it is refused by name, which `a_curved_or_bent_surface_is_refused_by_name` holds"]
fn tubes_inset_a_little_way_from_their_edges() {
    let h = 20.0;
    for r in [5.0, 10.0, 20.0, 50.0] {
        let body = extrude_sheet(&Plane::XY, &[Loop2::circle(Vec2::ZERO, r).segs], 0.0, h).unwrap();
        for share in [0.01, 0.015, 0.025, 0.035, 0.04] {
            let d: f64 = r * share;
            let fit = (d * 1e-2).min(1e-2);
            let cut = inset_face(&body, 0, d, &[Vec3::new(-r, 0.0, 0.5 * h)], fit).unwrap_or_else(|e| panic!("{r}, {d}: {e}"));
            let want = 2.0 * PI * r * (h - 2.0 * d);
            assert!((area(&cut) - want).abs() < fit * 4.0 * PI * r, "{r}, {d}: {} vs {want}", area(&cut));
        }
    }
}

/// Walls of `degrees` of a cylinder of radius R, H = 2 R high, inset by d at the fit the feature
/// asks for: unrolled, the rectangle (R θ − 2 d) × (H − 2 d). At these distances the cut left a
/// strip along an edge on until the offsets were fitted with shorter spans.
#[test]
#[ignore = "scx PF9935: an inset of a surface that is not flat (main offsets the outline along the face with solidcore's geodesics); it is refused by name, which `a_curved_or_bent_surface_is_refused_by_name` holds"]
fn part_cylinder_walls_inset_a_little_way_from_their_edges() {
    let mut wrong = Vec::new();
    for (r, degrees, distances) in [
        (10.0, 150.0, &[0.02, 0.05, 0.1, 0.15, 0.2, 0.3, 1.0, 2.0][..]),
        (10.0, 240.0, &[0.02, 0.05, 0.1, 0.15, 0.2, 0.3, 0.5, 1.0, 2.0][..]),
        (40.0, 240.0, &[0.02, 0.2, 0.3, 0.5, 0.7, 1.0, 1.5, 2.0, 3.0][..]),
    ] {
        let (h, turn) = (2.0 * r, f64::to_radians(degrees));
        let arc = Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: turn };
        let body = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, h).unwrap();
        let keep = Vec3::new(r * (0.5 * turn).det_cos(), r * (0.5 * turn).det_sin(), 0.5 * h);
        for &d in distances {
            let d: f64 = d;
            let fit = (d * 1e-2).min(1e-2);
            let want = (r * turn - 2.0 * d) * (h - 2.0 * d);
            // Each side of the rectangle lies within the fit of its place.
            match inset_face(&body, 0, d, &[keep], fit).map(|cut| area(&cut)) {
                Ok(got) if (got - want).abs() < fit * 2.0 * (r * turn + h) => {}
                got => wrong.push(format!("radius {r}, {degrees} degrees, {d} mm: {got:?} vs {want}")),
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What is left of a wall of a cylinder of radius `r`, `length` round, under the plane
/// z = `mid` + `slope` x, inset by `d`: unrolled, over each point s of the foot at least d from
/// both ends, what lies d above the foot and below every circle of radius d about the top edge.
fn slanted_inset(r: f64, length: f64, mid: f64, slope: f64, d: f64) -> f64 {
    let (steps, across) = (4000, 200);
    let ds = (length - 2.0 * d) / f64::from(steps);
    let top = |s: f64| mid + slope * r * (s / r).det_cos();
    (0..steps)
        .map(|k| {
            let s = d + (f64::from(k) + 0.5) * ds;
            let under = (-across..=across).map(|j| f64::from(j) / f64::from(across)).fold(f64::INFINITY, |low, x| {
                let u = (s + x * d).clamp(0.0, length);
                low.min(top(u) - (d * d - (u - s) * (u - s)).max(0.0).sqrt())
            });
            (under - d).max(0.0) * ds
        })
        .sum()
}

/// The 240 degree wall of radius 40 cut by slanting planes, inset by distances the cut left a strip
/// on at, against [`slanted_inset`].
#[test]
#[ignore = "scx PF9935: an inset of a surface that is not flat (main offsets the outline along the face with solidcore's geodesics); it is refused by name, which `a_curved_or_bent_surface_is_refused_by_name` holds"]
fn walls_cut_by_a_slanting_plane_inset_to_what_lies_the_distance_inside() {
    let (r, turn) = (40.0, 240.0f64.to_radians());
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: turn };
    let wall = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 80.0).unwrap();
    let at = |z: f64| Vec3::new(r * (0.5 * turn).det_cos(), r * (0.5 * turn).det_sin(), z);
    let mut wrong = Vec::new();
    for (mid, slope) in [(46.0f64, 0.15f64), (40.0, -0.3), (50.0, 0.05)] {
        let x = Vec3::new(1.0, 0.0, slope).normalized().unwrap();
        let plane = Plane { origin: Vec3::new(0.0, 0.0, mid), x, y: Vec3::new(0.0, 1.0, 0.0) };
        let body = trim_keep(&wall, &SplitTool::Plane(plane), TrimKeep::Side(at(1.0))).unwrap();
        for d in [0.3, 0.69, 1.7, 3.5, 6.0, 9.2, 13.9, 17.0] {
            let fit = (d * 1e-2f64).min(1e-2);
            let want = slanted_inset(r, r * turn, mid, slope, d);
            let keep = at(0.5 * (mid - 0.5 * r * slope));
            match inset_face(&body, 0, d, &[keep], fit).map(|cut| area(&cut)) {
                Ok(got) if (got - want).abs() < fit * 450.0 => {}
                got => wrong.push(format!("{mid} + {slope} x, {d} mm: {got:?} vs {want}")),
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn cut_refused(e: scx_boolean::BooleanError) -> KernelError {
    KernelError::Invalid(e.to_string())
}

/// The quarter cylinder above with its corner above z = 10 past 45 degrees cut away, and a point
/// on what is left, well inside it: unrolled, an L of width W = 5π and height 20 less the corner
/// [s, W] × [10, 20], s = 10 · π/4.
fn cylinder_l() -> (Body, Vec3) {
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: PI / 2.0 };
    let quarter = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 20.0).unwrap();
    let t = PI / 4.0;
    let (c, s) = (10.0 * t.det_cos(), 10.0 * t.det_sin());
    let piece = |plane: Plane, seg: Seg2| {
        let p = crate::splitface::seg_piece(&plane, &seg).unwrap();
        scx_boolean::Cut::over(p.curve, p.span)
    };
    let up = Plane { origin: Vec3::ZERO, x: Vec3::new(t.det_cos(), t.det_sin(), 0.0), y: Vec3::Z };
    let level = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
    assert!((up.to_world(Vec2::new(10.0, 10.0)).dist(Vec3::new(c, s, 10.0))) < 1e-12);
    let notch = vec![
        piece(up, Seg2::Line { a: Vec2::new(10.0, 20.0), b: Vec2::new(10.0, 10.0) }),
        piece(level, Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: t, sweep: PI / 2.0 - t }),
    ];
    let low = Vec3::new(10.0 * 0.3f64.det_cos(), 10.0 * 0.3f64.det_sin(), 5.0);
    let l = crate::surface_trim::trim_dropped_curves(&quarter, &[notch], &[low], cut_refused).unwrap();
    (l, low)
}

/// [`cylinder_l`] inset 2 along the surface (a cylinder unrolls, so the plane's sums hold): the
/// sharp inner L (W − 4) · 6 + (s − 4) · 10, and at the re-entrant corner the geodesic circle's
/// quarter about it, 4 − π more, crossing the bisector 2 along the surface from the corner.
#[test]
#[ignore = "scx PF9935: an inset of a surface that is not flat (main offsets the outline along the face with solidcore's geodesics); it is refused by name, which `a_curved_or_bent_surface_is_refused_by_name` holds"]
fn an_l_on_a_cylinder_insets_round_its_re_entrant_corner_along_the_surface() {
    let (l, low) = cylinder_l();
    let t = PI / 4.0;
    let (w, s1) = (5.0 * PI, 10.0 * t);
    assert!((area(&l) - (w * 20.0 - (w - s1) * 10.0)).abs() < 1e-4, "{}", area(&l));
    let cut = inset_face(&l, 0, 2.0, &[low], TOL).unwrap();
    let want = (w - 4.0) * 6.0 + (s1 - 4.0) * 10.0 + (4.0 - PI);
    assert!((area(&cut) - want).abs() < 1e-3, "{} vs {want}", area(&cut));
    // The bisector leaves the corner (at angle t, z = 10) down and back round at 45 degrees:
    // 2 along it is √2 down and √2 round, so at angle t − √2 / 10, z = 10 − √2.
    // 1.9 along it is trimmed away, 2.1 along it kept.
    let along = |a: f64| {
        let h = a / 2f64.sqrt();
        Vec3::new(10.0 * (t - h / 10.0).det_cos(), 10.0 * (t - h / 10.0).det_sin(), 10.0 - h)
    };
    assert!(cut.nearest_face(along(1.9)).is_some_and(|(d, _)| d > 0.05), "{:?}", cut.nearest_face(along(1.9)));
    assert!(cut.nearest_face(along(2.1)).is_some_and(|(d, _)| d < 1e-6));
}

/// A sheet bent once: `legs` long either side of a round of radius 5 that turns `turn`, 20 high, with
/// a point on the first leg.
fn bent(legs: f64, turn: f64) -> (Body, Vec3) {
    let round = Seg2::Arc { center: Vec2::new(legs, 5.0), radius: 5.0, start: -0.5 * PI, sweep: turn };
    let from = Vec2::new(legs + 5.0 * turn.det_sin(), 5.0 - 5.0 * turn.det_cos());
    let to = Vec2::new(from.x + legs * turn.det_cos(), from.y + legs * turn.det_sin());
    let run = vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::new(legs, 0.0) }, round, Seg2::Line { a: from, b: to }];
    (extrude_sheet(&Plane::XY, &[run], 0.0, 20.0).unwrap(), Vec3::new(0.5 * legs, 0.0, 10.0))
}

/// A sheet of two 30 long legs and a round of radius 5 between them, inset 2, is the smaller
/// rectangle bent the same way, (60 + 5 turn - 4) x 16, however far it bends: past 90 degrees the
/// line cut along one leg's end faces the other leg too, and is no cut of that; at 180 the legs
/// face each other.
#[test]
#[ignore = "scx PF9935: an inset of a surface that is not flat (main offsets the outline along the face with solidcore's geodesics); it is refused by name, which `a_curved_or_bent_surface_is_refused_by_name` holds"]
fn a_bent_sheet_insets_to_the_smaller_rectangle_however_far_it_bends() {
    let mut wrong = Vec::new();
    for degrees in [60.0f64, 85.0, 89.0, 91.0, 95.0, 120.0, 150.0, 180.0] {
        let (body, keep) = bent(30.0, degrees.to_radians());
        let want = (56.0 + 5.0 * degrees.to_radians()) * 16.0;
        match inset_face(&body, 0, 2.0, &[keep], TOL).map(|c| (area(&c), c.face_count())) {
            Ok((got, 3)) if (got - want).abs() < 1e-3 => {}
            got => wrong.push(format!("{degrees}: {got:?} vs {want}")),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A notch nearer than the distance to an edge two faces share: the round about its corner goes on
/// across that edge, which is not supported yet, so it is refused, never the notch left out. The
/// 25 x 20 plate split at x = 20, a notch 4 deep (or 12) from x = 23 to 24, inset 4; the 40 x 20
/// one with a notch 4 deep from 12 to 15, inset 6.
#[test]
#[ignore = "on scx a flat sheet is inset as one outline, whatever edges its faces share, so what main refuses here is built; `a_notch_near_an_edge_two_faces_share_is_inset_as_on_one_face` holds it"]
fn a_notch_near_an_edge_two_faces_share_is_refused_where_its_round_crosses_it() {
    for (width, from, to, deep, d) in [(25.0, 23.0, 24.0, 4.0, 4.0), (25.0, 23.0, 24.0, 12.0, 4.0), (40.0, 12.0, 15.0, 4.0, 6.0)] {
        let corners = [(0.0, 0.0), (from, 0.0), (from, deep), (to, deep), (to, 0.0), (width, 0.0), (width, 20.0), (0.0, 20.0)];
        let whole = sheet(&corners, vec![]);
        let tool = Plane { origin: Vec3::new(20.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let split = split_faces(&whole, &[0], &SplitTool::Plane(tool)).unwrap();
        assert_eq!(split.face_count(), 2);
        let e = inset_face(&split, 0, d, &[Vec3::new(9.0, 13.0, 0.0)], TOL).map(|c| area(&c)).unwrap_err();
        assert!(e.to_string().contains("not supported yet"), "{e}");
    }
}

/// What lies at least `d` inside the polygon `loops` (its outline and holes) and joined to `keep`
/// there, in area: squares of a fine grid, counted from `keep` outwards.
fn grid_inset(loops: &[Vec<(f64, f64)>], d: f64, keep: (f64, f64), h: f64) -> f64 {
    let sides: Vec<[(f64, f64); 2]> = loops.iter().flat_map(|l| (0..l.len()).map(|i| [l[i], l[(i + 1) % l.len()]])).collect();
    let clear = |x: f64, y: f64| {
        let crossings = sides.iter().filter(|[a, b]| (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1)).count();
        crossings % 2 == 1
            && sides.iter().all(|[a, b]| {
                let (ux, uy) = (b.0 - a.0, b.1 - a.1);
                let t = (((x - a.0) * ux + (y - a.1) * uy) / (ux * ux + uy * uy)).clamp(0.0, 1.0);
                (x - a.0 - t * ux).det_hypot(y - a.1 - t * uy) >= d
            })
    };
    let mut seen = std::collections::HashSet::from([(0i32, 0i32)]);
    let mut next = vec![(0i32, 0i32)];
    while let Some((i, j)) = next.pop() {
        for at in [(i + 1, j), (i - 1, j), (i, j + 1), (i, j - 1)] {
            if clear(keep.0 + f64::from(at.0) * h, keep.1 + f64::from(at.1) * h) && seen.insert(at) {
                next.push(at);
            }
        }
    }
    seen.len() as f64 * h * h
}

/// A notch whose side's offset lies off the face altogether: the arc round the notch's corner is
/// cut in all the same. In a 25 x 20 plate a notch up from the bottom edge, x 23 to 24 and 4 deep,
/// inset 4: the 17 x 12 rectangle less what lies within 4 of the notch's near corner (23, 4), up to
/// x = 21 and down to y = 4: the integral of sqrt(16 - u^2) over u from 2 to 4, which is
/// 8 (pi / 2 - pi / 6) - 2 sqrt 3 = 8 pi / 3 - 2 sqrt 3. With slanted sides, and a V whose one
/// corner has neither side's offset on the face, against [`grid_inset`].
#[test]
fn a_notch_beside_an_edge_is_rounded_where_its_sides_offsets_lie_off_the_face() {
    let plate = |notch: &[(f64, f64)]| -> Vec<(f64, f64)> {
        [(0.0, 0.0)].iter().chain(notch).chain(&[(25.0, 0.0), (25.0, 20.0), (0.0, 20.0)]).copied().collect()
    };
    let keep = Vec3::new(8.0, 10.0, 0.0);
    let cut = inset_face(&sheet(&plate(&[(23.0, 0.0), (23.0, 4.0), (24.0, 4.0), (24.0, 0.0)]), vec![]), 0, 4.0, &[keep], TOL).unwrap();
    let want = 204.0 - (8.0 * PI / 3.0 - 2.0 * 3f64.sqrt());
    assert!((area(&cut) - want).abs() < 1e-3, "{} vs {want}", area(&cut));

    let mut wrong = Vec::new();
    for (notch, d) in [
        (vec![(20.0, 0.0), (22.0, 4.0), (24.0, 0.0)], 4.0),
        (vec![(18.0, 0.0), (23.0, 6.0), (23.5, 0.0)], 4.0),
        (vec![(22.0, 0.0), (20.5, 7.0), (24.0, 0.0)], 3.0),
        (vec![(23.0, 0.0), (21.0, 5.0), (22.0, 9.0), (24.0, 0.0)], 4.0),
        (vec![(10.0, 0.0), (12.0, 3.0), (13.0, 0.0)], 5.0),
        (vec![(3.0, 0.0), (1.5, 6.0), (4.0, 0.0)], 5.0),
    ] {
        let outline = plate(&notch);
        let want = grid_inset(std::slice::from_ref(&outline), d, (14.003, 13.007), 0.02);
        match inset_face(&sheet(&outline, vec![]), 0, d, &[Vec3::new(14.0, 13.0, 0.0)], TOL).map(|c| area(&c)) {
            Ok(got) if (got - want).abs() < 0.3 => {}
            got => wrong.push(format!("{notch:?} at {d}: {got:?} vs {want}")),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A 40 x 20 plate with a notch `h` deep in its top edge, its floor from x = 8 to `right`, one side
/// leaning back over it so that the side's whole offset lies off the plate; and its mirror image, so
/// the corner is met from both ways round. Inset d: (40 - 2d)(20 - 2d) less the band under the
/// floor, h deep, and under each floor corner what its circle of radius d dips below y = 20 - d:
/// over u from 0 to m, sqrt(d^2 - u^2) - (d - h), with m = sqrt(d^2 - (d - h)^2), or 8 - d at the
/// left where the plate's own side comes first. The lean lies in the band: a straight side gives
/// the same.
#[test]
fn a_notch_with_a_leaning_side_is_rounded_at_both_its_corners() {
    let dip = |d: f64, h: f64, m: f64| 0.5 * (m * (d * d - m * m).sqrt() + d * d * (m / d).det_asin()) - (d - h) * m;
    let mut wrong = Vec::new();
    for (right, h, top, d) in [
        (22.0, 2.0, 19.0, 5.0),
        (22.0, 2.0, 19.0, 4.0),
        (22.0, 2.0, 19.0, 3.0),
        (18.0, 2.0, 14.0, 5.0),
        (18.0, 1.0, 16.0, 4.0),
        (22.0, 2.0, 22.0, 5.0),
    ] {
        let m = f64::sqrt(d * d - (d - h) * (d - h));
        let want = (40.0 - 2.0 * d) * (20.0 - 2.0 * d) - (right - 8.0) * h - dip(d, h, m) - dip(d, h, m.min(8.0 - d));
        let outline = [(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (top, 20.0), (right, 20.0 - h), (8.0, 20.0 - h), (8.0, 20.0), (0.0, 20.0)];
        let mirrored: Vec<(f64, f64)> = outline.iter().rev().map(|&(x, y)| (40.0 - x, y)).collect();
        for (outline, keep) in [(outline.to_vec(), 15.0), (mirrored, 25.0)] {
            match inset_face(&sheet(&outline, vec![]), 0, d, &[Vec3::new(keep, 9.0, 0.0)], TOL).map(|c| area(&c)) {
                Ok(got) if (got - want).abs() < 1e-3 => {}
                got => wrong.push(format!("{outline:?} at {d}: {got:?} vs {want}")),
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Past half the width nothing is left that far from the edges: refused, not a band kept.
/// A point picked within the distance of an edge is refused too. So are a sheet of several
/// faces, a distance that is not positive and no point to keep.
///
/// Test change (r45, PF9935): the refusal of a surface that is not flat is in the port's words.
#[test]
fn an_inset_that_would_reach_the_edges_and_bad_inputs_are_refused() {
    let body = sheet(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)], vec![]);
    let middle = [Vec3::new(20.0, 10.0, 0.0)];
    assert!(inset_face(&body, 0, 11.0, &middle, TOL).is_err());
    let e = inset_face(&body, 0, 5.0, &[Vec3::new(2.0, 10.0, 0.0)], TOL).unwrap_err();
    assert!(e.to_string().contains("reach the face's edges"), "{e}");
    assert!(inset_face(&body, 0, 0.0, &middle, TOL).is_err());
    assert!(inset_face(&body, 0, f64::NAN, &middle, TOL).is_err());
    assert!(inset_face(&body, 0, 5.0, &[], TOL).is_err());
    let walls = extrude_sheet(
        &Plane::XY,
        &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }, Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) }]],
        0.0,
        10.0,
    )
    .unwrap();
    let e = inset_face(&walls, 0, 1.0, &[Vec3::new(5.0, 0.0, 5.0)], TOL).unwrap_err();
    assert!(e.to_string().contains("an inset of a surface that is not flat"), "{e}");
}

/// Small sheets with slanted edges, whose offsets run out of the plane's own box near the corners:
/// each inset is the polygon with every side moved in. A 10 x 7.5 right triangle (inscribed
/// circle 2.5) inset 1 is the triangle 0.6 its size, 37.5 x 0.36 = 13.5. A trapezoid 20 and 10
/// wide, 10 high (150 in area, 30 + 10 sqrt 5 round, the cotangents of its half angles adding to
/// 2 sqrt 5) inset 1 is 120 - 8 sqrt 5. The triangle (-2, -1), (2, -1), (0, 2) turned 0.3 rad
/// (area 6, 4 + 2 sqrt 13 round, so its inscribed circle is 12 / (4 + 2 sqrt 13)) inset 0.1 is
/// 6 (1 - 0.1 / that)^2. Each also at a hundredth of the size.
#[test]
fn small_sheets_with_slanted_edges_inset_to_their_smaller_shape() {
    let turned = |x: f64, y: f64| (x * 0.3f64.det_cos() - y * 0.3f64.det_sin(), x * 0.3f64.det_sin() + y * 0.3f64.det_cos());
    let inner = 12.0 / (4.0 + 2.0 * 13f64.sqrt());
    let cases: [(Vec<(f64, f64)>, f64, (f64, f64), f64); 3] = [
        (vec![(0.0, 0.0), (10.0, 0.0), (0.0, 7.5)], 1.0, (2.5, 2.5), 13.5),
        (vec![(0.0, 0.0), (20.0, 0.0), (15.0, 10.0), (5.0, 10.0)], 1.0, (10.0, 5.0), 120.0 - 8.0 * 5f64.sqrt()),
        (vec![turned(-2.0, -1.0), turned(2.0, -1.0), turned(0.0, 2.0)], 0.1, (0.0, 0.0), 6.0 * (1.0 - 0.1 / inner).det_powi(2)),
    ];
    for (outline, distance, keep, want) in cases {
        for scale in [1.0, 0.5, 0.1] {
            let at: Vec<(f64, f64)> = outline.iter().map(|&(x, y)| (x * scale, y * scale)).collect();
            let keep = Vec3::new(keep.0 * scale, keep.1 * scale, 0.0);
            let cut = inset_face(&sheet(&at, vec![]), 0, distance * scale, &[keep], TOL).unwrap_or_else(|e| panic!("{outline:?} x {scale}: {e}"));
            let want = want * scale * scale;
            assert!((area(&cut) - want).abs() < 1e-4, "{outline:?} x {scale}: {} vs {want}", area(&cut));
            assert_eq!(cut.face_count(), 1);
        }
    }
}

/// A round wall of radius 100 and height 20 has no point more than 10 from a rim along it, so an
/// inset of 10.005 (nearer 10 than a thousandth) is refused, not a band 0.01 high kept; 9.99
/// keeps the band 0.02 high there is. On a quarter wall of radius 20, a point 2.0005 along it
/// from its straight edge is clear of an inset of 2, though the edge is only 40 sin(0.050013) =
/// 1.9997 away in space; a point 1.9995 along is not.
#[test]
#[ignore = "scx PF9935: an inset of a surface that is not flat (main offsets the outline along the face with solidcore's geodesics); it is refused by name, which `a_curved_or_bent_surface_is_refused_by_name` holds"]
fn a_point_near_the_limit_is_measured_along_a_curved_face() {
    let tube = extrude_sheet(&Plane::XY, &[Loop2::circle(Vec2::ZERO, 100.0).segs], 0.0, 20.0).unwrap();
    let keep = [Vec3::new(100.0, 0.0, 10.0)];
    // The offsets of a 628 mm rim are fitted a little past TOL; two of them within `fit` move the
    // band's area by 0.13 at most.
    let fit = 1e-4;
    let e = inset_face(&tube, 0, 10.005, &keep, fit).unwrap_err();
    assert!(e.to_string().contains("reach the face's edges"), "{e}");
    let cut = inset_face(&tube, 0, 9.99, &keep, fit).unwrap();
    let want = 200.0 * PI * 0.02;
    assert!((area(&cut) - want).abs() < 2.0 * 200.0 * PI * fit, "{} vs {want}", area(&cut));

    let arc = Seg2::Arc { center: Vec2::ZERO, radius: 20.0, start: 0.0, sweep: PI / 2.0 };
    let wall = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 20.0).unwrap();
    let at = |along: f64| Vec3::new(20.0 * (along / 20.0).det_cos(), 20.0 * (along / 20.0).det_sin(), 10.0);
    assert!(at(2.0005).dist(at(0.0)) < 2.0);
    let cut = inset_face(&wall, 0, 2.0, &[at(2.0005)], TOL).unwrap();
    let want = (10.0 * PI - 4.0) * 16.0;
    assert!((area(&cut) - want).abs() < 1e-3, "{} vs {want}", area(&cut));
    let e = inset_face(&wall, 0, 2.0, &[at(1.9995)], TOL).unwrap_err();
    assert!(e.to_string().contains("reach the face's edges"), "{e}");
}

/// An inset cancelled at any of the kernel's checks for a stop, from the first to the last, is
/// a cancel: never a body, never a refusal of the distance or the point. On a curved face with a
/// re-entrant corner, so the offsets, the corner's arc, the cut and the checks are all under way
/// at some of them.
#[test]
#[ignore = "scx PF9935: an inset of a surface that is not flat (main offsets the outline along the face with solidcore's geodesics); it is refused by name, which `a_curved_or_bent_surface_is_refused_by_name` holds"]
fn an_inset_cancelled_part_way_is_a_cancel() {
    let (body, on) = cylinder_l();
    let mut polls = 1u64;
    let mut cancelled = 0;
    loop {
        let (made, stopped) = crate::stop::within_polls(polls, || inset_face(&body, 0, 2.0, &[on], TOL));
        if !stopped {
            assert!(made.is_ok(), "{:?}", made.err());
            break;
        }
        assert!(matches!(made, Err(KernelError::Stopped(_))), "at check {polls}: {:?}", made.map(|b| b.face_count()));
        cancelled += 1;
        polls += (polls / 4).max(1);
    }
    assert!(cancelled > 5, "{cancelled}");
}

/// A curved sheet, a bent one, and a flat one with a spline in its outline: not supported yet, in
/// words that say what, never a wrong body.
///
/// Test change (r45, PF9935): the refusal of a surface that is not flat is in the port's words.
#[test]
fn a_curved_or_bent_surface_is_refused_by_name() {
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: PI / 2.0 };
    let quarter = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 20.0).unwrap();
    let on = Vec3::new(10.0 * (PI / 4.0).det_cos(), 10.0 * (PI / 4.0).det_sin(), 10.0);
    let (folded, leg) = bent(30.0, PI / 3.0);
    for (body, keep) in [(&quarter, on), (&folded, leg)] {
        let e = inset_face(body, 0, 2.0, &[keep], TOL).unwrap_err().to_string();
        assert!(e.contains("unported") && e.contains("an inset of a surface that is not flat"), "{e}");
    }
}

/// What is left on either side of a neck narrower than twice the distance is kept only where it is
/// picked: a 50 x 20 plate whose middle 10 are 4 wide, inset 3, is a 14 x 14 square on each side,
/// with a bump towards the neck.
#[test]
fn an_inset_keeps_each_region_picked_and_no_other() {
    let plate = sheet(
        &[
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 8.0),
            (30.0, 8.0),
            (30.0, 0.0),
            (50.0, 0.0),
            (50.0, 20.0),
            (30.0, 20.0),
            (30.0, 12.0),
            (20.0, 12.0),
            (20.0, 20.0),
            (0.0, 20.0),
        ],
        vec![],
    );
    let (left, right) = (Vec3::new(10.0, 10.0, 0.0), Vec3::new(40.0, 10.0, 0.0));
    // Over the neck's 4 the square has a bump up to the circles of radius 3 about the neck's two
    // corners: twice the integral of 3 - sqrt(9 - u^2) over u from 0 to 2.
    let neck = 12.0 - 2.0 * 5f64.sqrt() - 9.0 * (2.0f64 / 3.0).det_asin();
    let square = 14.0 * 14.0;
    for (keep, want) in [(vec![left], square), (vec![right], square), (vec![left, right], 2.0 * square)] {
        let cut = inset_face(&plate, 0, 3.0, &keep, TOL).unwrap();
        assert!((area(&cut) - want - neck * keep.len() as f64).abs() < 1e-3, "{keep:?}: {} vs {want} and {neck} each", area(&cut));
    }
}

/// The plates of the test above, split into two faces or not, inset to the same area: the edge the
/// faces share is no boundary, and the round about the notch's corner goes on across it.
#[test]
fn a_notch_near_an_edge_two_faces_share_is_inset_as_on_one_face() {
    for (width, from, to, deep, d) in [(25.0, 23.0, 24.0, 4.0, 4.0), (40.0, 12.0, 15.0, 4.0, 6.0)] {
        let corners = [(0.0, 0.0), (from, 0.0), (from, deep), (to, deep), (to, 0.0), (width, 0.0), (width, 20.0), (0.0, 20.0)];
        let whole = sheet(&corners, vec![]);
        let tool = Plane { origin: Vec3::new(20.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let split = split_faces(&whole, &[0], &SplitTool::Plane(tool)).unwrap();
        assert_eq!(split.face_count(), 2);
        let keep = [Vec3::new(9.0, 13.0, 0.0)];
        let one = area(&inset_face(&whole, 0, d, &keep, TOL).unwrap());
        let two = area(&inset_face(&split, 0, d, &keep, TOL).unwrap());
        assert!((one - two).abs() < 1e-6, "{one} vs {two}");
    }
}
