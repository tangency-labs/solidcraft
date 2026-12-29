//! A radius for measurement, independent of the analytic support of a face.
//! Some STEP writers sweep a rational quadratic arc (often raised to cubic)
//! along a spline. Even when the spine is nearly circular it need not have an axis.

use crate::math::Vec3;
use crate::nurbs::bezier::binomial;
use crate::nurbs::math::CPoint;
use crate::nurbs::srf_basic::Surface as Patch;

/// One control along the spine. The two vectors trace the section as
/// centre + x sin(t) + y cos(t), from -a to a. They need only be orthogonal
/// and equally long on the *curve*, not at its interior control points.
struct Frame {
    centre: Vec3,
    x: Vec3,
    y: Vec3,
    weight: f64,
    error: f64,
    cos: f64,
    sin: f64,
}

fn frame(p: impl Fn(usize) -> Option<CPoint>, degree: usize, tol: f64) -> Option<Frame> {
    let weight = p(0)?.w;
    if !(weight.is_finite() && weight > 0.0) {
        return None;
    }
    let point = |i| {
        let q = p(i)?;
        (q.w.is_finite() && q.w > 0.0).then(|| (Vec3::new(q.x, q.y, q.z) / q.w, q.w / weight))
    };
    let (a, _) = point(0)?;
    let (b, end) = point(degree)?;
    let (h, w) = point(1)?;
    if (end - 1.0).abs() > WEIGHT_ROUNDING {
        return None;
    }
    let half = (b - a) * 0.5;
    let mid = a + half;
    // In coordinates relative to mid, the quadratic's three homogeneous
    // controls are (-half, 1), (y sin²(a), cos(a)), (half, 1).
    let (v, cos, residual) = if degree == 2 {
        ((h - mid) * w, w, 0.0)
    } else {
        // Undo elevation from either end. Require both reconstructions to
        // agree, including the out-of-plane component of the middle control.
        let (g, z) = point(2)?;
        let left = ((h - mid) * (3.0 * w) + half) * 0.5;
        let right = ((g - mid) * (3.0 * z) - half) * 0.5;
        if (w - z).abs() > WEIGHT_ROUNDING {
            return None;
        }
        (
            (left + right) * 0.5,
            (3.0 * w - 1.0) * 0.5,
            (left - right).length() * 0.5,
        )
    };
    let sin2 = (1.0 - cos) * (1.0 + cos);
    if !(cos > 0.0 && sin2 > 0.0 && half.length() > tol && v.length() > tol) {
        return None;
    }
    // Tiny arcs or very distant coordinates can lose the sagitta to
    // rounding. Dividing by sin² amplifies that loss in the radius.
    if WEIGHT_ROUNDING * a.length().max(b.length()).max(h.length()) > tol * sin2 {
        return None;
    }
    let sin = sin2.sqrt();
    let x = half / sin;
    let y = v / sin2;
    // Bound the uncertainty in y from averaging the two reconstructions.
    let error = residual / sin2;
    (error <= tol).then_some(Frame {
        centre: mid - y * cos,
        x,
        y,
        weight,
        error,
        cos,
        sin,
    })
}

// Dimensionless comparison of repeated knot-insertion weights, not a length tolerance.
const WEIGHT_ROUNDING: f64 = 128.0 * f64::EPSILON;

/// Bound both squared semiaxes over the *whole* spine span. The Gram matrix
/// `[x y]ᵀ[x y]` is a rational Bernstein polynomial of degree 2n. Its weights
/// are positive, so the extreme eigenvalues of its coefficient matrices
/// enclose every directional squared radius, including between stations.
fn bounds(frames: &[Frame]) -> Option<(f64, f64)> {
    let n = frames.len().checked_sub(1)?;
    let mut lo = f64::INFINITY;
    let mut hi = 0.0_f64;
    for k in 0..=2 * n {
        let (mut xx, mut xy, mut yy, mut sum) = (0.0, 0.0, 0.0, 0.0);
        // The divisor C(2n,k) cancels against the weight of the product.
        for i in k.saturating_sub(n)..=k.min(n) {
            let a = frames.get(i)?;
            let b = frames.get(k - i)?;
            let w = binomial(n, i).ok()? * binomial(n, k - i).ok()? * a.weight * b.weight;
            xx += w * a.x.dot(b.x);
            xy += w * a.x.dot(b.y);
            yy += w * a.y.dot(b.y);
            sum += w;
        }
        let mean = (xx + yy) / (2.0 * sum);
        let half = (xx - yy) / (2.0 * sum);
        let off = xy / sum;
        let spread = (half * half + off * off).sqrt();
        if !(mean > spread && (mean + spread).is_finite()) {
            return None;
        }
        lo = lo.min(mean - spread);
        hi = hi.max(mean + spread);
    }
    let error = frames.iter().map(|f| f.error).fold(0.0, f64::max);
    Some((lo.sqrt() - error, hi.sqrt() + error))
}

