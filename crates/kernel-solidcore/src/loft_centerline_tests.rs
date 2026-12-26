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

#[test]
fn the_surface_loft_follows_a_bend_without_end_caps() {
    let sections = [(standing(Vec3::new(R, 0.0, 0.0), Vec3::X), circle(5.0)), (standing(Vec3::new(0.0, R, 0.0), Vec3::Y), circle(5.0))];
    let path = bend(PI / 2.0);
    let solid = loft_along_centerline(&sections, &path, false).unwrap();
    let sheet = crate::loft_sheet_along_centerline(&sections, &path, false).unwrap();
    assert!(sheet.is_surface());
    assert!(sheet.open_edge_count().unwrap() >= 2);
    assert_eq!(sheet.face_count() + 2, solid.face_count());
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
