//! Expected values are the closed formulas of each surface's normal, written beside each test.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::disallowed_methods // the closed formulas' angles
)]

use std::f64::consts::{PI, TAU};

use super::*;
use crate::geom::tol::USE_DEFAULT;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::srf_basic::Surface as Net;
use crate::primitive::api_primitives::{create_cone, create_cylinder, create_sphere, create_torus};
use crate::surface::surface::Surface;
use crate::topology::brep::p2::ArenaNotifyState;
use crate::topology::brep::p3::new_brep;
use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
use crate::topology::brep_cache::{arena_identity, CacheObject};
use crate::topology::topology_traverser::Marks;

const TOL: f64 = 1e-5;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn faces(b: &Brep) -> Vec<(FaceId, FaceuseId)> {
    crate::query::api_queries::get_faces(b)
        .unwrap()
        .into_iter()
        .map(|f| (f, fp2::outer_faceuse(b, f).unwrap().unwrap()))
        .collect()
}

fn find(k: &Kernel, b: &mut Brep, pull: Vec3, degrees: f64) -> Isoclines {
    let faces = faces(b);
    let request = Request {
        faces: &faces,
        pull,
        angle: degrees.to_radians(),
        tol: TOL,
    };
    let found = isoclines(k, b, &request).unwrap();
    assert!(found.unclear.is_empty(), "{:?}", found.unclear);
    found
}

/// The closed curves and the open ones.
fn count(found: &Isoclines) -> [usize; 2] {
    let closed = found.curves.iter().filter(|c| c.shape.is_closed()).count();
    [closed, found.curves.len() - closed]
}

/// Each curve's points, `n` of them.
fn along(shape: &Shape, n: usize) -> impl Iterator<Item = Vec3> + '_ {
    (0..=n).map(move |i| shape.at(i as f64 / n as f64))
}

#[track_caller]
fn is_circle(shape: &Shape, centre: Vec3, normal: Vec3, radius: f64) {
    is_circle_within(1e-9, shape, centre, normal, radius);
}

#[track_caller]
fn is_circle_within(near: f64, shape: &Shape, centre: Vec3, normal: Vec3, radius: f64) {
    let Shape::Arc {
        centre: c,
        normal: n,
        start,
        sweep,
    } = shape
    else {
        panic!("{shape:?} is no circle");
    };
    assert!(c.distance(centre) < near, "{c:?} for {centre:?}");
    assert!(n.cross(normal).length() < near, "{n:?}");
    assert!((start.distance(*c) - radius).abs() < near, "{shape:?}");
    assert_eq!(*sweep, TAU, "{shape:?}");
}

/// A ball's normal is its radius: the angle is that of the latitude, whatever the pull and
/// wherever the ball's own seam and poles are.
#[test]
fn a_balls_curve_is_its_circle_of_latitude() {
    let k = &mut Kernel::default();
    let centre = v(3.0, -2.0, 7.0);
    let mut b = create_sphere(k, centre, 10.0).unwrap();
    for pull in [
        v(0.0, 0.0, 1.0),
        v(0.0, 0.0, -1.0),
        v(1.0, 0.0, 0.0),
        v(0.0, 1.0, 0.0),
        v(0.0, -1.0, 0.0),
        v(1.0, 1.0, 0.0),
        v(1.0, 0.0, 1.0),
        v(0.3, -0.5, 0.8),
        // and past the poles so near that they are met but for rounding, and a little beside
        v(1.0, 1e-9, 1e-9),
        v(1.0, 0.0, 1e-6),
        v(1e-7, 0.0, 1.0),
    ] {
        for degrees in [0.0, 30.0, -30.0, 45.0, 3.0, -89.0, 89.5, 1e-3, 1e-7] {
            let found = find(k, &mut b, pull, degrees);
            assert_eq!(count(&found), [1, 0], "{pull:?} {degrees}: {found:#?}");
            let pull = pull.unitize().unwrap();
            let (sin, cos) = degrees.to_radians().sin_cos();
            // one that passes a pole within a tenth of the tolerance is led through it
            let beside = (0..2)
                .map(|i| f64::from(2 * i - 1) * pull.z - sin)
                .fold(f64::INFINITY, |m, off| m.min(off.abs() * 10.0));
            is_circle_within(
                if beside < 1e-6 { 1e-9 + beside } else { 1e-9 },
                &found.curves[0].shape,
                centre + pull * (10.0 * sin),
                pull,
                10.0 * cos,
            );
        }
    }
}

