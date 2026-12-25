//! Shells of a ruled loft from a circle to a circle moved sideways, open at both ends, that
//! 0.69.0 builds and main refused (tangency-labs/solidcraft#36906).
//!
//! The wall's offset is cut by the planes of the ends. Its patch runs to the furthest the cut
//! goes, so the cut touches the patch's side, and by symmetry it does so at the wall's joint and
//! half way round, on a knot line. The trace stops on knot lines since #33359: its steps from the
//! last stop were cut where its tangent met the side, half way to the touch each time, and ended
//! up to 1.6e-4 mm short of the joint; and the touch half way round, found 8e-6 to 2.3e-5 mm
//! beside the stop, left a span too short for an edge.
#![allow(clippy::disallowed_methods)] // closed-form oracles, not ops geometry
#![allow(clippy::unwrap_used, clippy::panic)] // test helpers

mod common;

use std::f64::consts::PI;

use common::rel;
use solidcore_ops::sweep::{loft, Curve};
use solidcore_ops::CheckLevel;

/// A circle of radius `a` at the origin to one of radius `b` centred at (`lean`, 0, `height`),
/// its wall `t` thick inside.
#[derive(Debug, Clone, Copy)]
struct Shell {
    a: f64,
    b: f64,
    height: f64,
    lean: f64,
    t: f64,
}

/// The wall's volume. The plane touching the loft's wall along the ruling at the angle `q` meets
/// the height `z` in the line at the distance `h = c cos q + r` from the axis, with the circle's
/// centre `c` and radius `r` there, and leans by `g = dh/dz`, which is the same at every height.
/// Moved in by `t`, that line moves by `t sqrt(1 + g^2)`. The inside at `z` is what those lines
/// bound: its area is half the integral of `h^2 - h'^2` (it is convex while `h + h'' > 0`), and
/// the area is a quadratic in `z`, which Simpson's rule sums exactly.
fn volume(s: Shell) -> f64 {
    let (lean, taper) = (s.lean / s.height, (s.b - s.a) / s.height);
    let steps = 4000_u32;
    let ring = |z: f64| {
        let (c, r) = (lean * z, s.a + taper * z);
        let mut inside = 0.0;
        for i in 0..steps {
            let (sin, cos) = (2.0 * PI * f64::from(i) / f64::from(steps)).sin_cos();
            let g = lean * cos + taper;
            let slant = (1.0 + g * g).sqrt();
            // `slant` and its first two derivatives in `q`
            let d1 = -g * lean * sin / slant;
            let d2 = ((lean * sin).powi(2) - g * lean * cos) / slant - d1 * d1 / slant;
            let h = c * cos + r - s.t * slant;
            let h1 = -c * sin - s.t * d1;
            let h2 = -c * cos - s.t * d2;
            assert!(h + h2 > 0.0, "{s:?}: the inside folds");
            inside += 0.5 * (h * h - h1 * h1) * 2.0 * PI / f64::from(steps);
        }
        PI * r * r - inside
    };
    (ring(0.0) + 4.0 * ring(0.5 * s.height) + ring(s.height)) * s.height / 6.0
}

#[track_caller]
fn builds(a: f64, b: f64, height: f64, lean: f64, t: f64) {
    let shell = Shell {
        a,
        b,
        height,
        lean,
        t,
    };
    let circle = |x: f64, z: f64, radius: f64| {
        vec![Curve::Arc {
            center: [x, 0.0, z],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius,
            start: 0.0,
            end: 2.0 * PI,
        }]
    };
    let body = loft(&[circle(0.0, 0.0, a), circle(lean, height, b)], 1, true).unwrap();
    let order = body.to_record().unwrap().1;
    let ends =
        [[0.0; 3], [lean, 0.0, height]].map(|p| body.face_at(&order, p, 1e-6).unwrap().unwrap());
    solidcore_ops::shell(&body, &order, &ends, -t).unwrap();
    body.check_solid().unwrap();
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{shell:?}: {report}");
    let (_, order) = body.to_record().unwrap();
    assert_eq!(order.faces.len(), 4, "{shell:?}: two walls and two rings");
    let (got, want) = (body.volume(1e-9).unwrap(), volume(shell));
    assert!(rel(got, want) < 1e-6, "{shell:?}: {got} against {want}");
}

#[test]
fn a_tapered_leaning_loft_is_shelled() {
    builds(10.0, 5.0, 8.0, 3.0, 0.5);
}

#[test]
fn a_slightly_tapered_leaning_loft_is_shelled() {
    builds(10.0, 8.0, 8.0, 3.0, 0.5);
}

#[test]
fn a_leaning_loft_is_shelled_with_a_thick_wall() {
    builds(20.0, 16.0, 16.0, 6.0, 4.0);
}

#[test]
fn a_widening_leaning_loft_is_shelled() {
    builds(30.0, 33.0, 24.0, 9.0, 3.0);
}

/// The touch is found 2.5e-5 mm beside the wall's joint, where the trace ends.
#[test]
fn a_tall_narrowing_loft_is_shelled() {
    builds(49.24, 16.73, 88.66, 0.93, 1.44);
}

/// The cut stays within the tolerance of the side for the last 0.7 mm before the joint.
#[test]
fn a_far_leaning_low_loft_is_shelled_with_a_thin_wall() {
    builds(5.0, 10.0, 3.0, 5.0, 0.1);
}

/// The trace starts at a touch just beside a knot line, on no line of either surface: a stop on
/// that line right after it leaves a span too short for an edge.
#[test]
fn a_tall_leaning_loft_is_shelled_with_walls_of_many_thicknesses() {
    for t in [3.245, 3.525, 3.605, 4.005] {
        builds(34.25, 12.04, 54.94, 14.47, t);
    }
}
