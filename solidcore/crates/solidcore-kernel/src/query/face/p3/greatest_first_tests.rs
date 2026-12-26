//! The bound of a patch by its nearest quadratic.

use super::*;
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::srf_basic::Surface as NurbSurface;

/// The patch of degree `p` by `q` with the heights `z(i, j)`, over the unit square.
fn patch(p: usize, q: usize, z: impl Fn(usize, usize) -> f64) -> BSplineSurface {
    let net = (0..=p)
        .map(|i| {
            (0..=q)
                .map(|j| CPoint::new(i as f64 / p as f64, j as f64 / q as f64, z(i, j), NOW))
                .collect()
        })
        .collect();
    let knots = |n: usize| {
        [0.0, 1.0]
            .into_iter()
            .flat_map(|t| vec![t; n + 1])
            .collect()
    };
    BSplineSurface::from_nurb(
        NurbSurface::new(net, p, q, knots(p), knots(q)).unwrap(),
        false,
    )
}

/// The greatest `z` of the patch on an even lattice, by de Casteljau's algorithm.
fn sampled(p: usize, q: usize, z: impl Fn(usize, usize) -> f64) -> f64 {
    let at = |mut row: Vec<f64>, t: f64| {
        while row.len() > 1 {
            row = row
                .windows(2)
                .map(|w| (1.0 - t) * w[0] + t * w[1])
                .collect();
        }
        row[0]
    };
    let mut top = f64::NEG_INFINITY;
    for s in 0..=40 {
        for t in 0..=40 {
            let (u, v) = (f64::from(s) / 40.0, f64::from(t) / 40.0);
            let rows = (0..=p).map(|i| at((0..=q).map(|j| z(i, j)).collect(), v));
            top = top.max(at(rows.collect(), u));
        }
    }
    top
}

/// `-(u + v - 1)^2` touches zero along a diagonal: its bound is zero, where its control points
/// reach `2/p` above. In degree `p` each way, `u` has the coefficients `i/p` and `u^2`
/// `i(i - 1)/(p(p - 1))`.
#[test]
fn a_quadratic_patch_is_bounded_by_its_own_greatest() {
    for p in [2usize, 3, 5] {
        let n = p as f64;
        let z = |i: usize, j: usize| {
            let (i, j) = (i as f64, j as f64);
            let (u, v) = (i / n, j / n);
            let (uu, vv) = (
                i * (i - 1.0) / (n * (n - 1.0)),
                j * (j - 1.0) / (n * (n - 1.0)),
            );
            -(uu + vv + 2.0 * u * v - 2.0 * u - 2.0 * v + 1.0)
        };
        let made = patch(p, p, z);
        let hull = patch_hull_max(&made, Vec3::Z).unwrap();
        let bound = quadratic_max(&made, Vec3::Z).unwrap();
        assert!(hull > 0.05, "degree {p}: the control points reach {hull}");
        assert!((0.0..1e-9).contains(&bound), "degree {p}: bound {bound}");
    }
}

/// Whatever the patch, no point of it is above its bound, either way up.
#[test]
fn no_point_of_a_patch_is_above_its_bound() {
    for seed in 0..200usize {
        let (p, q) = (1 + seed % 6, 1 + (seed / 6) % 6);
        let z = move |i: usize, j: usize| {
            let mixed = (seed * 7919 + i * 104_729 + j * 1_299_709) % 1009;
            mixed as f64 / 504.5 - 1.0
        };
        let made = patch(p, q, z);
        let up = quadratic_max(&made, Vec3::Z).unwrap();
        let down = quadratic_max(&made, -Vec3::Z).unwrap();
        let (top, low) = (sampled(p, q, z), sampled(p, q, move |i, j| -z(i, j)));
        assert!(up >= top, "seed {seed}: {up} below {top}");
        assert!(down >= low, "seed {seed}: {down} below {low}");
    }
}