/// The issue's table: a lying cylinder of 20 mm by 40 mm gives two lines, at `z = 10 sin` and
/// `y = +-10 cos`; its flat ends have the angle 0 everywhere and no other.
#[test]
fn a_lying_cylinder_gives_two_lines() {
    let k = &mut Kernel::default();
    let mut b = create_cylinder(k, v(0.0, 0.0, 0.0), 10.0, 40.0).unwrap();
    for (pull, side) in [
        (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)),
        (v(0.0, 1.0, 0.0), v(1.0, 0.0, 0.0)),
        (v(0.6, 0.8, 0.0), v(-0.8, 0.6, 0.0)),
    ] {
        for degrees in [0.0, 30.0, -30.0] {
            let found = find(k, &mut b, pull, degrees);
            assert_eq!(count(&found), [0, 2], "{pull:?} {degrees}: {found:#?}");
            let (sin, cos) = f64::to_radians(degrees).sin_cos();
            for sign in [1.0, -1.0] {
                let foot = pull * (10.0 * sin) + side * (10.0 * cos * sign);
                assert!(
                    found.curves.iter().any(|c| {
                        let [a, b] = c.shape.ends();
                        let up = foot + v(0.0, 0.0, 40.0);
                        matches!(c.shape, Shape::Line { .. })
                            && (a.distance(foot).max(b.distance(up)) < 1e-6
                                || b.distance(foot).max(a.distance(up)) < 1e-6)
                    }),
                    "{foot:?}: {found:#?}"
                );
            }
            let flat = if degrees == 0.0 {
                OnFace::Everywhere
            } else {
                OnFace::Nowhere
            };
            assert_eq!(found.faces.iter().filter(|f| **f == flat).count(), 2);
        }
    }
    // standing: the wall has the angle 0 everywhere, the ends 90 and -90
    let found = find(k, &mut b, v(0.0, 0.0, 1.0), 0.0);
    assert!(found.curves.is_empty(), "{found:#?}");
    assert_eq!(
        found
            .faces
            .iter()
            .filter(|f| **f == OnFace::Everywhere)
            .count(),
        1
    );
    // leaned by 60 degrees, the normals reach 60 degrees and no more
    let pull = v(60f64.to_radians().sin(), 0.0, 60f64.to_radians().cos());
    let found = find(k, &mut b, pull, 61.0);
    assert!(found.curves.is_empty(), "{found:#?}");
    let found = find(k, &mut b, pull, 59.0);
    assert_eq!(count(&found), [0, 2], "{found:#?}");
}

/// A cone whose walls stand at 30 degrees to its axis has that angle all over them; seen across,
/// its curves are lines.
#[test]
fn a_cone_has_its_angle_everywhere() {
    let k = &mut Kernel::default();
    // from radius 20 to 20 - 20 tan 30 over a height of 20
    let top = 20.0 - 20.0 * 30f64.to_radians().tan();
    let mut b = create_cone(k, v(0.0, 0.0, 0.0), 20.0, top, 20.0).unwrap();
    let found = find(k, &mut b, v(0.0, 0.0, 1.0), 30.0);
    assert!(found.curves.is_empty(), "{found:#?}");
    let of = |w: OnFace| found.faces.iter().filter(|f| **f == w).count();
    assert_eq!([of(OnFace::Everywhere), of(OnFace::Nowhere)], [1, 2]);
    // the normal (cos 30 cos t, cos 30 sin t, sin 30) against x: cos t = sin a / cos 30
    let found = find(k, &mut b, v(1.0, 0.0, 0.0), 40.0);
    let t = (40f64.to_radians().sin() / 30f64.to_radians().cos()).acos();
    assert_eq!(count(&found), [0, 2], "{found:#?}");
    for c in &found.curves {
        let Shape::Line { start, end } = c.shape else {
            panic!("{c:?}")
        };
        for p in [start, end] {
            let r = 20.0 - p.z * 30f64.to_radians().tan();
            assert!((p.x - r * t.cos()).abs() < 1e-6, "{p:?}");
            assert!((p.y.abs() - r * t.sin()).abs() < 1e-6, "{p:?}");
        }
        assert!(((start.z - end.z).abs() - 20.0).abs() < 1e-6);
    }
}

/// The torus `((R + r cos p) cos t, (R + r cos p) sin t, r sin p)` has the normal
/// `(cos p cos t, cos p sin t, sin p)`.
const RING: [f64; 2] = [20.0, 5.0];

fn ring(k: &mut Kernel) -> Brep {
    create_torus(k, v(0.0, 0.0, 0.0), RING[0], RING[1]).unwrap()
}

/// Along its axis a torus gives the two circles where `sin p` is the angle's sine.
#[test]
fn a_lying_ring_gives_two_circles() {
    let k = &mut Kernel::default();
    let mut b = ring(k);
    let up = v(0.0, 0.0, 1.0);
    for degrees in [0.0, 30.0, -30.0, 5.0] {
        let found = find(k, &mut b, up, degrees);
        assert_eq!(count(&found), [2, 0], "{degrees}: {found:#?}");
        let (sin, cos) = f64::to_radians(degrees).sin_cos();
        let mut shapes: Vec<_> = found.curves.iter().map(|c| c.shape.clone()).collect();
        shapes.sort_by(|a, b| a.length().total_cmp(&b.length()));
        is_circle(&shapes[0], up * (5.0 * sin), up, 20.0 - 5.0 * cos);
        is_circle(&shapes[1], up * (5.0 * sin), up, 20.0 + 5.0 * cos);
    }
}

