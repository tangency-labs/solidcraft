//! A loft along a centerline (#20229), checked against analytic solids: equal circles along a
//! quarter and a half circle make that part of a torus, a straight centerline leaves the plain
//! loft, and a centerline the loft cannot follow is refused.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;

use solidcore_record::{Loop2, Plane, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::{KernelError, PathSeg, loft, loft_along_centerline, measure};

/// The radius of the bends.
const R: f64 = 20.0;

fn circle(r: f64) -> Loop2 {
    Loop2::circle(Vec2::ZERO, r)
}

/// A sketch plane standing on the XY plane at `origin`, its x along `x` and its y up.
fn standing(origin: Vec3, x: Vec3) -> Plane {
    Plane { origin, x, y: Vec3::Z }
}

/// The arc of radius [`R`] about the z axis from `(R, 0, 0)`, turning by `angle`.
fn bend(angle: f64) -> Vec<PathSeg> {
    vec![PathSeg::Arc { a: Vec3::new(R, 0.0, 0.0), center: Vec3::ZERO, axis: Vec3::Z, angle }]
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs()
}

/// How far `p` is from the nearest face's surface of the body.
fn off(b: &crate::Body, p: Vec3) -> f64 {
    b.record()
        .faces
        .iter()
        .filter_map(|f| {
            let s = solidcore_ops::eval_surface::ExactSurface::new(&f.surface).ok()?;
            let uv = s.project(p, None, f64::INFINITY)?;
            Some(s.point(uv)?.dist(p))
        })
        .fold(f64::INFINITY, f64::min)
}

/// Circles of radius 5 at the two ends of a quarter circle of radius 20, each square to it:
/// every section between is the same circle square to the centerline, so the solid is a
/// quarter of the torus, `pi r^2 * (pi R / 2) = 250 pi^2` (to the accuracy of its fitted
/// circles), and the torus's outermost point halfway round is on it.
#[test]
fn equal_circles_along_a_quarter_circle_make_a_quarter_torus() {
    let sections = [(standing(Vec3::new(R, 0.0, 0.0), Vec3::X), circle(5.0)), (standing(Vec3::new(0.0, R, 0.0), Vec3::Y), circle(5.0))];
    let b = loft_along_centerline(&sections, &bend(PI / 2.0), false).unwrap();
    let m = measure(&b).unwrap();
    assert!(close(m.volume, 250.0 * PI * PI, 1e-3), "volume {} vs {}", m.volume, 250.0 * PI * PI);
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let d = off(&b, Vec3::new((R + 5.0) * s, (R + 5.0) * s, 0.0));
    assert!(d <= 1e-3, "{d}");
}

/// A U bend: both circles are drawn on the same plane, 40 apart, and the centerline is the
/// half circle between their middles. In space the two sections face opposite ways along the
/// centerline; paired along the straightened centerline they make half of the torus,
/// `pi r^2 * pi R = 500 pi^2`. The plain loft refuses these sections: they span no volume.
#[test]
fn circles_on_one_plane_joined_by_a_half_circle_make_half_a_torus() {
    let sections = [(standing(Vec3::new(R, 0.0, 0.0), Vec3::X), circle(5.0)), (standing(Vec3::new(-R, 0.0, 0.0), Vec3::X), circle(5.0))];
    assert!(loft(&sections).is_err());
    let b = loft_along_centerline(&sections, &bend(PI), false).unwrap();
    let m = measure(&b).unwrap();
    assert!(close(m.volume, 500.0 * PI * PI, 1e-3), "volume {} vs {}", m.volume, 500.0 * PI * PI);
    // The top of the bend, the farthest point from both sections.
    let d = off(&b, Vec3::new(0.0, R + 5.0, 0.0));
    assert!(d <= 1e-3, "{d}");
}

/// A straight centerline never turns the sections, so the loft is the plain loft: a cone
/// frustum between circles of radius 10 and 5, 40 apart, `pi h (r0^2 + r0 r1 + r1^2) / 3`. The
/// centerline runs beside the circles' middles and on past both sections.
#[test]
fn a_straight_centerline_leaves_the_plain_loft() {
    let at = |z: f64| Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y };
    let sections = [(at(0.0), circle(10.0)), (at(40.0), circle(5.0))];
    let line = [PathSeg::Line { a: Vec3::new(3.0, 0.0, -5.0), b: Vec3::new(3.0, 0.0, 50.0) }];
    let m = measure(&loft_along_centerline(&sections, &line, false).unwrap()).unwrap();
    let plain = measure(&loft(&sections).unwrap()).unwrap();
    let cone = PI * 40.0 * 175.0 / 3.0;
    assert!(close(m.volume, cone, 1e-3), "volume {} vs {cone}", m.volume);
    assert!(close(m.volume, plain.volume, 1e-6), "{} vs the plain loft's {}", m.volume, plain.volume);
}

