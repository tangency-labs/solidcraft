//! A radius for measurement, independent of the analytic support of a face.
//! Some STEP writers sweep a rational quadratic arc (often raised to cubic)
//! along a spline. Even when the spine is nearly circular it need not have an axis.

use crate::nurbs::bezier::binomial;
use crate::nurbs::math::{gamma, CPoint};
use crate::nurbs::srf_basic::Surface as Patch;
use crate::surface::implicit::{net_size, rounding_index};
use cad_geom::interval::box3::{add, boxed, dot, norm, scale, subtract, Box3};
use cad_geom::interval::{round_up, Ivl};

// Dimensionless comparison of repeated knot-insertion weights, not a length tolerance.
const WEIGHT_ROUNDING: f64 = 128.0 * f64::EPSILON;

/// A common quadratic weight pattern (1, middle, end) for a whole spine
/// span. Equal angles alone would still allow different parameter speeds.
#[derive(Clone, Copy)]
struct Weights {
    middle: Ivl,
    end: Ivl,
}

/// One control along the spine. The two vectors trace the section as
/// centre + x sin(t) + y cos(t), from -a to a. They need only be orthogonal
/// and equally long on the *curve*, not at its interior control points.
struct Frame {
    centre: Box3,
    x: Box3,
    y: Box3,
    weight: Ivl,
    end_weight: Ivl,
    weights: Weights,
    error: f64,
    size: f64,
    cos: Ivl,
    sin: Ivl,
}

fn frame(
    p: impl Fn(usize) -> Option<CPoint>,
    degree: usize,
    common: Option<Weights>,
    tol: f64,
) -> Option<Frame> {
    let point = |i| {
        let q = p(i)?;
        let w = Ivl::from(q.w);
        (w.is_finite() && w.is_positive()).then(|| (boxed([q.x, q.y, q.z]).map(|c| c / w), w))
    };
    let (a, weight) = point(0)?;
    let (b, end_weight) = point(degree)?;
    let (h, w) = point(1)?;
    let one = Ivl::from(1.0);
    // The first row fixes the parameter map. For a raised arc recover
    // the middle weight from the first interior weight (1 + 2m) / 3.
    let weights = common.unwrap_or_else(|| Weights {
        middle: if degree == 2 {
            w / weight
        } else {
            ((w / weight).mul_f64(3.0) - one).mul_f64(0.5)
        },
        end: end_weight / weight,
    });
    let Weights { middle, end } = weights;
    // Rescaling quadratic homogeneous controls by 1, 1/sqrt(end), 1/end
    // reparametrises the same arc, with endpoint weights both one. Undo
    // any cubic elevation in the original parametrisation first.
    let root = end.sqrt();
    let cos = middle / root;
    let sin2 = (one - cos) * (one + cos);
    if !cos.is_positive() || !sin2.is_positive() {
        return None;
    }
    let agrees =
        |actual: Ivl, expected: Ivl| (actual / (weight * expected) - one).mag() <= WEIGHT_ROUNDING;
    if !agrees(end_weight, end) {
        return None;
    }
    let half = scale(subtract(b, a), Ivl::from(0.5));
    let mid = scale(add(a, b), Ivl::from(0.5));
    let mut size = norm(a).hi.max(norm(b).hi).max(norm(h).hi);
    // Relative to mid, the normalised quadratic has controls
    // (-half, 1), (y sin²(a), cos(a)), (half, 1).
    let (v, error) = if degree == 2 {
        if !agrees(w, middle) {
            return None;
        }
        (scale(subtract(h, mid), cos), 0.0)
    } else {
        let (g, z) = point(2)?;
        size = size.max(norm(g).hi);
        let left = one + middle.mul_f64(2.0);
        let right = end + middle.mul_f64(2.0);
        let three = Ivl::from(3.0);
        if !agrees(w, left / three) || !agrees(z, right / three) {
            return None;
        }
        // Twice the middle numerator, recovered from either end. Averaging
        // moves each cubic pole by at most |l-r| / (2 * its tripled weight).
        let l = add(scale(subtract(h, mid), left), half);
        let r = subtract(scale(subtract(g, mid), right), scale(half, end));
        let gap = norm(subtract(l, r));
        let moved = gap.mul_f64(0.5) / Ivl::from(left.lo.min(right.lo));
        let residual = gap.mul_f64(0.25) / (root * sin2);
        (
            scale(add(l, r), Ivl::from(0.25) / root),
            moved.hi.max(residual.hi),
        )
    };
    // Dividing by sin² amplifies uncertainty in the sagitta of tiny arcs.
    if !(norm(half).lo > tol
        && norm(v).lo > tol
        && error <= tol
        && round_up(WEIGHT_ROUNDING * size) <= sin2.mul_f64(tol).lo)
    {
        return None;
    }
    let sin = sin2.sqrt();
    let x = half.map(|c| c / sin);
    let y = v.map(|c| c / sin2);
    Some(Frame {
        centre: subtract(mid, scale(y, cos)),
        x,
        y,
        weight,
        end_weight,
        weights,
        error,
        size,
        cos,
        sin,
    })
}