/// Across its axis the angle 0 is met on four circles that cross in four points: the two where
/// `cos t = 0` and the two where `cos p = 0`.
#[test]
fn a_standing_ring_gives_four_circles_that_cross() {
    let k = &mut Kernel::default();
    let mut b = ring(k);
    for (pull, side) in [
        (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)),
        (v(0.0, 1.0, 0.0), v(1.0, 0.0, 0.0)),
        (v(0.6, 0.8, 0.0), v(-0.8, 0.6, 0.0)),
    ] {
        let found = find(k, &mut b, pull, 0.0);
        assert_eq!(count(&found), [4, 0], "{pull:?}: {found:#?}");
        let mut shapes: Vec<_> = found.curves.iter().map(|c| c.shape.clone()).collect();
        shapes.sort_by(|a, b| a.length().total_cmp(&b.length()));
        shapes[..2].sort_by(|a, b| {
            let at = |s: &Shape| (s.at(0.0) + s.at(0.5)).dot(side);
            at(a).total_cmp(&at(b))
        });
        shapes[2..].sort_by(|a, b| a.at(0.0).z.total_cmp(&b.at(0.0).z));
        is_circle(&shapes[0], side * -20.0, pull, 5.0);
        is_circle(&shapes[1], side * 20.0, pull, 5.0);
        let up = v(0.0, 0.0, 1.0);
        is_circle(&shapes[2], up * -5.0, up, 20.0);
        is_circle(&shapes[3], up * 5.0, up, 20.0);
    }
}

/// At any other angle `s` across the axis there are two closed curves, `cos p cos t = sin s`, one
/// round the outer side and one round the inner side; their lengths come from the formula.
#[test]
fn a_standing_ring_gives_two_closed_splines() {
    let k = &mut Kernel::default();
    let mut b = ring(k);
    let [major, minor] = RING;
    for degrees in [30.0, -30.0, 5.0, 0.1, 80.0] {
        let sine = f64::to_radians(degrees).sin();
        let found = find(k, &mut b, v(1.0, 0.0, 0.0), degrees);
        assert_eq!(count(&found), [2, 0], "{degrees}: {found:#?}");
        // the length on the outer (`cos p > 0`) or the inner side, over p from -m to m
        let m = sine.abs().acos();
        let length = |outer: f64| {
            const N: usize = 400_000;
            let at = |i: usize| {
                // bunched to the ends, where t turns fast
                let p = m * (PI * (i as f64 / N as f64 - 0.5)).sin();
                let t = (sine.abs() / p.cos()).min(1.0).acos();
                let r = major + minor * p.cos() * outer;
                [r * t.cos(), r * t.sin(), minor * p.sin()]
            };
            let step = |i| v3(at(i)).distance(v3(at(i + 1)));
            2.0 * (0..N).map(step).sum::<f64>()
        };
        let mut lengths: Vec<_> = found.curves.iter().map(|c| c.shape.length()).collect();
        lengths.sort_by(f64::total_cmp);
        for (have, want) in lengths.iter().zip([length(-1.0), length(1.0)]) {
            assert!((have - want).abs() < 1e-3, "{degrees}: {have} for {want}");
        }
        for p in found.curves.iter().flat_map(|c| along(&c.shape, 997)) {
            let rho = p.x.hypot(p.y);
            let out = (rho - major).hypot(p.z);
            assert!((out - minor).abs() < 1e-5, "{p:?} is off the ring");
            let normal = (rho - major) / out * p.x / rho;
            let off = (normal.asin().to_degrees() - degrees).abs();
            assert!(off < 0.01, "{degrees}: {p:?} is off by {off}");
        }
    }
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::from_array(p)
}

/// The sheet `z = h(x, y)` over the square of half side `a`, `h` a polynomial of degree 4 at most
/// in each: its control points by interpolation.
fn sheet(k: &mut Kernel, a: f64, spans: usize, h: impl Fn(f64, f64) -> f64) -> Brep {
    sheet_in(k, [Vec3::X, Vec3::Y, Vec3::Z], a, spans, h)
}

