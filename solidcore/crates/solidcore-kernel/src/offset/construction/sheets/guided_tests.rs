#![allow(clippy::disallowed_methods)] // the tests' closed forms

use core::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

use super::super::tests::quarter_cylinder;
use super::super::{surface_point, WholeBox};
use super::*;
use crate::nurbs::math::{CPoint, NOW};
use crate::offset::construction::distance_along::Stations;
use crate::offset::construction::distance_by_guide::Guide;

/// The quarter circle of radius `r` about the z axis, from x to y.
fn arc(r: f64) -> Guide {
    let w = FRAC_1_SQRT_2;
    let net = vec![
        [r, 0.0, 0.0, 1.0],
        [r * w, r * w, 0.0, w],
        [0.0, r, 0.0, 1.0],
    ];
    Guide::new(&[net], 1e-6).unwrap()
}

fn course(at: &[[f64; 2]], guide: Guide, tol: f64) -> DistanceByGuide {
    DistanceByGuide::new(Stations::new(at, false).unwrap(), guide, 40.0, tol).unwrap()
}

/// The flat `[x0, x1] x [y0, y1]`, its normal up.
fn flat([x0, x1, y0, y1]: [f64; 4]) -> Nurb {
    let net = vec![
        vec![CPoint::new(x0, y0, 0.0, NOW), CPoint::new(x0, y1, 0.0, NOW)],
        vec![CPoint::new(x1, y0, 0.0, NOW), CPoint::new(x1, y1, 0.0, NOW)],
    ];
    let k = |a: f64, b: f64| vec![a, a, b, b];
    Nurb::new(net, 1, 1, k(x0, x1), k(y0, y1)).unwrap()
}

fn proved<'a>(s: &Nurb, by: &'a DistanceByGuide, face: &dyn FaceRegion, tol: f64) -> Proved<'a> {
    let (u, v) = (s.u_knots(), s.v_knots());
    let uv = [u[0], u[u.len() - 1], v[0], v[v.len() - 1]];
    prove_guided(&Kernel::default(), s, by, uv, face, tol).unwrap()
}

fn made(s: &Nurb, guided: &Guided<'_>, tol: f64) -> impl Fn(f64, f64) -> Vec3 {
    let made = certified_offset_guided(&Kernel::default(), s, guided, tol).unwrap();
    assert!(made.bound <= tol, "{} over {tol}", made.bound);
    let net = witness_net(&made.surface).unwrap();
    move |u, v| {
        let [x, y, z] = surface_point(&net, u, v).unwrap();
        Vec3::new(x, y, z)
    }
}

/// A quarter of a cylinder moved by 2 at one side to 5 at the other, along its own round edge: at
/// 21 by 21 places the point at the angle `a` is moved out by `2 + 3 a / (pi / 2)`.
#[test]
fn a_distance_runs_round_a_cylinder_along_its_edge() {
    let s = quarter_cylinder();
    let net = witness_net(&s).unwrap();
    let at = |u: f64, v: f64| {
        let [x, y, z] = surface_point(&net, u, v).unwrap();
        Vec3::new(x, y, z)
    };
    let r = at(0.0, 0.0).x.hypot(at(0.0, 0.0).y);
    // the normal's side, from two steps at the middle
    let (m, h) = (at(0.5, 0.5), 1e-4);
    let n = (at(0.5 + h, 0.5) - m).cross(at(0.5, 0.5 + h) - m);
    let out = n.dot(Vec3::new(m.x, m.y, 0.0)).signum();
    for tol in [1e-3, 1e-6] {
        let by = course(&[[0.0, 2.0 * out], [1.0, 5.0 * out]], arc(r), tol);
        let Proved::Regular(guided) = proved(&s, &by, &WholeBox, tol) else {
            panic!("not regular");
        };
        let moved = made(&s, &guided, tol);
        for i in 0..=20 {
            for j in 0..=20 {
                let (u, v) = (f64::from(i) / 20.0, f64::from(j) / 20.0);
                let p = at(u, v);
                let want = 2.0 + 3.0 * p.y.atan2(p.x) / FRAC_PI_2;
                let to = p + Vec3::new(p.x, p.y, 0.0) * (want / r);
                let gap = (moved(u, v) - to).length();
                assert!(gap <= tol, "({u}, {v}): {gap} off at {tol}");
            }
        }
    }
}

