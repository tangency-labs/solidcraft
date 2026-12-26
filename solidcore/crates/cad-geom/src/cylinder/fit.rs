//! Fit an infinite cylinder with a prescribed direction to equally weighted points.
//! The radial residual is the orthogonal distance with sign (Shakarji, 1998, §3.6).

use super::{add, dot, length_and_unit, scaled, sub};
use crate::plate_layout::{angle_about, circle_fit};
use crate::vec_geom::Vec2Geom;
use crate::vector::unit_ortho_vectors;
use cad_values::Vec2;
use std::f64::consts::TAU;

/// Largest move of the axis, in radii, when its point is rounded to world coordinates.
const MAX_ROUNDING: f64 = 1e-6;

/// Evidence for a fixed-direction fit. All lengths use the input units.
#[derive(Clone, Copy, Debug)]
pub struct CylinderFit {
    /// Point on the axis at the axial station of the first sample.
    pub origin: [f64; 3],
    /// Unit vector along the supplied direction.
    pub axis: [f64; 3],
    /// Mean distance to the fitted line.
    pub radius: f64,
    /// Number of samples, including repeats. No outliers are removed.
    pub count: usize,
    /// Root mean square of radial distance minus radius.
    pub rms: f64,
    /// Minimum and maximum signed residual, positive outside.
    pub residual_range: [f64; 2],
    /// Smallest arc containing the sample directions, in radians. A regularly
    /// sampled ring spans one turn minus one sample interval.
    pub span: f64,
    /// Linearised radius standard deviation per unit of independent radial noise.
    /// Above one the fit amplifies noise, even if its residuals vanish.
    /// It describes the circle that was found. On an arc about as deep as its noise,
    /// or shallower, that can be a much smaller circle than the real one, and this
    /// factor and `rms` then look better than the radius is. Compare the arc's depth
    /// with `rms` before relying on the radius.
    pub radius_noise_factor: f64,
}

/// Project perpendicular to the given direction, seed with the algebraic circle
/// and refine the centre by Gauss–Newton on true distances. The radius is solved
/// exactly at each centre. Returns None for invalid input, deficient support,
/// a sample on the trial axis, non-finite arithmetic or failure to converge.
/// Also None where the error has no strict minimum, only a saddle, and for
/// coordinates so large that rounding moves the axis by over 1e-6 of the radius.
/// A single ring suffices because the direction is supplied.
#[must_use]
pub fn fit_along(points: &[[f64; 3]], direction: [f64; 3]) -> Option<CylinderFit> {
    let &anchor = points.first()?;
    if points.len() < 3 {
        return None;
    }
    let (_, normal) = length_and_unit(direction)?;
    let [axis, x, y] = unit_ortho_vectors(normal, None).ok()?;
    let mut section = Vec::new();
    section.try_reserve_exact(points.len()).ok()?;
    for &point in points {
        let local = sub(point, anchor);
        let u = dot(local, x);
        let v = dot(local, y);
        if !u.is_finite() || !v.is_finite() {
            return None;
        }
        section.push(Vec2::new(u, v));
    }
    let (mut centre, _, _) = circle_fit(&section)?;
    // Bound the work on poorly conditioned or non-circular sections.
    for _ in 0..32 {
        let step = linearise(&section, centre)?;
        if step.delta.length() <= step.radius * 1e-12 {
            if !step.is_minimum {
                return None;
            }
            let origin = add(anchor, add(scaled(x, centre.x), scaled(y, centre.y)));
            // The axis as returned: far from the world origin its point is rounded.
            let local = sub(origin, anchor);
            let kept = Vec2::new(dot(local, x), dot(local, y));
            let moved = (kept - centre).length();
            if !moved.is_finite() || moved > step.radius * MAX_ROUNDING {
                return None;
            }
            let fitted = linearise(&section, kept)?;
            return Some(CylinderFit {
                origin,
                axis,
                radius: fitted.radius,
                count: points.len(),
                rms: fitted.rms,
                residual_range: fitted.range,
                span: sampled_span(&section, kept)?,
                radius_noise_factor: fitted.factor,
            });
        }
        centre += step.delta;
    }
    None
}

struct Step {
    delta: Vec2,
    radius: f64,
    range: [f64; 2],
    rms: f64,
    factor: f64,
    /// The squared error curves up in every direction here, so that no step means a minimum.
    is_minimum: bool,
}

fn linearise(points: &[Vec2], centre: Vec2) -> Option<Step> {
    let n = points.len() as f64;
    let mut radius = 0.0;
    let mut mean = Vec2::ZERO;
    for &point in points {
        let offset = point - centre;
        let d = offset.length();
        if d <= 0.0 || !d.is_finite() {
            return None;
        }
        radius += d;
        mean += offset * (1.0 / d);
    }
    radius /= n;
    mean = mean * (1.0 / n);
    // Subtracting the mean direction eliminates the free radius column.
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    // What the bend of each distance adds to half the second derivative of the squared error.
    let (mut bend_xx, mut bend_xy, mut bend_yy) = (0.0, 0.0, 0.0);
    let mut rhs = Vec2::ZERO;
    let (mut lo, mut hi, mut sum) = (f64::INFINITY, f64::NEG_INFINITY, 0.0);
    for &point in points {
        let offset = point - centre;
        let d = offset.length();
        let error = d - radius;
        let direction = offset * (1.0 / d);
        let bend = error / d;
        bend_xx += bend * direction.y * direction.y;
        bend_xy -= bend * direction.x * direction.y;
        bend_yy += bend * direction.x * direction.x;
        let u = direction - mean;
        xx += u.x * u.x;
        xy += u.x * u.y;
        yy += u.y * u.y;
        rhs += u * error;
        sum += error * error;
        lo = lo.min(error);
        hi = hi.max(error);
    }
    let det = xx * yy - xy * xy;
    // Same relative rank floor as circle_fit, now on the centred Jacobian.
    if !det.is_finite() || det <= 1e-12 * (xx + yy) * (xx + yy) {
        return None;
    }
    let (cxx, cxy, cyy) = (xx + bend_xx, xy + bend_xy, yy + bend_yy);
    let is_minimum = cxx > 0.0 && cxx * cyy - cxy * cxy > 1e-12 * (cxx + cyy) * (cxx + cyy);
    let inverse = |v: Vec2| Vec2::new((yy * v.x - xy * v.y) / det, (xx * v.y - xy * v.x) / det);
    // The radius row of the inverse normal matrix after eliminating the centre.
    let factor = (1.0 / n + mean.dot(inverse(mean))).sqrt();
    let delta = inverse(rhs);
    if ![factor, sum, delta.x, delta.y]
        .into_iter()
        .all(f64::is_finite)
    {
        return None;
    }
    Some(Step {
        delta,
        radius,
        range: [lo, hi],
        rms: (sum / n).sqrt(),
        factor,
        is_minimum,
    })
}

fn sampled_span(points: &[Vec2], centre: Vec2) -> Option<f64> {
    let mut angles = Vec::new();
    angles.try_reserve_exact(points.len()).ok()?;
    angles.extend(points.iter().map(|&p| angle_about(centre, p)));
    angles.sort_unstable_by(f64::total_cmp);
    let seam = TAU - (*angles.last()? - *angles.first()?);
    let gap = angles
        .iter()
        .zip(angles.iter().skip(1))
        .map(|(a, b)| b - a)
        .fold(seam, f64::max);
    Some(TAU - gap)
}