/// [`sheet`] with its x, y and z along the unit vectors `axes`.
fn sheet_in(
    k: &mut Kernel,
    axes: [Vec3; 3],
    a: f64,
    spans: usize,
    h: impl Fn(f64, f64) -> f64,
) -> Brep {
    // Bezier coefficients of a quartic from its values at 0, 1/4, .. 1
    let fit = |f: &dyn Fn(f64) -> f64| -> [f64; 5] {
        let y: Vec<f64> = (0..5).map(|i| f(f64::from(i) / 4.0)).collect();
        [
            y[0],
            (-13.0 * y[0] + 48.0 * y[1] - 36.0 * y[2] + 16.0 * y[3] - 3.0 * y[4]) / 12.0,
            (13.0 * y[0] - 64.0 * y[1] + 120.0 * y[2] - 64.0 * y[3] + 13.0 * y[4]) / 18.0,
            (-3.0 * y[0] + 16.0 * y[1] - 36.0 * y[2] + 48.0 * y[3] - 13.0 * y[4]) / 12.0,
            y[4],
        ]
    };
    let n = 4 * spans + 1;
    let mut rows = vec![vec![CPoint::new(0.0, 0.0, 0.0, NOW); n]; n];
    let side = 2.0 * a / spans as f64;
    for i in 0..spans {
        for j in 0..spans {
            let (x0, y0) = (-a + side * i as f64, -a + side * j as f64);
            let columns: Vec<[f64; 5]> = (0..5)
                .map(|c| {
                    let y = y0 + side * f64::from(c) / 4.0;
                    fit(&|t| h(x0 + side * t, y))
                })
                .collect();
            for p in 0..5 {
                let net = fit(&|t| columns[(t * 4.0).round() as usize][p]);
                for (q, z) in net.iter().enumerate() {
                    let (x, y) = (x0 + side * p as f64 / 4.0, y0 + side * q as f64 / 4.0);
                    let at = axes[0] * x + axes[1] * y + axes[2] * *z;
                    rows[4 * i + p][4 * j + q] = CPoint::new(at.x, at.y, at.z, NOW);
                }
            }
        }
    }
    let mut knots = vec![-a; 5];
    for i in 1..spans {
        knots.extend([-a + side * i as f64; 4]);
    }
    knots.extend([a; 5]);
    let net = Net::new(rows, 4, 4, knots.clone(), knots).unwrap();
    let surface = BSplineSurface::from_gw_nurb(&net);
    sheet_of(k, surface.into())
}

fn sheet_of(k: &mut Kernel, surface: Surface) -> Brep {
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
    let whole = surface.natural_uv_domain_with_nurb(k).unwrap();
    let mut state = ArenaNotifyState::new(&b);
    let mut env = state.env(None);
    let mut marks = Marks::default();
    let keys = |f| arena_identity(CacheObject::Face(f));
    let mut fenv = FaceBuildEnv {
        env: &mut env,
        marks: &mut marks,
        this_face: &keys,
    };
    create_face_from_surface(k, &mut b, Some(surface), &whole, &mut fenv).unwrap();
    b
}

/// A bowl `z = (x^2 + y^2) / 40` has the angle where its slope `r / 20` is its cotangent: a circle
/// inside the square, four arcs where it runs out over the sides.
#[test]
fn a_bowls_curves_are_circles_and_arcs() {
    let k = &mut Kernel::default();
    for spans in [1, 3] {
        let mut b = sheet(k, 10.0, spans, |x, y| (x * x + y * y) / 40.0);
        for r in [8.0, 1.0, 0.01] {
            let found = find(
                k,
                &mut b,
                v(0.0, 0.0, 1.0),
                f64::atan2(20.0, r).to_degrees(),
            );
            assert_eq!(count(&found), [1, 0], "{spans} {r}: {found:#?}");
            is_circle(
                &found.curves[0].shape,
                v(0.0, 0.0, r * r / 40.0),
                v(0.0, 0.0, 1.0),
                r,
            );
        }
        let r = 12.0;
        let found = find(
            k,
            &mut b,
            v(0.0, 0.0, 1.0),
            f64::atan2(20.0, r).to_degrees(),
        );
        assert_eq!(count(&found), [0, 4], "{spans}: {found:#?}");
        // each from one side to the next: an angle of 90 - 2 acos(10 / 12) degrees
        let sweep = PI / 2.0 - 2.0 * (10.0_f64 / 12.0).acos();
        for c in &found.curves {
            assert!(matches!(c.shape, Shape::Arc { .. }), "{c:?}");
            assert!((c.shape.length() - r * sweep).abs() < 1e-4, "{c:?}");
        }
    }
}