/// Refused, saying why: a centerline that stops short of the last section's plane, one with a
/// corner, and one with a spline in it.
#[test]
fn a_centerline_the_loft_cannot_follow_is_refused() {
    let sections = [(standing(Vec3::new(R, 0.0, 0.0), Vec3::X), circle(5.0)), (standing(Vec3::new(0.0, R, 0.0), Vec3::Y), circle(5.0))];
    let said = |centerline: &[PathSeg]| match loft_along_centerline(&sections, centerline, false) {
        Err(KernelError::Invalid(why)) => why,
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("the loft was built"),
    };
    let short = said(&bend(1.0));
    assert!(short.contains("does not reach a section's plane"), "{short}");
    let corner = Vec3::new(R, R, 0.0);
    let cornered = said(&[PathSeg::Line { a: Vec3::new(R, 0.0, 0.0), b: corner }, PathSeg::Line { a: corner, b: Vec3::new(0.0, R, 0.0) }]);
    assert!(cornered.contains("a centerline with a corner"), "{cornered}");
    let spline = Seg2::Line { a: Vec2::ZERO, b: Vec2::new(1.0, 0.0) };
    let splined = said(&[PathSeg::Curve { plane: Plane::XY, seg: spline }]);
    assert!(splined.contains("a spline in a loft's centerline"), "{splined}");
}

// In section coordinates the inlet's first corner (-4,-2) goes to (3,-3) at the outlet,
// instead of (-3,-3). Halfway round, the frame is at 45 degrees and their mean is
// (-0.5,-2.5), hence radius 19.5. Query the same exact edge at all three points.
fn duct_section(x: Vec3, w: f64, h: f64) -> (Plane, Loop2) {
    let corners = [Vec2::new(-w, -h), Vec2::new(w, -h), Vec2::new(w, h), Vec2::new(-w, h)];
    let segs = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect();
    (standing(x * R, x), Loop2 { segs })
}

fn same_edge(body: &crate::Body, points: [Vec3; 3]) -> bool {
    let [a, b, c] = points.map(|p| body.edges_within(p, 1e-4).unwrap());
    a.iter().any(|(i, _)| b.iter().any(|(j, _)| j == i) && c.iter().any(|(j, _)| j == i))
}

#[test]
fn a_connector_turns_the_duct_while_the_centerline_carries_its_sections() {
    let sections = [duct_section(Vec3::X, 4.0, 2.0), duct_section(Vec3::Y, 3.0, 3.0)];
    let path = bend(PI / 2.0);
    let point = |piece| crate::LoftPoint { piece, fraction: 0.0 };
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let first = Vec3::new(16.0, 0.0, -2.0);
    let through = |r| [first, Vec3::new(r * s, r * s, -2.5), Vec3::new(0.0, 2.0 * r - 16.0, -3.0)];
    let plain = loft_along_centerline(&sections, &path, false).unwrap();
    assert!(same_edge(&plain, through(16.5)));
    assert!(!same_edge(&plain, through(19.5)));
    for reverse in [false, true] {
        let mut given = sections.clone();
        let mut pair = vec![point(0), point(1)];
        if reverse {
            given.reverse();
            pair.reverse();
        }
        let solid = crate::loft_along_centerline_connected(&given, &path, false, &[false; 8], &[pair]).unwrap();
        let walls = crate::walls_of_loft(&solid, crate::remove_faces).unwrap();
        assert!(solid.is_manifold_solid().unwrap());
        assert!(!walls.is_manifold_solid().unwrap());
        for body in [&solid, &walls] {
            assert!(same_edge(body, through(19.5)));
            assert!(!same_edge(body, through(16.5)));
        }
        // Only the two caps, 8 × 4 and 6 × 6, distinguish their surface areas.
        assert!((measure(&solid).unwrap().area - measure(&walls).unwrap().area - 68.0).abs() < 1e-5);
    }
}

#[test]
fn the_middle_connector_point_sets_the_actual_section_on_a_bend() {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let sections = [duct_section(Vec3::X, 4.0, 2.0), duct_section(Vec3::new(s, s, 0.0), 3.0, 3.0), duct_section(Vec3::Y, 4.0, 2.0)];
    let path = bend(PI / 2.0);
    let pair = [0, 1, 0].map(|piece| crate::LoftPoint { piece, fraction: 0.0 });
    let b = crate::loft_along_centerline_connected(&sections, &path, false, &[false; 12], &[pair.to_vec()]).unwrap();
    assert!(same_edge(&b, [Vec3::new(16.0, 0.0, -2.0), Vec3::new(23.0 * s, 23.0 * s, -3.0), Vec3::new(0.0, 16.0, -2.0)]));
}