/// Bound both squared semiaxes over the *whole* spine span. The Gram matrix
/// `[x y]ᵀ[x y]` is a rational Bernstein polynomial of degree 2n. Its weights
/// are positive, so the extreme eigenvalues of its coefficient matrices
/// enclose every directional squared radius, including between stations.
/// Use outward intervals from the stored poles through the final roots,
/// including cancellation in the translated frame and every summation.
fn bounds(frames: &[Frame]) -> Option<Ivl> {
    let n = frames.len().checked_sub(1)?;
    let mut lo = f64::INFINITY;
    let mut hi = 0.0_f64;
    for k in 0..=2 * n {
        let [mut xx, mut xy, mut yy, mut sum] = [Ivl::from(0.0); 4];
        // The divisor C(2n,k) cancels against the weight of the product.
        for i in k.saturating_sub(n)..=k.min(n) {
            let a = frames.get(i)?;
            let b = frames.get(k - i)?;
            // The kernel's Pascal table holds exact small integers.
            let w = a.weight
                * b.weight
                * Ivl::from(binomial(n, i).ok()?)
                * Ivl::from(binomial(n, k - i).ok()?);
            xx = xx + w * dot(a.x, b.x);
            xy = xy + w * dot(a.x, b.y);
            yy = yy + w * dot(a.y, b.y);
            sum = sum + w;
        }
        let mean = (xx + yy) / sum.mul_f64(2.0);
        let half = (xx - yy) / sum.mul_f64(2.0);
        let off = xy / sum;
        let spread = (half.square() + off.square()).sqrt();
        let lower = mean - spread;
        let upper = mean + spread;
        if !lower.is_positive() || !upper.is_finite() {
            return None;
        }
        lo = lo.min(lower.lo);
        hi = hi.max(upper.hi);
    }
    // Changing positive weights w to common weights w' at fixed poles P
    // moves a point S by a convex combination (using w') of
    // (1 - w/w') (P - S). Bound |P - S| by twice the largest pole norm
    // over the patch, then allow for moving the cubic poles at fixed w'.
    let size = frames.iter().map(|f| f.size).fold(0.0, f64::max);
    let moved = frames.iter().map(|f| f.error).fold(0.0, f64::max);
    let error = Ivl::from(moved) + Ivl::from(size).mul_f64(2.0 * WEIGHT_ROUNDING);
    let radii = Ivl::new(lo, hi).sqrt() + Ivl::new(-error.hi, error.hi);
    radii.is_finite().then_some(radii)
}

/// A circle swept obliquely gives an ellipse in a cut normal to the path.
/// Bound the angle between the centre tangent and the section normal on
/// the entire span. A loss of r (1 - cos(angle)) must fit in the tolerance.
fn normal_sections(frames: &[Frame], radii: Ivl, tol: f64) -> Option<()> {
    let n = frames.len().checked_sub(1)?;
    let chord = subtract(frames.last()?.centre, frames.first()?.centre);
    let length = norm(chord);
    if !(length.lo > tol && radii.lo > tol) {
        return None;
    }
    let along = chord.map(|v| v / length);
    // sin²(angle) <= e (2 - e) implies 1 - cos(angle) <= e.
    let e = Ivl::from(tol) / Ivl::from(radii.hi);
    let limit = Ivl::from(radii.lo) * (e * (Ivl::from(2.0) - e)).sqrt();

    // Include the binomial in each coefficient, leaving the nonnegative
    // basis t^k (1-t)^(degree-k). For centre C = P/W, the numerator
    // D = P'W - PW' of C' has degree 2n-2. Pairing i < j gives the
    // difference of centres times (j-i) at index i+j-1.
    let weights = frames
        .iter()
        .enumerate()
        .map(|(i, f)| Some(f.weight * Ivl::from(binomial(n, i).ok()?)))
        .collect::<Option<Vec<_>>>()?;
    let mut tangent = vec![boxed([0.0; 3]); (2 * n).checked_sub(1)?];
    let controls = frames.iter().zip(&weights).enumerate();
    for (i, (a, &wa)) in controls.clone() {
        for (j, (b, &wb)) in controls.clone().skip(i + 1) {
            let w = (wa * wb).mul_f64((j - i) as f64);
            let d = tangent.get_mut(i + j - 1)?;
            *d = add(*d, scale(subtract(b.centre, a.centre), w));
        }
    }

    // For section axes X,Y, |(D·X, D·Y)| >= radii.lo |D| sin(angle).
    // The projection along the chord is a lower bound on |D|. Multiply
    // both sides of the test by W and compare matching coefficients.
    // The triangle inequality then proves the bound for every t.
    for k in 0..tangent.len() + n {
        let [mut x, mut y, mut speed] = [Ivl::from(0.0); 3];
        for (i, (f, &w)) in controls.clone().take(k + 1) {
            if let Some(&d) = tangent.get(k - i) {
                let v = scale(d, w);
                x = x + dot(v, f.x);
                y = y + dot(v, f.y);
                speed = speed + dot(v, along);
            }
        }
        if !(speed.is_positive() && (x.square() + y.square()).sqrt().hi <= (speed * limit).lo) {
            return None;
        }
    }
    Some(())
}

