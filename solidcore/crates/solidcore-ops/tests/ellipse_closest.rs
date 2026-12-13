//! The closest points of an ellipse record and a point, a segment, an arc, a plane or another
//! ellipse, through ops: certified where the method proves them, a range of the ellipse kept to,
//! and a cancelled search stopped.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic
)]

use solidcore_ops::cancel::{within, CancelToken};
use solidcore_ops::curve::{closest_point, closest_point_over, ellipse_closest, EllipseTarget};
use solidcore_ops::Error;
use solidcore_record::brep::{Curve, Frame};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

fn ellipse(origin: [f64; 3], a: f64, b: f64) -> Curve {
    Curve::Ellipse {
        frame: Frame {
            origin,
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radii: [a, b],
    }
}

fn never() -> bool {
    false
}

/// A 5 by 3 ellipse record about (1, 2, 3): from a point inside on the major axis, 1 from the
/// centre, nearest off the axis at b·√(1 − x²/(a² − b²)) = 3·√(15/16) (Eberly's root, global),
/// at the record's parameter. Over [π/2, π], which leaves that foot out, nearest at the end
/// t = π/2 from (10, 2, 3): the squared distance (5·cos t − 9)² + 9·sin² t grows over the range.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed forms and inputs, not ops computing geometry
fn an_ellipse_record_is_nearest_where_eberly_says_and_keeps_to_its_range() {
    let e = ellipse([1.0, 2.0, 3.0], 5.0, 3.0);
    let r = closest_point(&e, [2.0, 2.0, 3.0], 1e-9).unwrap().unwrap();
    assert!(
        (r.distance - 3.0 * (15.0f64 / 16.0).sqrt()).abs() < 1e-12,
        "{r:?}"
    );
    let on = |t: f64| {
        [
            1.0 + 5.0 * cad_geom::det::cos(t),
            2.0 + 3.0 * cad_geom::det::sin(t),
            3.0,
        ]
    };
    let at = on(r.parameter);
    assert!(
        (0..3).all(|k| (at[k] - r.point[k]).abs() < 1e-9),
        "{r:?}: the parameter is the record's"
    );
    let r = closest_point_over(&e, [FRAC_PI_2, PI], [10.0, 2.0, 3.0], 1e-9)
        .unwrap()
        .unwrap();
    assert!((r.distance - 90f64.sqrt()).abs() < 1e-9, "{r:?}");
    assert!((r.parameter - FRAC_PI_2).abs() < 1e-6, "{r:?}");
}

/// On a 1000 by 1 ellipse, a segment from a point 0.01 inside at t = 1.5° to a point 0.001
/// inside at t = −0.35° comes nearest at its deeper end, 0.001 away (both dips fall in one
/// sample step, which a sampled search narrowed the wrong way). Certified.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed forms and inputs, not ops computing geometry
fn a_segment_against_a_long_thin_ellipse_is_certified() {
    let e = ellipse([0.0; 3], 1000.0, 1.0);
    let inside = |deg: f64, depth: f64| {
        let t = deg.to_radians();
        let (x, y) = (1000.0 * cad_geom::det::cos(t), cad_geom::det::sin(t));
        let (nx, ny) = (x / 1e6, y);
        let n = (nx * nx + ny * ny).sqrt();
        [x - depth * nx / n, y - depth * ny / n, 0.0]
    };
    let target = EllipseTarget::Segment {
        start: inside(1.5, 0.01),
        end: inside(-0.35, 0.001),
    };
    let c = ellipse_closest(&e, [0.0, TAU], &target, &never).unwrap();
    assert!(c.certified, "{c:?}");
    assert!((c.distance - 0.001).abs() < 1e-9, "{c:?}");
}

/// Against an arc, a plane and another ellipse. The ellipse 10 by 4 about (5, 0, 0) is 5 from a
/// circle of radius 20 about the origin (at (15, 0, 0)), more from the arc that leaves out
/// 0.05 rad either side of (20, 0, 0); 2 from the plane z = 2; and 10 from itself moved 30
/// along x.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed forms and inputs, not ops computing geometry
fn arcs_planes_and_ellipses() {
    let e = ellipse([5.0, 0.0, 0.0], 10.0, 4.0);
    let circle = EllipseTarget::Arc {
        center: [0.0; 3],
        normal: [0.0, 0.0, 1.0],
        start: [1.0, 0.0, 0.0],
        radius: 20.0,
        angle: TAU,
    };
    let c = ellipse_closest(&e, [0.0, TAU], &circle, &never).unwrap();
    assert!(c.certified && (c.distance - 5.0).abs() < 1e-9, "{c:?}");
    let half: f64 = 0.05;
    let arc = EllipseTarget::Arc {
        center: [0.0; 3],
        normal: [0.0, 0.0, 1.0],
        start: [cad_geom::det::cos(half), cad_geom::det::sin(half), 0.0],
        radius: 20.0,
        angle: TAU - 2.0 * half,
    };
    let c = ellipse_closest(&e, [0.0, TAU], &arc, &never).unwrap();
    assert!(c.certified && c.distance > 5.0 + 1e-3, "{c:?}");
    let plane = EllipseTarget::Plane {
        point: [0.0, 0.0, 2.0],
        normal: [0.0, 0.0, 1.0],
    };
    let c = ellipse_closest(&e, [0.0, TAU], &plane, &never).unwrap();
    assert!(
        c.certified && (c.distance - 2.0).abs() < 1e-12 && c.gap == 0.0,
        "{c:?}"
    );
    let other = EllipseTarget::Ellipse {
        curve: ellipse([35.0, 0.0, 0.0], 10.0, 4.0),
    };
    let c = ellipse_closest(&e, [0.0, TAU], &other, &never).unwrap();
    assert!(c.certified && (c.distance - 10.0).abs() < 1e-9, "{c:?}");
    // Not an ellipse, or a range of more than a turn: refused.
    let line = Curve::Line {
        start: [0.0; 3],
        end: [1.0, 0.0, 0.0],
    };
    assert!(matches!(
        ellipse_closest(&line, [0.0, TAU], &plane, &never),
        Err(Error::Argument)
    ));
    assert!(matches!(
        ellipse_closest(&e, [0.0, 7.0], &plane, &never),
        Err(Error::Argument)
    ));
}

/// A search is stopped by the caller's `cancelled`, and by the token over this thread's ops
/// calls; a closed form has nothing to stop.
#[test]
fn a_cancelled_search_stops() {
    let round = ellipse([0.0; 3], 10.0, 10.0);
    let ring = EllipseTarget::Arc {
        center: [0.0; 3],
        normal: [0.0, 0.0, 1.0],
        start: [1.0, 0.0, 0.0],
        radius: 20.0,
        angle: TAU,
    };
    assert!(matches!(
        ellipse_closest(&round, [0.0, TAU], &ring, &|| true),
        Err(Error::Cancelled)
    ));
    let token = CancelToken::new();
    token.cancel();
    let r = within(&token, || {
        ellipse_closest(&round, [0.0, TAU], &ring, &never)
    });
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    let point = EllipseTarget::Point {
        point: [30.0, 0.0, 0.0],
    };
    assert!(ellipse_closest(&round, [0.0, TAU], &point, &|| true).is_ok());
}
