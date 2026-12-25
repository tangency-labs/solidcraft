//! Shells of a ruled loft from a circle to a smaller one moved sideways, open at both ends, whose
//! wall leans so far over the small end that its rim reaches past the middle
//! (tangency-labs/solidcraft#38524). The hollow comes out beside the middle, so the points of the
//! open end farthest from its edge lie on the rim, which was taken for an end left closed.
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

/// Builds the shell, its circles starting at the angle `seam` from the way the loft leans.
#[track_caller]
fn builds([a, b, height, lean]: [f64; 4], t: f64, seam: f64) {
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
            reference: [seam.cos(), seam.sin(), 0.0],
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
    assert!(report.is_valid(), "{shell:?} from {seam}: {report}");
    let (_, order) = body.to_record().unwrap();
    assert_eq!(
        order.faces.len(),
        4,
        "{shell:?} from {seam}: two walls and two rings"
    );
    let (got, want) = (body.volume(1e-9).unwrap(), volume(shell));
    assert!(
        rel(got, want) < 1e-6,
        "{shell:?} from {seam}: {got} against {want}"
    );
}

/// The rim is 2.57 walls wide where the wall leans over the small end most: 9.6 of its radius of
/// 8.75 at a wall of 3.729. At 3.3561 it stops short of the middle, which was built.
#[test]
fn a_loft_whose_rim_covers_the_middle_of_its_small_end_is_shelled() {
    for t in [3.3561, 3.5425, 3.729, 3.8036] {
        builds([18.21, 8.75, 8.62, 10.99], t, 0.0);
    }
    builds([28.72, 10.86, 12.03, 20.1], 3.75, 0.0);
    builds([22.23, 7.26, 10.29, 11.46], 2.96, 0.0);
}

/// Where the circles start does not matter: the side the wall leans over most is then between two
/// of the points it is measured at.
#[test]
fn a_loft_whose_rim_covers_the_middle_is_shelled_wherever_its_circles_start() {
    for seam in [0.2, 0.9, 2.0] {
        builds([18.21, 8.75, 8.62, 10.99], 3.729, seam);
    }
}