fn across(patches: &[Vec<Patch>], along_u: bool, tol: f64, slack: f64) -> Option<Ivl> {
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
            let mut frames: Vec<Frame> = Vec::new();
            for t in 0..=n {
                let f = frame(
                    |s| {
                        let (u, v) = indices(s, t);
                        patch.cpt(u, v).ok()
                    },
                    degree,
                    frames.first().map(|f| f.weights),
                    tol,
                )?;
                // A section split into several arcs must trace the same
                // circle. Compare its centres and tangents at each join.
                if let Some(prev) = &previous {
                    let a = prev.get(t)?;
                    let end = subtract(scale(a.x, a.cos), scale(a.y, a.sin));
                    let start = add(scale(f.x, f.cos), scale(f.y, f.sin));
                    let from = add(scale(a.y, a.cos), scale(a.x, a.sin));
                    let to = subtract(scale(f.y, f.cos), scale(f.x, f.sin));
                    if norm(subtract(a.centre, f.centre)).hi > tol
                        || norm(subtract(end, start)).hi > tol
                        || norm(subtract(from, to)).hi > tol
                        || (a.end_weight / f.weight - Ivl::from(1.0)).mag() > WEIGHT_ROUNDING
                    {
                        return None;
                    }
                }
                frames.push(f);
            }
            let span = bounds(&frames)? + Ivl::new(-slack, slack);
            low = low.min(span.lo);
            high = high.max(span.hi);
            if round_up(high - low) > tol {
                return None;
            }
            normal_sections(&frames, span, tol)?;
            previous = Some(frames);
        }
    }
    (low.is_finite() && low > tol).then_some(Ivl::new(low, high))
}

pub(super) fn radius(net: &Patch, patches: &[Vec<Patch>], tol: f64) -> Option<f64> {
    let slack = if net.n() == net.p() && net.m() == net.q() {
        0.0 // Already a single Bézier patch. No knots were inserted.
    } else {
        // implicit::off_surface_bound gives |δH| <= 2γA and |δW| <= γ Wmax
        // for knot insertion, where A bounds each homogeneous coordinate.
        // For the exact point X, |X| <= 2A/Wmin. The displacement is
        // |δH - X δW| / (W + δW), with W >= Wmin by convexity.
        let (a, max) = net_size(net, crate::math::Vec3::ZERO)?;
        let min = net
            .rows()
            .flatten()
            .map(|p| p.w)
            .fold(f64::INFINITY, f64::min);
        // Below the normal range a relative rounding count is insufficient.
        if !(min > f64::MIN_POSITIVE / f64::EPSILON && a > f64::MIN_POSITIVE / f64::EPSILON) {
            return None;
        }
        let g = Ivl::from(gamma(rounding_index(net.p(), net.q())));
        let (min, max) = (Ivl::from(min), Ivl::from(max));
        let denom = min - g * max;
        if !denom.is_positive() {
            return None;
        }
        (g.mul_f64(2.0 * a) * (Ivl::from(1.0) + max / min) / denom).hi
    };
    section_radius(patches, tol, slack)
}

