//! Fit-spline projection workflows, converting planar records to the kernel's construction.
//! Every interpolation, compact conversion and certified extent calculation is kernel-owned.

use solidcore::curve::fit_projection as kernel;
use solidcore_convert::{record_vec2, vec2};
use solidcore_record::curve_query::PlanarBsplineClosest;
use solidcore_record::{Seg2, Vec2};

use crate::error::status;
use crate::spline_projection::PlanarSpline;
use crate::Result;

fn points(p: &[Vec2]) -> Vec<solidcore::math::Vec2> {
    p.iter().copied().map(vec2).collect()
}

/// Convert the selected natural or cyclic fit to exact control splines, each within `limit`.
pub fn fit_splines(p: &[Vec2], periodic: bool, limit: usize) -> Result<Vec<PlanarSpline>> {
    kernel::fit_splines(&points(p), periodic, limit)
        .map(|curves| {
            curves
                .into_iter()
                .map(|s| PlanarSpline {
                    degree: s.degree,
                    knots: s.knots,
                    weights: s.weights,
                    points: s.points.into_iter().map(record_vec2).collect(),
                })
                .collect()
        })
        .map_err(status)
}

/// The exact cubic Bézier pieces of the selected natural or cyclic fit.
pub fn fit_beziers(p: &[Vec2], periodic: bool) -> Result<Vec<[Vec2; 4]>> {
    kernel::fit_beziers(&points(p), periodic)
        .map(|spans| {
            spans
                .into_iter()
                .map(|span| span.map(record_vec2))
                .collect()
        })
        .map_err(status)
}

/// The natural interpolation's Hermite pieces, retaining its chord-length parameters.
pub fn natural_spans(p: &[Vec2]) -> Result<Vec<(Vec2, Vec2, Vec2, Vec2)>> {
    kernel::natural_spans(&points(p))
        .map(|spans| {
            spans
                .into_iter()
                .map(|(a, b, c, d)| {
                    (
                        record_vec2(a),
                        record_vec2(b),
                        record_vec2(c),
                        record_vec2(d),
                    )
                })
                .collect()
        })
        .map_err(status)
}

/// Validate the closure, distinct samples and chord regularity of cyclic interpolation.
pub fn check_periodic(p: &[Vec2]) -> Result<()> {
    kernel::check_periodic(&points(p)).map_err(status)
}

/// Check a control spline's explicit clamped knots and positive weights.
pub fn check_control(
    n: usize,
    degree: usize,
    knots: &[f64],
    weights: &[f64],
    limit: usize,
) -> Result<()> {
    kernel::check_control(n, degree, knots, weights, limit).map_err(status)
}

/// Effective degree and clamped uniform knots for an implicit control spline.
pub fn uniform_knots(n: usize, degree: usize) -> Result<(usize, Vec<f64>)> {
    kernel::uniform_knots(n, degree).map_err(status)
}

/// A point or a certified complete line image, or `None` for a planar curve.
pub fn linear_image(
    p: &[Vec2],
    degree: usize,
    knots: &[f64],
    weights: &[f64],
    roundoff: f64,
) -> Result<Option<[Vec2; 2]>> {
    kernel::linear_image(&points(p), degree, knots, weights, roundoff)
        .map(|line| line.map(|ends| ends.map(record_vec2)))
        .map_err(status)
}

/// Homogeneous controls normalized by the largest weight without changing the represented curve.
pub fn homogeneous_controls(p: &[Vec2], weights: &[f64]) -> Result<Vec<[f64; 4]>> {
    kernel::homogeneous_controls(&points(p), weights).map_err(status)
}

/// Reverse explicit metadata while preserving the spline's exact knot spacings.
pub fn reversed_metadata(knots: &[f64], weights: &[f64]) -> (Vec<f64>, Vec<f64>) {
    kernel::reversed_metadata(knots, weights)
}

/// Exact closest point on a non-rational planar B-spline, with active basis weights and normal.
#[must_use]
pub fn bspline_closest(
    ctrl: &[Vec2],
    degree: u8,
    periodic: bool,
    knots: Option<&[f64]>,
    weights: Option<&[f64]>,
    q: Vec2,
) -> Option<PlanarBsplineClosest> {
    let pts = points(ctrl);
    let hit = kernel::bspline_closest(&pts, degree, periodic, knots, weights, vec2(q))?;
    Some(PlanarBsplineClosest {
        signed_dist: hit.signed_dist,
        normal: record_vec2(hit.normal),
        degree: hit.degree,
        cp_indices: hit.cp_indices,
        basis: hit.basis,
        analytic_grad_ok: hit.analytic_grad_ok,
    })
}

/// Exact squared distance from `q` to the axis-aligned bounding box of `seg`'s control points
/// (a guaranteed lower bound on `min_t |q - seg(t)|^2` for convex-hull segments).
#[must_use]
pub fn seg_ctrl_aabb_dist2(seg: &Seg2, q: Vec2) -> f64 {
    let q = vec2(q);
    match *seg {
        Seg2::Line { a, b } => kernel::points_aabb_dist2(&[vec2(a), vec2(b)], q),
        Seg2::Cubic { p0, p1, p2, p3 } => {
            kernel::points_aabb_dist2(&[vec2(p0), vec2(p1), vec2(p2), vec2(p3)], q)
        }
        // positive weights keep a rational piece inside its controls' hull too
        Seg2::Bezier { n, ref p } | Seg2::Rational { n, ref p, .. }
            if seg_weights_positive(seg) =>
        {
            let mut pts = [solidcore::math::Vec2::ZERO; kernel::MAX_BSPLINE_COLS];
            let count = (usize::from(n) + 1).min(p.len()).min(pts.len());
            for (dst, src) in pts.iter_mut().zip(p.iter()).take(count) {
                *dst = vec2(*src);
            }
            pts.get(..count)
                .map_or(0.0, |slice| kernel::points_aabb_dist2(slice, q))
        }
        Seg2::Conic { a, apex, b, w } if w > 0.0 => {
            kernel::points_aabb_dist2(&[vec2(a), vec2(apex), vec2(b)], q)
        }
        Seg2::Arc { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. } | Seg2::Rational { .. } => 0.0,
    }
}

/// Whether a piece's weights are all positive (a polynomial piece's are all one).
fn seg_weights_positive(seg: &Seg2) -> bool {
    match *seg {
        Seg2::Rational { n, ref w, .. } => w.iter().take(usize::from(n) + 1).all(|k| *k > 0.0),
        _ => true,
    }
}