/// `z = ((x^2 - 25)^2 + y^2 / 4) / 100` against x is met where `x (x^2 - 25) = 0`: three
/// parabolas side by side. Its two hollows, looked at from above, are small ovals.
#[test]
fn a_sheet_of_two_hollows_gives_every_branch() {
    let k = &mut Kernel::default();
    let h = |x: f64, y: f64| ((x * x - 25.0).powi(2) + y * y / 4.0) / 100.0;
    for spans in [1, 2, 3] {
        let mut b = sheet(k, 8.0, spans, h);
        let found = find(k, &mut b, v(1.0, 0.0, 0.0), 0.0);
        assert_eq!(count(&found), [0, 3], "{spans}: {found:#?}");
        let mut xs: Vec<_> = found.curves.iter().map(|c| c.shape.at(0.5).x).collect();
        xs.sort_by(f64::total_cmp);
        for (c, x) in xs.iter().zip([-5.0, 0.0, 5.0]) {
            assert!((c - x).abs() < 1e-5, "{xs:?}");
        }
        for c in &found.curves {
            for p in along(&c.shape, 50) {
                assert!((p.z - h(p.x, p.y)).abs() < 2e-5, "{p:?}");
                assert!((p.x * (p.x * p.x - 25.0)).abs() < 1e-3, "{p:?}");
            }
            let ends = c.shape.ends().map(|p| p.y.abs());
            assert!(ends.iter().all(|y| (y - 8.0).abs() < 1e-6), "{ends:?}");
        }
        // slopes h_x = x (x^2 - 25) / 25 and h_y = y / 200: |slope| = 0.01 round each still point,
        // the hollows' floors and the saddle's top alike
        let found = find(
            k,
            &mut b,
            v(0.0, 0.0, 1.0),
            f64::atan2(1.0, 0.01).to_degrees(),
        );
        assert_eq!(count(&found), [3, 0], "{spans}: {found:#?}");
        for p in found.curves.iter().flat_map(|c| along(&c.shape, 100)) {
            let slope = (p.x * (p.x * p.x - 25.0) / 25.0).hypot(p.y / 200.0);
            assert!((slope - 0.01).abs() < 1e-4, "{p:?} {slope}");
        }
    }
}

/// Where a sheet is flat over one patch and bends up in the next, the angle holds all over the flat and
/// the curve is its border.
#[test]
fn a_flat_that_bends_up_has_its_border() {
    let k = &mut Kernel::default();
    let mut b = sheet(k, 10.0, 2, |x, _| x.max(0.0).powi(2) / 20.0);
    // against x the flat has the angle 0 all over, and what bends is past it from x = 0 on
    let found = find(k, &mut b, v(1.0, 0.0, 0.0), 0.0);
    assert_eq!(count(&found), [0, 1], "{found:#?}");
    let Shape::Line { start, end } = found.curves[0].shape else {
        panic!("{found:?}")
    };
    assert!(start.x.abs() < 1e-9 && end.x.abs() < 1e-9 && start.z.abs() < 1e-9);
    assert!((start.distance(end) - 20.0).abs() < 1e-6);
    // the bend turns to the slope x / 10
    let found = find(
        k,
        &mut b,
        v(1.0, 0.0, 0.0),
        -f64::atan2(0.5, 1.0).to_degrees(),
    );
    assert_eq!(count(&found), [0, 1], "{found:#?}");
    assert!((found.curves[0].shape.at(0.5).x - 5.0).abs() < 1e-9);
}

/// A bowl that opens along the diagonal of the axes, pulled along it: `z = r^2 / 40` is met where its
/// slope `r / 20` is the angle's cotangent, on one circle, whatever the angle.
#[test]
fn a_bowl_along_the_diagonal_has_its_circle() {
    let k = &mut Kernel::default();
    let up = v(1.0, 1.0, 1.0).unitize().unwrap();
    let x = v(1.0, -1.0, 0.0).unitize().unwrap();
    let mut b = sheet_in(k, [x, up.cross(x), up], 10.0, 1, |x, y| {
        (x * x + y * y) / 40.0
    });
    for sign in [1.0, -1.0] {
        for r in [8.0, 5.0, 2.0] {
            let degrees = f64::atan2(20.0, r).to_degrees();
            let found = find(k, &mut b, up * sign, sign * degrees);
            assert_eq!(count(&found), [1, 0], "{sign} {r}: {found:#?}");
            is_circle(&found.curves[0].shape, up * (r * r / 40.0), up, r);
        }
    }
}