/// The part of a flat between two radii about the origin, for one quarter: the flat under it goes
/// over the origin, the centre of a round guide, where the position is nothing.
struct Ring([f64; 2]);

impl FaceRegion for Ring {
    fn place(&self, [u0, u1, v0, v1]: [f64; 4], _: &Reach) -> Place {
        let Self([least, most]) = *self;
        let near = u0.max(0.0).hypot(v0.max(0.0));
        let far = u1.max(0.0).hypot(v1.max(0.0));
        if far < least || near > most || u1 < 0.0 || v1 < 0.0 {
            Place::Outside
        } else if near >= least && far <= most && u0 >= 0.0 && v0 >= 0.0 {
            Place::Inside
        } else {
            Place::Unknown
        }
    }
    fn needs_reach(&self) -> bool {
        false
    }
    fn contains(&self, u: f64, v: f64) -> bool {
        let r = u.hypot(v);
        let Self([least, most]) = *self;
        u >= 0.0 && v >= 0.0 && r >= least && r <= most
    }
}

/// A flat quarter ring moved up along its middle circle, at 21 by 21 places by the angle's share;
/// the surface under it goes on past the ring on all sides, over the circle's centre too. A ring
/// that comes too near the centre is refused with a place there.
#[test]
fn a_flat_ring_follows_the_circle_and_not_its_centre() {
    let s = flat([-1.0, 14.5, -1.0, 14.5]);
    let tol = 1e-4;
    let by = course(&[[0.0, -1.0], [1.0, 3.0]], arc(10.0), tol);
    let Proved::Regular(guided) = proved(&s, &by, &Ring([4.0, 14.0]), tol) else {
        panic!("not regular");
    };
    let moved = made(&s, &guided, tol);
    for i in 0..=20 {
        for j in 0..=20 {
            let (r, share) = (4.0 + 0.5 * f64::from(i), f64::from(j) / 20.0);
            let a = share * FRAC_PI_2;
            let p = Vec3::new(r * a.cos(), r * a.sin(), 0.0);
            let want = p + Vec3::Z * (4.0 * share - 1.0);
            let gap = (moved(p.x, p.y) - want).length();
            assert!(gap <= tol, "({r}, {share}): {gap} off");
        }
    }
    let Proved::Unclear { at, .. } = proved(&s, &by, &Ring([0.0, 14.0]), tol) else {
        panic!("over the centre");
    };
    assert!(at[0].hypot(at[1]) < 1.0 && at[2] == 0.0, "{at:?}");
}