fn section_radius(patches: &[Vec<Patch>], tol: f64, slack: f64) -> Option<f64> {
    match (
        across(patches, true, tol, slack),
        across(patches, false, tol, slack),
    ) {
        (Some(r), None) | (None, Some(r)) => Some(r.mid()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::srf_basic::Direction;
    use crate::nurbs::srf_tool::{p1::insert_knot, p2::elevate_degree};

    // Tests built directly from Bézier patches have no knot-insertion error.
    fn radius(patches: &[Vec<Patch>], tol: f64) -> Option<f64> {
        section_radius(patches, tol, 0.0)
    }

    // A circular arc with half-angle cosine 3/5 raised from quadratic to
    // cubic in homogeneous space.
    const ARC: [(f64, f64, f64); 4] = [
        (-0.8, 0.6, 1.0),
        (-0.8 / 3.0, 2.6 / 3.0, 2.2 / 3.0),
        (0.8 / 3.0, 2.6 / 3.0, 2.2 / 3.0),
        (0.8, 0.6, 1.0),
    ];

    fn cubic(transpose: bool, pole: impl Fn(f64, f64, f64, usize) -> CPoint) -> Patch {
        let mut net = vec![vec![CPoint::ZERO; 4]; 4];
        for (i, (x, y, w)) in ARC.into_iter().enumerate() {
            for j in 0..4 {
                let (u, v) = if transpose { (j, i) } else { (i, j) };
                net[u][v] = pole(x, y, w, j);
            }
        }
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        Patch::new(net, 3, 3, knots.clone(), knots).unwrap()
    }

    fn strip(radii: [f64; 4], stretch: f64) -> Patch {
        cubic(false, |x, y, w, j| {
            CPoint::new(x * radii[j], y * radii[j] * stretch, w * j as f64 * 4.0, w)
        })
    }

    fn bend(transpose: bool) -> Patch {
        // The centre runs on a circle of radius 20 in XZ. The section
        // spans its radial direction and Y, both normal to the tangent.
        cubic(transpose, |x, y, w, j| {
            let (s, c, q) = ARC[j];
            let radial = 20.0 * w + 6.35 * x;
            CPoint::new(radial * c, 6.35 * y * q, radial * s, w * q)
        })
    }

    #[test]
    fn raised_arc_on_a_curved_spine_in_either_direction() {
        for transpose in [false, true] {
            let patch = bend(transpose);
            let r = radius(&[vec![patch]], 1e-6).unwrap();
            assert!((r - 6.35).abs() < 1e-10);
        }
    }

    #[test]
    fn equal_end_and_middle_radii_do_not_prove_constancy() {
        let varying = strip([6.35, 6.45, 6.25, 6.35], 1.0);
        assert_eq!(radius(&[vec![varying]], 1e-6), None);
        let first = strip([6.35; 4], 1.0);
        let last = strip([6.36; 4], 1.0);
        assert_eq!(radius(&[vec![first, last]], 1e-6), None);
    }

    #[test]
    fn reject_twisted_cubics_and_bad_weights() {
        let mut twisted = strip([6.35; 4], 1.0);
        // Opposite errors cancel at the middle of the arc.
        twisted.cpt_mut(1, 2).unwrap().z += 0.01;
        twisted.cpt_mut(2, 2).unwrap().z -= 0.01;
        assert_eq!(radius(&[vec![twisted]], 1e-6), None);
        for weight in [0.0, -1.0, f64::NAN] {
            let mut bad = strip([6.35; 4], 1.0);
            bad.cpt_mut(1, 2).unwrap().w = weight;
            assert_eq!(radius(&[vec![bad]], 1e-6), None);
        }
    }

    #[test]
    fn reject_ellipses_flat_sweeps_and_arcs_that_do_not_join() {
        let ellipse = strip([6.35; 4], 1.01);
        let flat = cubic(false, |x, y, w, j| {
            CPoint::new(6.35 * x + w * (j * j) as f64, 6.35 * y, 0.0, w)
        });
        assert_eq!(radius(&[vec![ellipse]], 1e-6), None);
        assert_eq!(radius(&[vec![flat]], 1e-6), None);
        let arc = || vec![strip([6.35; 4], 1.0)];
        assert_eq!(radius(&[arc(), arc()], 1e-6), None);
    }

    fn measure(patch: Patch, tol: f64) -> Option<f64> {
        use crate::kernel::Kernel;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let s = BSplineSurface::from_nurb(patch, true).into();
        super::super::round_radius(&Kernel::default(), &s, tol).unwrap()
    }

    #[test]
    fn cubic_section_on_a_quartic_spine_in_either_direction() {
        for transpose in [false, true] {
            let cubic = bend(transpose);
            let dir = if transpose {
                Direction::U
            } else {
                Direction::V
            };
            let patch = elevate_degree(&cubic, 1, dir).unwrap();
            assert!((measure(patch, 1e-6).unwrap() - 6.35).abs() < 1e-10);
        }
    }

    // The points are exact binary fractions. With perpendicular axes (a,b)
    // and (-b,a), both of length 5, weights 5,3,5 give cos = 3/5. The
    // spine interpolates the scale linearly, so the exact range is known.
    fn arc(a: f64, b: f64, shift: f64, change: f64) -> Patch {
        let net = [(-4.0, 3.0, 5.0), (0.0, 5.0, 3.0), (4.0, 3.0, 5.0)]
            .map(|(x, y, w)| {
                [0.0, 1.0]
                    .map(|z| {
                        let scale = 1.0 + z * change;
                        CPoint::new(
                            w * shift + scale * (a * x - b * y),
                            -w * shift + scale * (b * x + a * y),
                            w * z,
                            w,
                        )
                    })
                    .to_vec()
            })
            .to_vec();
        Patch::new(
            net,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap()
    }

    fn loft(radius: f64, shift: f64, rise: f64) -> Patch {
        let mut loft = arc(radius, 0.0, 0.0, 0.0);
        for i in 0..=2 {
            let p = loft.cpt_mut(i, 1).unwrap();
            p.x += shift * p.w;
            p.z = rise * p.w;
        }
        loft
    }

    #[test]
    fn a_slanted_loft_has_no_round_radius() {
        // A normal section has semiaxes 5.353 and 5.353 / sqrt(2).
        assert_eq!(measure(loft(5.353, 13.514, 13.514), 1e-6), None);
    }

    #[test]
    fn tilt_is_limited_by_the_loss_in_radius() {
        // 5 (1 - 1/sqrt(1 + shift²)) is about 0.625e-6 and 2.5e-6 mm.
        let r = measure(loft(5.0, 0.0005, 1.0), 1e-6).unwrap();
        assert!((r - 5.0).abs() < 1e-10);
        assert_eq!(measure(loft(5.0, 0.001, 1.0), 1e-6), None);
    }

    #[test]
    fn parallel_circles_on_a_bent_path_are_not_normal_sections() {
        for transpose in [false, true] {
            let skew = cubic(transpose, |x, y, w, j| {
                let t = j as f64;
                CPoint::new(x * 6.35 + w * t * t, y * 6.35, w * t * 4.0, w)
            });
            assert_eq!(measure(skew, 1e-6), None);
        }
    }

    #[test]
    fn normal_sections_at_the_ends_and_midpoint_do_not_prove_the_whole_span() {
        // Lateral shift 6t²(1-t)²: the tangent is perpendicular to the
        // section at both ends and the midpoint, but not in between.
        let straight = strip([6.35; 4], 1.0);
        let mut bent = elevate_degree(&straight, 1, Direction::V).unwrap();
        for i in 0..=3 {
            let p = bent.cpt_mut(i, 2).unwrap();
            p.x += p.w;
        }
        assert_eq!(measure(bent, 1e-6), None);
    }

    #[test]
    fn a_knot_split_preserves_the_radius_even_after_elevation() {
        let whole = arc(3.0, 4.0, 0.0, 0.0);
        for t in [0.5, 0.25] {
            let split = insert_knot(&whole, t, 1, Direction::U).unwrap();
            let raised = elevate_degree(&split, 1, Direction::U).unwrap();
            for patch in [split, raised] {
                assert!((measure(patch, 1e-6).unwrap() - 5.0).abs() < 1e-10);
            }
        }
    }

    #[test]
    fn different_parameter_speeds_do_not_interpolate_a_circle() {
        let mut patch = arc(3.0, 4.0, 0.0, 0.0);
        // Each end is still the same circle. Halfway along the spine the
        // section blends different points on those circles.
        for (i, factor) in [1.0, 2.0, 4.0].into_iter().enumerate() {
            *patch.cpt_mut(i, 1).unwrap() = patch.cpt(i, 1).unwrap().scale(factor);
        }
        assert_eq!(measure(patch, 1e-6), None);
    }

    #[test]
    fn the_radius_bounds_enclose_the_exact_spread_after_rotation_and_translation() {
        let change = 19.0 * crate::math::det::powi(2.0, -28);
        let spread = 5.0 * change;
        for (a, b, shift) in [(5.0, 0.0, 41.0), (3.0, 4.0, 0.0), (3.0, 4.0, 4096.0)] {
            let make = || arc(a, b, shift, change);
            assert_eq!(measure(make(), cad_geom::interval::next_down(spread)), None);
            assert!(measure(make(), 1e-6).is_some());
            let range = across(&[vec![make()]], true, 1e-6, 0.0).unwrap();
            assert!(range.lo <= 5.0 && range.hi >= 5.0 + spread);
        }
    }
}
