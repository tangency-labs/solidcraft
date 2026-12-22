//! Inset Surface ([`inset_face`]): a face trimmed back from its edges, against closed forms: a
//! rectangle (the smaller rectangle), an L (the smaller L, rounded at its re-entrant corner),
//! a plate with a hole (the hole grown), a quarter of a cylinder (unrolled, the smaller
//! rectangle), the surface kept as it was; and the refusals.

use cad_geom::det::DetMath;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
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
fn a_full_tube_insets_to_the_shorter_tube_and_a_point_on_its_seam_is_kept() {
    let body = extrude_sheet(&Plane::XY, &[Loop2::circle(Vec2::ZERO, 10.0).segs], 0.0, 20.0).unwrap();
    assert_eq!(body.face_count(), 1);
    assert!((area(&body) - 400.0 * PI).abs() < 1e-6, "{}", area(&body));
    let r = body.record();
    let seam = r.edges.iter().find(|e| {
        let [a, b] = [e.vertices[0], e.vertices[1]].map(|v| Vec3::from(r.vertices[v as usize].point));
        (a.z - b.z).abs() > 10.0
    });
    let seam_x = seam.map(|e| Vec3::from(r.vertices[e.vertices[0] as usize].point)).expect("the tube has a seam");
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

fn cut_refused(e: solidcraft_smlib::Error) -> KernelError {
    KernelError::Invalid(e.to_string())
}

/// The quarter cylinder above with its corner above z = 10 past 45 degrees cut away, and a point
/// on what is left, well inside it: unrolled, an L of width W = 5π and height 20 less the corner
/// [s, W] × [10, 20], s = 10 · π/4.
fn cylinder_l() -> (Body, Vec3) {
    use solidcraft_smlib::sweeps::Curve;
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: PI / 2.0 };
    let quarter = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 20.0).unwrap();
    let t = PI / 4.0;
    let (c, s) = (10.0 * t.det_cos(), 10.0 * t.det_sin());
    let notch = vec![
        Curve::Line { start: [c, s, 20.0], end: [c, s, 10.0] },
        Curve::Arc { center: [0.0, 0.0, 10.0], axis: [0.0, 0.0, 1.0], reference: [1.0, 0.0, 0.0], radius: 10.0, start: t, end: PI / 2.0 },
    ];
    let low = Vec3::new(10.0 * 0.3f64.det_cos(), 10.0 * 0.3f64.det_sin(), 5.0);
    let l = crate::surface_trim::trim_dropped_curves("test", &quarter, &[notch], &[low], cut_refused).unwrap();
    (l, low)
}

/// [`cylinder_l`] inset 2 along the surface (a cylinder unrolls, so the plane's sums hold): the
/// sharp inner L (W − 4) · 6 + (s − 4) · 10, and at the re-entrant corner the geodesic circle's
/// quarter about it, 4 − π more, crossing the bisector 2 along the surface from the corner.
#[test]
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

/// Past half the width nothing is left that far from the edges: refused, not a band kept.
/// A point picked within the distance of an edge is refused too. So are a sheet of several
/// faces, a distance that is not positive and no point to keep.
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
    assert!(e.to_string().contains("not supported yet"), "{e}");
}

/// The two checks that accept an inset, on the record of a 40 × 20 rectangle and its inset by 5.
fn checked(r: &solidcore_record::brep::Brep, cut: &solidcore_record::brep::Brep) -> [Result<()>; 2] {
    [crate::inset::keeps_inside(r, 50.0, &[Vec3::new(20.0, 10.0, 0.0)], 5.0, true, &[]), crate::inset::reaches_no_edge(r, 50.0, cut, 5.0, &[])]
}

/// An edge the kernel can't measure (here one whose interval is empty) fails both checks: it
/// does not count as one far enough away. So does an edge of the cut with no middle to measure
/// from.
#[test]
fn an_edge_that_cannot_be_measured_fails_the_checks() {
    let body = sheet(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)], vec![]);
    let cut = inset_face(&body, 0, 5.0, &[Vec3::new(20.0, 10.0, 0.0)], TOL).unwrap();
    assert_eq!(checked(body.record(), cut.record()), [Ok(()), Ok(())]);

    let mut unmeasured = body.record().clone();
    let start = unmeasured.edges[2].interval[0];
    unmeasured.edges[2].interval = [start, start];
    for made in checked(&unmeasured, cut.record()) {
        assert!(matches!(&made, Err(KernelError::Failed(m) | KernelError::Invalid(m)) if m.contains("could not measure")), "{made:?}");
    }

    let mut no_middle = cut.record().clone();
    no_middle.edges[0].interval = [f64::NAN, f64::NAN];
    let made = crate::inset::reaches_no_edge(body.record(), 50.0, &no_middle, 5.0, &[]);
    assert!(matches!(&made, Err(KernelError::Failed(m) | KernelError::Invalid(m)) if m.contains("could not measure")), "{made:?}");
}

/// A cancel during either check comes back as the cancel, not as a check that passed.
#[test]
fn a_cancel_during_the_checks_is_passed_on() {
    let body = sheet(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)], vec![]);
    let cut = inset_face(&body, 0, 5.0, &[Vec3::new(20.0, 10.0, 0.0)], TOL).unwrap();
    let stop = solidcraft_smlib::stop::Stop::new();
    stop.stop();
    for made in stop.within(|| checked(body.record(), cut.record())) {
        assert!(matches!(made, Err(KernelError::Stopped(_))), "{made:?}");
    }
}

/// An inset cancelled at any of the kernel's checks for a stop, from the first to the last, is
/// a cancel: never a body, never a refusal of the distance or the point. On a curved face with a
/// re-entrant corner, so the offsets, the corner's arc, the cut and the checks are all under way
/// at some of them.
#[test]
fn an_inset_cancelled_part_way_is_a_cancel() {
    let (body, on) = cylinder_l();
    let mut polls = 1u64;
    let mut cancelled = 0;
    loop {
        let (made, stopped) = solidcraft_smlib::stop::within_polls(polls, || inset_face(&body, 0, 2.0, &[on], TOL));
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
