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

/// The reported radius-3, 270-degree wall unrolls to [0, 9π/2] × [0, 30]. Its
/// centre is 9π/4 = 7.06858... from either ruling, although the chord is only
/// 6 sin(3π/8) = 5.54327... . Inset d keeps [d, 9π/2-d] × [d, 30-d], of area
/// (9π/2-2d)(30-2d). The reflected wall has the same development. Inset 2 is a
/// neighbouring case whose keep point was already accepted; 7.08 exceeds the half-width.
#[test]
fn a_tightly_curved_wall_measures_the_keep_point_along_the_surface() {
    for side in [1.0, -1.0] {
        let turn = side * 1.5 * PI;
        let arc = Seg2::Arc { center: Vec2::ZERO, radius: 3.0, start: 0.0, sweep: turn };
        let wall = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 30.0).unwrap_or_else(|e| panic!("wall {side}: {e}"));
        let keep = Vec3::new(3.0 * (0.5 * turn).det_cos(), 3.0 * (0.5 * turn).det_sin(), 15.0);
        for d in [2.0, 6.36] {
            let cut = inset_face(&wall, 0, d, &[keep], TOL).unwrap_or_else(|e| panic!("wall {side}, inset {d}: {e}"));
            let want = (4.5 * PI - 2.0 * d) * (30.0 - 2.0 * d);
            assert!((area(&cut) - want).abs() < 1e-3, "wall {side}, inset {d}: {} vs {want}", area(&cut));
            let bounds = cut.exact_bounds().unwrap_or_else(|e| panic!("wall {side}, inset {d}, bounds: {e}"));
            assert!((bounds.min.z - d).abs() < TOL && (bounds.max.z - (30.0 - d)).abs() < TOL, "wall {side}, inset {d}: {bounds:?}");
        }
        assert!(inset_face(&wall, 0, 7.08, &[keep], TOL).is_err(), "wall {side}: an inset wider than half the wall");
    }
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
    std::thread::scope(|scope| {
        let body = &body;
        let handles: Vec<_> = [on_seam, Vec3::new(-10.0, 0.0, 10.0)]
            .into_iter()
            .map(|keep| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let cut = inset_face(body, 0, 2.0, &[keep], TOL).unwrap_or_else(|e| panic!("{keep:?}: {e}"));
                        let want = 320.0 * PI;
                        assert!((area(&cut) - want).abs() < 1e-3, "{keep:?}: {} vs {want}", area(&cut));
                        let b = cut.exact_bounds().unwrap();
                        assert!((b.min.z - 2.0).abs() < 1e-5 && (b.max.z - 18.0).abs() < 1e-5, "{b:?}");
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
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

/// Tubes of radius R inset by 1 to 4% of it, 2π R (H − 2 d), at the fit the feature asks for
/// (a hundredth of the distance, 0.01 at most): a line that close to the tube's own edge divided
/// nothing until it was fitted with shorter spans.
#[test]
fn tubes_inset_a_little_way_from_their_edges() {
    let h = 20.0;
    let radii = [5.0_f64, 10.0, 20.0, 50.0];
    let bodies: Vec<Body> = radii.iter().map(|&r| extrude_sheet(&Plane::XY, &[Loop2::circle(Vec2::ZERO, r).segs], 0.0, h).unwrap()).collect();
    let shares = [0.01_f64, 0.015, 0.025, 0.035, 0.04];
    let mut jobs: Vec<(usize, f64)> = Vec::with_capacity(radii.len() * shares.len());
    for ri in 0..radii.len() {
        for &share in &shares {
            jobs.push((ri, share));
        }
    }
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let ji = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(ri, share)) = jobs.get(ji) else { break };
                            let r = radii[ri];
                            let d: f64 = r * share;
                            let fit = (d * 1e-2).min(1e-2);
                            let cut = inset_face(&bodies[ri], 0, d, &[Vec3::new(-r, 0.0, 0.5 * h)], fit).unwrap_or_else(|e| panic!("{r}, {d}: {e}"));
                            let want = 2.0 * PI * r * (h - 2.0 * d);
                            assert!((area(&cut) - want).abs() < fit * 4.0 * PI * r, "{r}, {d}: {} vs {want}", area(&cut));
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// Walls of `degrees` of a cylinder of radius R, H = 2 R high, inset by d at the fit the feature
/// asks for: unrolled, the rectangle (R θ − 2 d) × (H − 2 d). At these distances the cut left a
/// strip along an edge on until the offsets were fitted with shorter spans.
#[test]
fn part_cylinder_walls_inset_a_little_way_from_their_edges() {
    let specs: [(f64, f64, &[f64]); 3] = [
        (10.0, 150.0, &[0.02, 0.05, 0.1, 0.15, 0.2, 0.3, 1.0, 2.0]),
        (10.0, 240.0, &[0.02, 0.05, 0.1, 0.15, 0.2, 0.3, 0.5, 1.0, 2.0]),
        (40.0, 240.0, &[0.02, 0.2, 0.3, 0.5, 0.7, 1.0, 1.5, 2.0, 3.0]),
    ];
    let bases: Vec<(Body, Vec3, f64, f64, f64, f64)> = specs
        .iter()
        .map(|&(r, degrees, _)| {
            let (h, turn) = (2.0 * r, f64::to_radians(degrees));
            let arc = Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: turn };
            let body = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, h).unwrap();
            let keep = Vec3::new(r * (0.5 * turn).det_cos(), r * (0.5 * turn).det_sin(), 0.5 * h);
            (body, keep, r, degrees, h, turn)
        })
        .collect();
    let mut jobs: Vec<(usize, f64)> = Vec::new();
    for (bi, &(_, _, distances)) in specs.iter().enumerate() {
        for &d in distances {
            jobs.push((bi, d));
        }
    }
    let wrong = std::sync::Mutex::new(Vec::<(usize, String)>::new());
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let ji = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(bi, d)) = jobs.get(ji) else { break };
                            let (ref body, keep, r, degrees, h, turn) = bases[bi];
                            let fit = (d * 1e-2).min(1e-2);
                            let want = (r * turn - 2.0 * d) * (h - 2.0 * d);
                            // Each side of the rectangle lies within the fit of its place.
                            match inset_face(body, 0, d, &[keep], fit).map(|cut| area(&cut)) {
                                Ok(got) if (got - want).abs() < fit * 2.0 * (r * turn + h) => {}
                                got => wrong.lock().unwrap().push((ji, format!("radius {r}, {degrees} degrees, {d} mm: {got:?} vs {want}"))),
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
    let mut wrong = wrong.into_inner().unwrap();
    wrong.sort_by_key(|(ji, _)| *ji);
    let wrong: Vec<String> = wrong.into_iter().map(|(_, msg)| msg).collect();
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
fn walls_cut_by_a_slanting_plane_inset_to_what_lies_the_distance_inside() {
    let (r, turn) = (40.0, 240.0f64.to_radians());
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: turn };
    let wall = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 80.0).unwrap();
    let at = |z: f64| Vec3::new(r * (0.5 * turn).det_cos(), r * (0.5 * turn).det_sin(), z);
    let planes = [(46.0f64, 0.15f64), (40.0, -0.3), (50.0, 0.05)];
    let wall_ref = &wall;
    let at_ref = &at;
    let trimmed: Vec<Body> = std::thread::scope(|scope| {
        let handles: Vec<_> = planes
            .into_iter()
            .map(|(mid, slope)| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, move || {
                        let x = Vec3::new(1.0, 0.0, slope).normalized().unwrap();
                        let plane = Plane { origin: Vec3::new(0.0, 0.0, mid), x, y: Vec3::new(0.0, 1.0, 0.0) };
                        trim_keep(wall_ref, &SplitTool::Plane(plane), TrimKeep::Side(at_ref(1.0))).unwrap()
                    })
                    .unwrap()
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let distances = [0.3_f64, 0.69, 1.7, 3.5, 6.0, 9.2, 13.9, 17.0];
    let mut jobs: Vec<(usize, f64)> = Vec::with_capacity(planes.len() * distances.len());
    for pi in 0..planes.len() {
        for &d in &distances {
            jobs.push((pi, d));
        }
    }
    let wrong = std::sync::Mutex::new(Vec::<(usize, String)>::new());
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let ji = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(pi, d)) = jobs.get(ji) else { break };
                            let (mid, slope) = planes[pi];
                            let body = &trimmed[pi];
                            let fit = (d * 1e-2f64).min(1e-2);
                            let want = slanted_inset(r, r * turn, mid, slope, d);
                            let keep = at(0.5 * (mid - 0.5 * r * slope));
                            match inset_face(body, 0, d, &[keep], fit).map(|cut| area(&cut)) {
                                Ok(got) if (got - want).abs() < fit * 450.0 => {}
                                got => wrong.lock().unwrap().push((ji, format!("{mid} + {slope} x, {d} mm: {got:?} vs {want}"))),
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
    let mut wrong = wrong.into_inner().unwrap();
    wrong.sort_by_key(|(ji, _)| *ji);
    let wrong: Vec<String> = wrong.into_iter().map(|(_, msg)| msg).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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

/// The report's front notch is (-30, 0), (-26, 2), (-27, 0) on a radius-50
/// quarter wall, height 38. Unroll by s = 50 asin(y/50): its tip is at
/// c = -50 asin(26/50). For d = 13 or 14 only the tip's radius-d disc reaches
/// the inset rectangle [a, -a] × [d, 38-d], a = -25π/2+d. With q = a-c and
/// h = d-2 its overlap has area ∫[q, sqrt(d²-h²)] (sqrt(d²-t²)-h) dt.
/// Subtract this from (25π-2d)(38-2d): about 623.218 and 499.676 mm².
#[test]
fn a_leaning_notch_keeps_the_part_of_its_corner_arc_on_the_cylinder() {
    for side in [1.0, -1.0] {
        let arc = Seg2::Arc { center: Vec2::ZERO, radius: 50.0, start: -PI / 4.0, sweep: PI / 2.0 };
        let wall = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 38.0).unwrap_or_else(|e| panic!("wall {side}: {e}"));
        let front = Plane { origin: Vec3::new(50.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let mut corners = [(-40.0 * side, -5.0), (-26.0 * side, 2.0), (-29.5 * side, -5.0)];
        if side < 0.0 {
            corners.reverse();
        }
        let [a, b, c] = corners.map(|(x, y)| Vec2::new(x, y));
        let tool = SplitTool::Curves {
            plane: front,
            curves: vec![vec![Seg2::Line { a, b }, Seg2::Line { a: b, b: c }]],
            along: None,
            one_curve: Vec::new(),
        };
        let keep = Vec3::new(50.0, 0.0, 19.0);
        let notched = trim_keep(&wall, &tool, TrimKeep::Side(keep)).unwrap_or_else(|e| panic!("notch {side}: {e}"));
        for d in [13.0, 14.0] {
            let q = -12.5 * PI + d + 50.0 * (26.0 / 50.0f64).det_asin();
            let h = d - 2.0;
            let m = (d * d - h * h).sqrt();
            let primitive = |t: f64| 0.5 * (t * (d * d - t * t).sqrt() + d * d * (t / d).det_asin()) - h * t;
            let want = (25.0 * PI - 2.0 * d) * (38.0 - 2.0 * d) - (primitive(m) - primitive(q));
            let cut = inset_face(&notched, 0, d, &[keep], TOL).unwrap_or_else(|e| panic!("notch {side}, inset {d}: {e}"));
            // The fitted boundary is within TOL of the exact arc: its ~130 mm perimeter
            // permits under 0.002 mm² of area error, including the projected trim's fit.
            assert!((area(&cut) - want).abs() < 0.002, "notch {side}, inset {d}: {} vs {want}", area(&cut));
        }
    }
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
fn a_bent_sheet_insets_to_the_smaller_rectangle_however_far_it_bends() {
    let angles = [60.0f64, 85.0, 89.0, 91.0, 95.0, 120.0, 150.0, 180.0];
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(angles.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let wrong = &wrong;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&degrees) = angles.get(idx) else { break };
                            let (body, keep) = bent(30.0, degrees.to_radians());
                            let want = (56.0 + 5.0 * degrees.to_radians()) * 16.0;
                            match inset_face(&body, 0, 2.0, &[keep], TOL).map(|c| (area(&c), c.face_count())) {
                                Ok((got, 3)) if (got - want).abs() < 1e-3 => {}
                                got => wrong.lock().unwrap().push(format!("{degrees}: {got:?} vs {want}")),
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A notch nearer than the distance to an edge two faces share: the round about its corner goes on
/// across that edge, which is not supported yet, so it is refused, never the notch left out. The
/// 25 x 20 plate split at x = 20, a notch 4 deep (or 12) from x = 23 to 24, inset 4; the 40 x 20
/// one with a notch 4 deep from 12 to 15, inset 6.
#[test]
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
    let cases = [
        (vec![(20.0, 0.0), (22.0, 4.0), (24.0, 0.0)], 4.0),
        (vec![(18.0, 0.0), (23.0, 6.0), (23.5, 0.0)], 4.0),
        (vec![(22.0, 0.0), (20.5, 7.0), (24.0, 0.0)], 3.0),
        (vec![(23.0, 0.0), (21.0, 5.0), (22.0, 9.0), (24.0, 0.0)], 4.0),
        (vec![(10.0, 0.0), (12.0, 3.0), (13.0, 0.0)], 5.0),
        (vec![(3.0, 0.0), (1.5, 6.0), (4.0, 0.0)], 5.0),
    ];
    let total = cases.len() + 1;
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(total).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let cases = &cases;
                let next = &next;
                let wrong = &wrong;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx >= total {
                                break;
                            }
                            if idx == 0 {
                                let cut =
                                    inset_face(&sheet(&plate(&[(23.0, 0.0), (23.0, 4.0), (24.0, 4.0), (24.0, 0.0)]), vec![]), 0, 4.0, &[keep], TOL)
                                        .unwrap();
                                let want = 204.0 - (8.0 * PI / 3.0 - 2.0 * 3f64.sqrt());
                                assert!((area(&cut) - want).abs() < 1e-3, "{} vs {want}", area(&cut));
                            } else {
                                let (notch, d) = &cases[idx - 1];
                                let outline = plate(notch);
                                let want = grid_inset(std::slice::from_ref(&outline), *d, (14.003, 13.007), 0.02);
                                match inset_face(&sheet(&outline, vec![]), 0, *d, &[Vec3::new(14.0, 13.0, 0.0)], TOL).map(|c| area(&c)) {
                                    Ok(got) if (got - want).abs() < 0.3 => {}
                                    got => wrong.lock().unwrap().push(format!("{notch:?} at {d}: {got:?} vs {want}")),
                                }
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
    let wrong = wrong.into_inner().unwrap();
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
fn a_point_near_the_limit_is_measured_along_a_curved_face() {
    let tube = extrude_sheet(&Plane::XY, &[Loop2::circle(Vec2::ZERO, 100.0).segs], 0.0, 20.0).unwrap();
    let keep = [Vec3::new(100.0, 0.0, 10.0)];
    // The offsets of a 628 mm rim are fitted a little past TOL; two of them within `fit` move the
    // band's area by 0.13 at most.
    let fit = 1e-4;
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: 20.0, start: 0.0, sweep: PI / 2.0 };
    let wall = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 20.0).unwrap();
    let at = |along: f64| Vec3::new(20.0 * (along / 20.0).det_cos(), 20.0 * (along / 20.0).det_sin(), 10.0);
    assert!(at(2.0005).dist(at(0.0)) < 2.0);
    let p_in = at(2.0005);
    let p_out = at(1.9995);
    std::thread::scope(|scope| {
        let tube = &tube;
        let wall = &wall;
        let h1 = std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, move || {
                let e = inset_face(tube, 0, 10.005, &keep, fit).unwrap_err();
                assert!(e.to_string().contains("reach the face's edges"), "{e}");
            })
            .unwrap();
        let h2 = std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, move || {
                let cut = inset_face(tube, 0, 9.99, &keep, fit).unwrap();
                let want = 200.0 * PI * 0.02;
                assert!((area(&cut) - want).abs() < 2.0 * 200.0 * PI * fit, "{} vs {want}", area(&cut));
            })
            .unwrap();
        let h3 = std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, move || {
                let cut = inset_face(wall, 0, 2.0, &[p_in], TOL).unwrap();
                let want = (10.0 * PI - 4.0) * 16.0;
                assert!((area(&cut) - want).abs() < 1e-3, "{} vs {want}", area(&cut));
            })
            .unwrap();
        let h4 = std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, move || {
                let e = inset_face(wall, 0, 2.0, &[p_out], TOL).unwrap_err();
                assert!(e.to_string().contains("reach the face's edges"), "{e}");
            })
            .unwrap();
        for h in [h1, h2, h3, h4] {
            h.join().unwrap();
        }
    });
}

/// The two checks that accept an inset, on the record of a 40 × 20 rectangle and its inset by 5.
fn checked(r: &solidcore_record::brep::Brep, cut: &solidcore_record::brep::Brep) -> [Result<()>; 2] {
    [crate::inset::keeps_inside(r, 50.0, &[Vec3::new(20.0, 10.0, 0.0)], 5.0, None, &[]), placed(r, cut)]
}

fn placed(r: &solidcore_record::brep::Brep, cut: &solidcore_record::brep::Brep) -> Result<()> {
    let plate = sheet(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)], vec![]);
    crate::inset::lies_the_distance_inside(r, &plate, cut, 5.0, TOL, &[])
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
    let made = placed(body.record(), &no_middle);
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
    let batch_size = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4);
    let mut polls = 1u64;
    let mut cancelled = 0;
    loop {
        let mut batch = Vec::with_capacity(batch_size);
        for _ in 0..batch_size {
            batch.push(polls);
            polls += (polls / 4).max(1);
        }
        let results: Vec<(u64, Result<Body>, bool)> = std::thread::scope(|scope| {
            let body = &body;
            let handles: Vec<_> = batch
                .into_iter()
                .map(|p| {
                    std::thread::Builder::new()
                        .stack_size(16 * 1024 * 1024)
                        .spawn_scoped(scope, move || {
                            let (made, stopped) = solidcraft_smlib::stop::within_polls(p, || inset_face(body, 0, 2.0, &[on], TOL));
                            (p, made, stopped)
                        })
                        .unwrap()
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mut done = false;
        for (p, made, stopped) in results {
            if !stopped {
                assert!(made.is_ok(), "{:?}", made.err());
                done = true;
                break;
            }
            assert!(matches!(made, Err(KernelError::Stopped(_))), "at check {p}: {:?}", made.map(|b| b.face_count()));
            cancelled += 1;
        }
        if done {
            break;
        }
    }
    assert!(cancelled > 5, "{cancelled}");
}