/// A flat along a spline, `y = x^2 / 20` for `x` from 0 to 12: moved up by 1 to 4 as the share of
/// the arc length `5 (t sqrt(1 + t^2) + asinh t)`, `t = x / 10`, of the point whose normal goes
/// through, at 31 by 9 places up to 3 beside it.
#[test]
fn a_flat_follows_a_spline() {
    struct Beside;
    impl Beside {
        /// `x` of the foot of `(u, v)` and how far beside it that is: the root of
        /// `(u - x) + (v - x^2 / 20) x / 10`, by halving.
        fn foot(u: f64, v: f64) -> (f64, f64) {
            let (mut lo, mut hi) = (-2.0, 14.0);
            for _ in 0..60 {
                let x = 0.5 * (lo + hi);
                if (u - x) + (v - x * x / 20.0) * x / 10.0 > 0.0 {
                    lo = x;
                } else {
                    hi = x;
                }
            }
            (lo, (u - lo).hypot(v - lo * lo / 20.0))
        }
    }
    impl FaceRegion for Beside {
        fn place(&self, [u0, u1, v0, v1]: [f64; 4], _: &Reach) -> Place {
            let (u, v) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
            let half = 0.5 * (u1 - u0).hypot(v1 - v0);
            // square to the curve at its ends, (0, 0) along x and (12, 7.2) along (1, 1.2)
            let ends = u1 < 0.0 || (u0 - 12.0) + 1.2 * (v0 - 7.2) > 0.0;
            // the distance from the curve changes no faster than the point goes
            if ends || Self::foot(u, v).1 > 3.0 + half {
                Place::Outside
            } else {
                Place::Unknown
            }
        }
        fn needs_reach(&self) -> bool {
            false
        }
        fn contains(&self, u: f64, v: f64) -> bool {
            let (x, beside) = Self::foot(u, v);
            (0.0..=12.0).contains(&x) && beside <= 3.0
        }
    }
    let net = vec![
        [0.0, 0.0, 0.0, 1.0],
        [6.0, 0.0, 0.0, 1.0],
        [12.0, 7.2, 0.0, 1.0],
    ];
    let length = |x: f64| {
        let t = x / 10.0;
        5.0 * (t * (1.0 + t * t).sqrt() + t.asinh())
    };
    let s = flat([-3.0, 15.0, -4.0, 11.0]);
    let tol = 1e-4;
    let by = course(
        &[[0.0, 1.0], [1.0, 4.0]],
        Guide::new(&[net], 1e-6).unwrap(),
        tol,
    );
    let Proved::Regular(guided) = proved(&s, &by, &Beside, tol) else {
        panic!("not regular");
    };
    let moved = made(&s, &guided, tol);
    for i in 0..=30 {
        let x = 0.4 * f64::from(i);
        let up = Vec3::new(-x / 10.0, 1.0, 0.0);
        for m in -4..=4 {
            let p = Vec3::new(x, x * x / 20.0, 0.0) + up * (0.75 * f64::from(m) / up.length());
            let want = p + Vec3::Z * (1.0 + 3.0 * length(x) / length(12.0));
            let gap = (moved(p.x, p.y) - want).length();
            assert!(gap <= tol, "({x}, {m}): {gap} off");
        }
    }
}

/// Moved in by 6 to 14 round a cylinder of its own radius of curvature, the face folds where the
/// distance passes the radius: named with a place past it. A distance that does not change on the
/// face is said to be one.
#[test]
fn a_fold_along_a_guide_is_named() {
    let s = quarter_cylinder();
    let net = witness_net(&s).unwrap();
    let [x, y, _] = surface_point(&net, 0.0, 0.0).unwrap();
    let r = x.hypot(y);
    let by = |a: f64, b: f64| course(&[[0.0, a * r], [1.0, b * r]], arc(r), 1e-3);
    let named = [1.0, -1.0].iter().any(|sense| {
        let by = by(0.6 * sense, 1.4 * sense);
        match proved(&s, &by, &WholeBox, 1e-3) {
            Proved::Folds {
                distance,
                largest,
                at: Some([x, y, _]),
            } => {
                let share = y.atan2(x) / FRAC_PI_2;
                assert!((largest - r).abs() < 1e-9 * r, "{largest}");
                assert!((distance.abs() - r * (0.6 + 0.8 * share)).abs() < 1e-9 * r);
                assert!(share > 0.5, "{share}");
                true
            }
            Proved::Regular(_) => false,
            other => panic!("{other:?}"),
        }
    });
    assert!(named);
    let even = by(0.1, 0.1);
    assert!(matches!(
        proved(&s, &even, &WholeBox, 1e-3),
        Proved::Constant(d) if d == 0.1 * r
    ));
}

/// The matrix gives back the coefficients of the degree's own polynomials, and the model of a
/// quintic is itself.
#[test]
fn values_at_the_points_give_the_coefficients() {
    let b = Binomials::new();
    let m = to_bernstein(&b).unwrap();
    let largest = m.iter().flatten().fold(0.0_f64, |m, x| m.max(x.abs()));
    assert!(largest < 40.0, "{largest}");
    let c = [3.0, -1.0, 0.5, 7.0, 2.0, -4.0];
    let f = Bernstein2::new(MODEL, 0, c.to_vec()).unwrap();
    for (row, c) in m.iter().zip(c) {
        let got: f64 = row.iter().zip(AT).map(|(m, t)| m * f.eval(t, 0.5)).sum();
        assert!((got - c).abs() < 1e-12, "{got} for {c}");
    }
}