/// Two gutters side by side in one face, `(x + 1/2)^2` left of 0 and `(x - 1/2)^2` right of it, meet in a
/// crease: against x each has the angle 0 on its floor. The slope jumps from 1 to -1 over the
/// crease, past every angle between, which neither side has there.
#[test]
fn a_crease_inside_a_face_hides_no_curve() {
    let k = &mut Kernel::default();
    let mut b = sheet(k, 1.0, 2, |x, _| (x.abs() - 0.5).powi(2));
    assert_eq!(faces(&b).len(), 1);
    // the slope 2 (|x| - 1/2) toward the outside is s where the normal's part along x is
    // -s / sqrt(1 + s^2): on the right at 1/2 + s / 2, on the left at -1/2 + s / 2
    for s in [0.0, 0.4, -0.4] {
        let found = find(k, &mut b, v(1.0, 0.0, 0.0), -f64::atan(s).to_degrees());
        assert_eq!(count(&found), [0, 2], "{s}: {found:#?}");
        let mut xs = Vec::new();
        for c in &found.curves {
            let Shape::Line { start, end } = c.shape else {
                panic!("{c:?}")
            };
            assert!((start.x - end.x).abs() < 1e-9 && (start.distance(end) - 2.0).abs() < 1e-6);
            xs.push(start.x);
        }
        xs.sort_by(f64::total_cmp);
        for (x, want) in xs.iter().zip([-0.5, 0.5]) {
            assert!((x - want - 0.5 * s).abs() < 1e-9, "{s}: {xs:?}");
        }
    }
    // a ridge `z = x^2 / 4 - |x|` has the slope 1 on both sides of its crease and less beyond: one curve
    let mut b = sheet(k, 1.0, 2, |x, _| x * x / 4.0 - x.abs());
    let found = find(k, &mut b, v(0.0, 0.0, 1.0), 45.0);
    assert_eq!(count(&found), [0, 1], "{found:#?}");
    assert!(along(&found.curves[0].shape, 4).all(|p| p.x.abs() < 1e-9 && p.z.abs() < 1e-9));
}

/// A sheet tilted by 1e-10 comes near the angle 0 and has it nowhere: its sides are no curves. One
/// that bends as little has it on the one line where its slope is zero. Where a sheet does bend, a
/// side that misses the angle by as little is the curve, for it is nearer to it than the tolerance.
#[test]
fn a_side_that_only_comes_near_the_angle_is_no_curve() {
    let k = &mut Kernel::default();
    let mut b = sheet(k, 1.0, 1, |x, _| 1e-10 * x);
    let found = find(k, &mut b, v(1.0, 0.0, 0.0), 0.0);
    assert!(found.curves.is_empty(), "{found:#?}");
    assert_eq!(found.faces, [OnFace::Nowhere]);
    let mut b = sheet(k, 1.0, 1, |x, _| 1e-10 * x * x);
    let found = find(k, &mut b, v(1.0, 0.0, 0.0), 0.0);
    assert_eq!(count(&found), [0, 1], "{found:#?}");
    assert!(along(&found.curves[0].shape, 4).all(|p| p.x.abs() < 1e-4));
    // the slope (x + 1) / 10 + 1e-10 is zero 1e-9 outside the side x = -1
    let bent = |x: f64, _| (x + 1.0).powi(2) / 20.0 + 1e-10 * (x + 1.0);
    let mut b = sheet(k, 1.0, 1, bent);
    let found = find(k, &mut b, v(1.0, 0.0, 0.0), 0.0);
    assert_eq!(count(&found), [0, 1], "{found:#?}");
    assert!(along(&found.curves[0].shape, 4).all(|p| (p.x + 1.0).abs() < TOL));
}

/// Two curves that cross at `(c, c)` with a third, a small oval, right beside the crossing. With
/// `X = x - c` and `Y = y - c` the sheet's slope along x is
/// `1000 X Y ((X - a)^2 + (Y - a)^2 - r^2)`: zero on two lines and on the circle of radius r.
#[test]
fn an_oval_beside_a_crossing_is_found() {
    let k = &mut Kernel::default();
    let c = 0.736_933_59;
    for (a, r) in [(0.003, 0.0008), (0.002, 0.0005)] {
        let mut b = sheet(k, 1.0, 1, |x, y| {
            let (x, y) = (x - c, y - c);
            let square = a * a + (y - a).powi(2) - r * r;
            1000.0 * y * (x.powi(4) / 4.0 - 2.0 * a * x.powi(3) / 3.0 + square * x * x / 2.0)
        });
        let faces = faces(&b);
        let request = Request {
            faces: &faces,
            pull: v(1.0, 0.0, 0.0),
            angle: 0.0,
            tol: TOL,
        };
        let found = isoclines(k, &mut b, &request).unwrap();
        assert_eq!(count(&found)[0], 1, "{a}: {found:#?}");
        // The net's own rounding, 1e-12 of its height, moves the two lines by 1e-11 over their
        // distance from the crossing: where that is more than the tolerance the lines may end, and
        // then the place is reported.
        let open: f64 = (found.curves.iter())
            .filter(|c| !c.shape.is_closed())
            .map(|c| c.shape.length())
            .sum();
        let near = |p: Vec3| p.distance(v(c, c, 0.0)) < 1e-3;
        assert!(open > 4.0 - 4e-3, "{a}: {open}");
        assert!(
            open > 4.0 - 1e-5 || !found.unclear.is_empty(),
            "{a}: {open}"
        );
        assert!(
            found.unclear.iter().all(|(_, p)| near(*p)),
            "{a}: {found:#?}"
        );
        for f in &found.curves {
            if f.shape.is_closed() {
                let off = |p: Vec3| (p.x - c - a).hypot(p.y - c - a) - r;
                assert!(along(&f.shape, 100).all(|p| off(p).abs() < TOL), "{f:?}");
                assert!((f.shape.length() - TAU * r).abs() < 1e-4, "{f:?}");
            } else {
                let on = |p: Vec3| (p.x - c).abs().min((p.y - c).abs());
                assert!(along(&f.shape, 100).all(|p| on(p) < TOL), "{f:?}");
            }
        }
    }
}

