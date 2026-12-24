//! A span of a railed loft between two sections in parallel planes: which way it advances, and
//! whether its stations fold back through one another on the way.
//!
//! A station turned about the loft's direction ([`super::move_rail_station`]) stays in its plane
//! only where that direction is the planes' normal. Where the sections' middles move sideways it
//! leans from the normal and the turn tips the station out of its plane, at worst through the
//! stations and the section beside it. Turned about the normal instead, a station stays in the
//! plane through its rails' points.

use crate::error::{Result, SolidError};
use crate::math::{Point3, Vec3};
use crate::sweep::bounds::binomial;
use crate::sweep::loft_sections::runs::{check, SectionCurve};
use crate::sweep::swept_volume::{bezier_pieces, bezier_split, Pieces};

/// How many times at most one call of [`folds_back`] halves a piece whose control values do not
/// decide it.
const HALVINGS: usize = 4096;

/// What [`folds_back`] proves of a span's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    /// No point of a row lies more than the tolerance behind the same point of the row before.
    Nowhere,
    /// Some point does.
    Back,
    /// Neither is proven within the halvings allowed.
    Undecided,
}

/// The unit normal along which a span advances from one section's plane to the next's, each a
/// point of the plane and its unit normal. `None` where the two are not parallel (the normals
/// within `1e-9` of each other, facing the same way) or are one plane (within `tol`).
#[must_use]
pub fn span_normal(from: (Point3, Vec3), to: (Point3, Vec3), tol: f64) -> Option<Vec3> {
    let ((p0, n0), (p1, n1)) = (from, to);
    if n0.cross(n1).length() > 1e-9 || n0.dot(n1) <= 0.0 {
        return None;
    }
    let advance = (p1 - p0).dot(n0);
    if advance > tol {
        Some(n0)
    } else if advance < -tol {
        Some(n0 * -1.0)
    } else {
        None
    }
}

/// Whether `rows` (a span's first section, its stations in order and its last section, the k-th
/// curves of all on one parameter range) go back along `normal` anywhere: a point of a row lies
/// more than `tol` behind the same point of the row before it.
///
/// Decided over every parameter, not at samples. Between two knots of either curve both are
/// rational Bézier pieces, and how far the one is ahead of the other, plus `tol`, times both
/// denominators (positive) is a polynomial: its Bernstein control values enclose it. A piece they
/// do not decide is halved, 4096 times at most in one call.
///
/// # Errors
///
/// `InvalidInput` for a curve that is not valid.
pub fn folds_back(rows: &[Vec<SectionCurve>], normal: Vec3, tol: f64) -> Result<Fold> {
    let mut halvings = HALVINGS;
    let mut found = Fold::Nowhere;
    for pair in rows.windows(2) {
        let [before, after] = pair else {
            continue;
        };
        for (a, b) in before.iter().zip(after) {
            let (a, b) = (pieces_of(a)?, pieces_of(b)?);
            let (mut i, mut j) = (0, 0);
            while let (Some((ta, pa)), Some((tb, pb))) = (a.get(i), b.get(j)) {
                let (lo, hi) = (ta[0].max(tb[0]), ta[1].min(tb[1]));
                if hi > lo {
                    let (pa, pb) = (part(pa, *ta, lo, hi), part(pb, *tb, lo, hi));
                    match sign(lead(&pa, &pb, normal, tol), &mut halvings) {
                        Fold::Back => return Ok(Fold::Back),
                        Fold::Undecided => found = Fold::Undecided,
                        Fold::Nowhere => {}
                    }
                }
                if ta[1] <= hi {
                    i += 1;
                }
                if tb[1] <= hi {
                    j += 1;
                }
            }
        }
    }
    Ok(found)
}

/// `c`'s Bézier pieces, each with its knot span as fractions of the curve's parameter range.
fn pieces_of(c: &SectionCurve) -> Result<Pieces> {
    check(c)?;
    let bad = || SolidError::invalid_input("sweep::loft_rails::fold", "a curve's knots");
    let mut pieces = bezier_pieces(c.degree, &c.knots, &c.points).ok_or_else(bad)?;
    let (Some(&t0), Some(&t1)) = (c.knots.first(), c.knots.last()) else {
        return Err(bad());
    };
    for (span, _) in &mut pieces {
        *span = span.map(|t| (t - t0) / (t1 - t0));
    }
    Ok(pieces)
}

/// The control points over `[lo, hi]` of the Bézier piece `net` over `span`.
fn part(net: &[[f64; 4]], span: [f64; 2], lo: f64, hi: f64) -> Vec<[f64; 4]> {
    let [t0, t1] = span;
    let (_, from) = bezier_split(net, (lo - t0) / (t1 - t0));
    bezier_split(&from, (hi - lo) / (t1 - lo)).0
}