fn across(patches: &[Vec<Patch>], along_u: bool, tol: f64) -> Option<f64> {
    let (rows, cols) = (patches.len(), patches.first()?.len());
    let (arcs, spans) = if along_u { (rows, cols) } else { (cols, rows) };
    let mut low = f64::INFINITY;
    let mut high = 0.0_f64;
    for j in 0..spans {
        let mut previous: Option<Vec<Frame>> = None;
        for i in 0..arcs {
            let indices = |u, v| if along_u { (u, v) } else { (v, u) };
            let (r, c) = indices(i, j);
            let patch = patches.get(r)?.get(c)?;
            let (degree, n) = indices(patch.p(), patch.q());
            if !matches!(degree, 2 | 3) {
                return None;
            }
            let mut frames: Vec<Frame> = Vec::with_capacity(n + 1);
            for t in 0..=n {
                let f = frame(
                    |s| {
                        let (u, v) = indices(s, t);
                        patch.cpt(u, v).ok()
                    },
                    degree,
                    tol,
                )?;
                // A fixed relative weight makes the section angle independent
                // of the spine parameter, so its frame interpolates rationally.
                if let Some(first) = frames.first() {
                    if (first.cos - f.cos).abs() > WEIGHT_ROUNDING {
                        return None;
                    }
                }
                // A section split into several arcs must trace the same
                // circle. Compare its centres and tangents at each join.
                if let Some(prev) = &previous {
                    let a = prev.get(t)?;
                    let end = a.x * a.cos - a.y * a.sin;
                    let start = f.x * f.cos + f.y * f.sin;
                    let from = a.y * a.cos + a.x * a.sin;
                    let to = f.y * f.cos - f.x * f.sin;
                    if (a.centre - f.centre).length() > tol
                        || (end - start).length() > tol
                        || (from - to).length() > tol
                        || (a.weight / f.weight - 1.0).abs() > WEIGHT_ROUNDING
                    {
                        return None;
                    }
                }
                frames.push(f);
            }
            // A family of arcs sliding in their own plane is a flat face.
            let first = frames.first()?;
            let normal = first.x.cross(first.y);
            if !frames
                .iter()
                .any(|f| (f.centre - first.centre).dot(normal).abs() > tol * normal.length())
            {
                return None;
            }
            let (lo, hi) = bounds(&frames)?;
            low = low.min(lo);
            high = high.max(hi);
            if high - low > tol {
                return None;
            }
            previous = Some(frames);
        }
    }
    (low.is_finite() && low > tol).then_some(low + (high - low) * 0.5)
}

pub(super) fn radius(patches: &[Vec<Patch>], tol: f64) -> Option<f64> {
    match (across(patches, true, tol), across(patches, false, tol)) {
        (Some(r), None) | (None, Some(r)) => Some(r),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A circular arc with half-angle cosine 3/5 raised from quadratic to
    // cubic in homogeneous space. Carry it along a curved cubic spine.
    fn strip(radii: [f64; 4], transpose: bool, stretch: f64, rise: f64) -> Patch {
        let arc = [
            (-0.8, 0.6, 1.0),
            (-0.8 / 3.0, 2.6 / 3.0, 2.2 / 3.0),
            (0.8 / 3.0, 2.6 / 3.0, 2.2 / 3.0),
            (0.8, 0.6, 1.0),
        ];
        let mut net = vec![vec![CPoint::ZERO; 4]; 4];
        for (i, (x, y, w)) in arc.into_iter().enumerate() {
            for (j, r) in radii.into_iter().enumerate() {
                let t = j as f64;
                let (u, v) = if transpose { (j, i) } else { (i, j) };
                net[u][v] = CPoint::new(x * r + w * t * t, y * r * stretch, w * t * rise, w);
            }
        }
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        Patch::new(net, 3, 3, knots.clone(), knots).unwrap()
    }

    #[test]
    fn raised_arc_on_a_curved_spine_in_either_direction() {
        for transpose in [false, true] {
            let patch = strip([6.35; 4], transpose, 1.0, 4.0);
            let r = radius(&[vec![patch]], 1e-6).unwrap();
            assert!((r - 6.35).abs() < 1e-10);
        }
    }

    #[test]
    fn equal_end_and_middle_radii_do_not_prove_constancy() {
        let varying = strip([6.35, 6.45, 6.25, 6.35], false, 1.0, 4.0);
        assert_eq!(radius(&[vec![varying]], 1e-6), None);
        let first = strip([6.35; 4], false, 1.0, 4.0);
        let last = strip([6.36; 4], false, 1.0, 4.0);
        assert_eq!(radius(&[vec![first, last]], 1e-6), None);
    }

    #[test]
    fn reject_twisted_cubics_and_bad_weights() {
        let mut twisted = strip([6.35; 4], false, 1.0, 4.0);
        // Opposite errors cancel at the middle of the arc.
        twisted.cpt_mut(1, 2).unwrap().z += 0.01;
        twisted.cpt_mut(2, 2).unwrap().z -= 0.01;
        assert_eq!(radius(&[vec![twisted]], 1e-6), None);
        for weight in [0.0, -1.0, f64::NAN] {
            let mut bad = strip([6.35; 4], false, 1.0, 4.0);
            bad.cpt_mut(1, 2).unwrap().w = weight;
            assert_eq!(radius(&[vec![bad]], 1e-6), None);
        }
    }

    #[test]
    fn reject_ellipses_flat_sweeps_and_arcs_that_do_not_join() {
        let ellipse = strip([6.35; 4], false, 1.01, 4.0);
        let flat = strip([6.35; 4], false, 1.0, 0.0);
        assert_eq!(radius(&[vec![ellipse]], 1e-6), None);
        assert_eq!(radius(&[vec![flat]], 1e-6), None);
        let arc = || vec![strip([6.35; 4], false, 1.0, 4.0)];
        assert_eq!(radius(&[arc(), arc()], 1e-6), None);
    }
}