/// A cancelled call stops, also while it makes its patches and its splines.
#[test]
fn a_cancelled_call_stops() {
    let k = &mut Kernel::default();
    let b = sheet(k, 8.0, 3, |x, y| {
        ((x * x - 25.0).powi(2) + y * y / 4.0) / 100.0
    });
    let surface = b.face(faces(&b)[0].0).unwrap().surface.clone().unwrap();
    let net = with_nurb(k, &surface).unwrap();
    let net = net.as_ref().and_then(|n| n.gw_nurb()).unwrap();
    let whole = [-8.0, 8.0, -8.0, 8.0];
    let field = field::Field::new(k, net, whole, v(1.0, 0.0, 0.0), 0.0).unwrap();
    let got = search::curves(k, &field, (0, whole), 0.1 * TOL).unwrap();
    let mut unclear = Vec::new();
    let traced = shape::Traced::new(k, &field, &got.chains[0], 0.1 * TOL, &mut unclear).unwrap();
    assert!(unclear.is_empty() && traced.len() == 1);
    let mut part = traced[0].arc(&field, traced[0].range()).unwrap();
    let mut stopped = Kernel::default();
    let token = crate::kernel::CancelToken::new();
    token.cancel();
    stopped.set_cancel_token(token);
    assert!(field::Field::new(&stopped, net, whole, v(1.0, 0.0, 0.0), 0.0).is_err());
    assert!(shape::Traced::new(&stopped, &field, &got.chains[0], 0.1 * TOL, &mut unclear).is_err());
    assert!(part.make(&stopped, &field, TOL).is_err());
}

/// On a sheet of hills drawn at random, every change of the angle's side between neighbours of a
/// fine grid has a curve between them: nothing was lost. Every curve is on the sheet and has the
/// angle, read from the sheet's own derivatives.
#[test]
fn no_branch_of_a_hilly_sheet_is_lost() {
    /// The grid's steps each way.
    const G: usize = 180;
    let k = &mut Kernel::default();
    let mut seed = 12_345_u64;
    let mut random = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as f64 / f64::from(1_u32 << 31) - 0.5
    };
    let mut curves = 0;
    for round in 0..4 {
        const N: usize = 9;
        let rows: Vec<Vec<CPoint>> = (0..N)
            .map(|i| {
                (0..N)
                    .map(|j| {
                        let w = if round % 2 == 0 {
                            1.0
                        } else {
                            1.0 + 0.4 * random()
                        };
                        let p = v(
                            5.0 * i as f64 + 1.5 * random(),
                            5.0 * j as f64 + 1.5 * random(),
                            8.0 * random(),
                        ) * w;
                        CPoint::new(p.x, p.y, p.z, if round % 2 == 0 { NOW } else { w })
                    })
                    .collect()
            })
            .collect();
        let mut knots = vec![0.0; 4];
        knots.extend((1..N - 3).map(|i| i as f64));
        knots.extend([(N - 3) as f64; 4]);
        let net = Net::new(rows, 3, 3, knots.clone(), knots).unwrap();
        let surface = Surface::from(BSplineSurface::from_gw_nurb(&net));
        let mut b = sheet_of(k, surface.clone());
        let own = Kernel::default();
        let normal = |u: f64, w: f64| {
            let d = surface
                .evaluate_1st_derivatives(&own, Point2::new(u, w), true, true)
                .unwrap();
            (d.0, d.1.cross(d.2).unitize().unwrap())
        };
        for (pull, degrees) in [
            (v(0.0, 0.0, 1.0), 70.0),
            (v(1.0, 0.0, 0.0), 0.0),
            (v(0.2, 0.9, 0.1), 5.0),
        ] {
            let pull = pull.unitize().unwrap();
            let found = find(k, &mut b, pull, degrees);
            curves += found.curves.len();
            let grid: Vec<Vec<(Vec3, f64)>> = (0..=G)
                .map(|i| {
                    (0..=G)
                        .map(|j| {
                            let at = |i: usize| (N - 3) as f64 * i as f64 / G as f64;
                            let (p, n) = normal(at(i), at(j));
                            (p, n.dot(pull).asin().to_degrees() - degrees)
                        })
                        .collect()
                })
                .collect();
            // the outward side of a sheet is its surface's
            let dots: Vec<Vec3> = (found.curves.iter())
                .flat_map(|c| along(&c.shape, (c.shape.length() / 0.05) as usize + 2))
                .collect();
            let mut changes = 0;
            for i in 0..G {
                for j in 0..G {
                    for (a, b) in [(grid[i][j], grid[i + 1][j]), (grid[i][j], grid[i][j + 1])] {
                        if a.1 * b.1 < 0.0 {
                            changes += 1;
                            let step = a.0.distance(b.0) + 0.05;
                            assert!(
                                dots.iter().any(|d| d.distance(a.0) < step),
                                "round {round}, {pull:?}: no curve near {:?}",
                                a.0
                            );
                        }
                    }
                }
            }
            assert!(changes > 50, "{changes}");
        }
    }
    assert!(curves > 40, "{curves}");
}