/// The Bernstein coefficients of `(n·B) wa - (n·A) wb + tol wa wb` for two Bézier pieces `a` and
/// `b` over one interval: not negative just where `b` is no more than `tol` behind `a` along the
/// unit normal `n`.
fn lead(a: &[[f64; 4]], b: &[[f64; 4]], n: Vec3, tol: f64) -> Vec<f64> {
    let (p, q) = (a.len().saturating_sub(1), b.len().saturating_sub(1));
    let along = |h: &[f64; 4]| n.dot(Vec3::new(h[0], h[1], h[2]));
    let mut out = vec![0.0; p + q + 1];
    for (i, u) in a.iter().enumerate() {
        for (j, v) in b.iter().enumerate() {
            if let Some(c) = out.get_mut(i + j) {
                let share = binomial(p, i) * binomial(q, j) / binomial(p + q, i + j);
                *c += share * (along(v) * u[3] - along(u) * v[3] + tol * u[3] * v[3]);
            }
        }
    }
    out
}

/// Where the polynomial with Bernstein coefficients `c` over `[0, 1]` is negative:
/// [`Fold::Back`] for somewhere, [`Fold::Nowhere`] for nowhere, halving while `halvings` last.
fn sign(c: Vec<f64>, halvings: &mut usize) -> Fold {
    let mut open = vec![c];
    while let Some(c) = open.pop() {
        if c.iter().all(|x| *x >= 0.0) {
            continue;
        }
        // The first and last coefficients are the polynomial's values at the ends.
        if c.first().is_some_and(|x| *x < 0.0) || c.last().is_some_and(|x| *x < 0.0) {
            return Fold::Back;
        }
        let Some(left) = halvings.checked_sub(1) else {
            return Fold::Undecided;
        };
        *halvings = left;
        let (a, b) = halves(c);
        open.push(b);
        open.push(a);
    }
    Fold::Nowhere
}

/// De Casteljau's halves of the Bernstein coefficients `c`.
fn halves(mut c: Vec<f64>) -> (Vec<f64>, Vec<f64>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    while let (Some(&first), Some(&last)) = (c.first(), c.last()) {
        left.push(first);
        right.push(last);
        c = c
            .iter()
            .zip(c.iter().skip(1))
            .map(|(a, b)| 0.5 * (a + b))
            .collect();
    }
    right.reverse();
    (left, right)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_span_advances_along_parallel_planes_only() {
        let (o, up) = (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let above = Point3::new(30.0, 0.0, 2.0);
        let below = Point3::new(30.0, 0.0, -2.0);
        assert_eq!(span_normal((o, up), (above, up), 0.01), Some(up));
        assert_eq!(span_normal((o, up), (below, up), 0.01), Some(up * -1.0));
        // A bend's sections, a quarter turn apart, and two sections drawn on one plane.
        let side = Vec3::new(1.0, 0.0, 0.0);
        assert_eq!(span_normal((o, up), (above, side), 0.01), None);
        assert_eq!(
            span_normal((o, up), (Point3::new(30.0, 0.0, 0.0), up), 0.01),
            None
        );
    }

    /// A curve whose points stand at the heights `z` with the weights `w`, one above another
    /// only in `z`.
    fn curve(degree: usize, knots: &[f64], z: &[f64], w: &[f64]) -> Vec<SectionCurve> {
        let points = z
            .iter()
            .zip(w)
            .map(|(z, w)| [0.0, 0.0, z * w, *w])
            .collect();
        vec![SectionCurve {
            degree,
            knots: knots.to_vec(),
            points,
        }]
    }

    #[test]
    fn a_fold_between_two_knots_close_together_is_found() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let knots = [0.0, 0.0, 0.004, 0.006, 0.008, 1.0, 1.0];
        let flat = curve(1, &knots, &[0.0; 5], &[1.0; 5]);
        // 1 above the first curve but between 0.004 and 0.008, where it dips to 1 below.
        let dips = curve(1, &knots, &[1.0, 1.0, -1.0, 1.0, 1.0], &[1.0; 5]);
        let rows = [flat.clone(), dips];
        assert_eq!(folds_back(&rows, up, 0.01).unwrap(), Fold::Back);
        let over = curve(1, &knots, &[1.0; 5], &[1.0; 5]);
        assert_eq!(folds_back(&[flat, over], up, 0.01).unwrap(), Fold::Nowhere);
    }

    #[test]
    fn rows_of_unequal_weights_are_compared_point_for_point() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let flat = curve(2, &knots, &[5.0; 3], &[1.0, 3.0, 1.0]);
        // Heights over the flat curve's, weights 1, 2, 1: ((1-t)² + 4t(1-t) m + t²) over
        // ((1-t)² + 4t(1-t) + t²). For m = -0.5 that is (1 - 2t)² over it, never negative,
        // though a control value is; for m = -0.6 it is -0.1 / 1.5 at t = 0.5.
        for (middle, expected) in [(4.5, Fold::Nowhere), (4.4, Fold::Back)] {
            let bowl = curve(2, &knots, &[6.0, middle, 6.0], &[1.0, 2.0, 1.0]);
            let rows = [flat.clone(), bowl];
            assert_eq!(folds_back(&rows, up, 0.01).unwrap(), expected, "{middle}");
        }
    }
}