/// What is no question is refused.
#[test]
fn a_request_that_means_nothing_is_refused() {
    let k = &mut Kernel::default();
    let mut b = create_sphere(k, v(0.0, 0.0, 0.0), 10.0).unwrap();
    let faces = faces(&b);
    for (pull, angle, tol) in [
        (v(0.0, 0.0, 0.0), 0.0, TOL),
        (v(0.0, 0.0, f64::NAN), 0.0, TOL),
        (v(0.0, 0.0, 1.0), PI / 2.0, TOL),
        (v(0.0, 0.0, 1.0), f64::NAN, TOL),
        (v(0.0, 0.0, 1.0), 0.0, 0.0),
        (v(0.0, 0.0, 1.0), 0.0, f64::INFINITY),
    ] {
        let request = Request {
            faces: &faces,
            pull,
            angle,
            tol,
        };
        assert!(matches!(
            isoclines(k, &mut b, &request),
            Err(SolidError::InvalidInput { .. })
        ));
    }
}

/// Four lines that meet in one point go on straight, and a square of four closes, whichever way
/// round its sides are.
#[test]
fn curves_that_meet_are_one_wire() {
    let line = |a: [f64; 2], b: [f64; 2]| Shape::Line {
        start: v(a[0], a[1], 0.0),
        end: v(b[0], b[1], 0.0),
    };
    let cross = [
        line([0.0, 0.0], [1.0, 0.0]),
        line([0.0, 1.0], [0.0, 0.0]),
        line([0.0, 0.0], [0.0, -1.0]),
        line([0.0, 0.0], [-1.0, 0.0]),
    ];
    let of = |s: &[Shape]| shape::wires(&s.iter().collect::<Vec<_>>(), 1e-6);
    assert_eq!(
        of(&cross),
        [vec![(0, false), (3, true)], vec![(1, true), (2, true)]]
    );
    let square = [
        line([0.0, 0.0], [1.0, 0.0]),
        line([1.0, 1.0], [1.0, 0.0]),
        line([1.0, 1.0], [0.0, 1.0]),
        line([0.0, 0.0], [0.0, 1.0]),
        line([5.0, 0.0], [6.0, 0.0]),
    ];
    let wires = of(&square);
    assert_eq!(wires.len(), 2);
    assert_eq!(wires[1], [(4, true)]);
    assert_eq!(wires[0].len(), 4);
    for (k, &(i, forward)) in wires[0].iter().enumerate() {
        let (j, onward) = wires[0][(k + 1) % 4];
        let end = square[i].ends()[usize::from(forward)];
        assert_eq!(end, square[j].ends()[usize::from(!onward)]);
    }
}

/// Turned round, a curve has the same points the other way.
#[test]
fn a_curve_turned_round_is_the_same_curve() {
    let line = Shape::Line {
        start: v(0.0, 0.0, 0.0),
        end: v(1.0, 2.0, 3.0),
    };
    let arc = Shape::Arc {
        centre: v(1.0, 0.0, 0.0),
        normal: v(0.0, 0.0, 1.0),
        start: v(3.0, 0.0, 0.0),
        sweep: 2.0,
    };
    let spline = Shape::Spline(Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 3.0, 3.0, 3.0, 3.0],
        points: [0.0, 1.0, 2.0, 4.0, 5.0, 7.0]
            .map(|x| v(x, x * x, 1.0))
            .to_vec(),
        closed: false,
    });
    for shape in [line, arc, spline] {
        let turned = shape.reversed();
        assert!((turned.length() - shape.length()).abs() < 1e-12);
        for i in 0..=10 {
            let p = turned.at(f64::from(i) / 10.0);
            assert!(shape.distance(p) < 1e-9, "{shape:?} {i}");
        }
        assert!(turned.ends()[0].distance(shape.ends()[1]) < 1e-12);
        assert!(turned.ends()[1].distance(shape.ends()[0]) < 1e-12);
    }
}
