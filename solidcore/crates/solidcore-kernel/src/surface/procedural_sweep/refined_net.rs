//! Refine the axial lift of an invariant screw while preserving its rational angular chart.
//!
//! Restricting an arc's Bernstein denominator by its polar form preserves the original
//! angle at every parameter. The symmetric subarc lift approximation uses that same
//! denominator. Its closed-form lift bound survives the increasing reparameterization.
//! Every stored homogeneous coefficient is enclosed, including at the shared endpoints.
//! Allocation is bounded by the ordinary screw builder's station and control-net limits.

use super::{atan_ivl, lift_error_bound, ProceduralSweep, ScrewAxialLift};
use crate::blend::fillet_section::interval::box3::{
    add, boxed, cross, dot, norm, scale, subtract, Box3,
};
use crate::blend::fillet_section::interval::{sin_cos_certified, tan_certified, Ivl};
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::CPoint;
use crate::nurbs::srf_basic::Surface as Nurbs;
use std::f64::consts::TAU;

mod cubic;

pub(super) fn cubic_subdivisions(d: &ProceduralSweep, limit: usize, budget: f64) -> Result<usize> {
    let motion = d.screw().ok_or_else(|| bad("expected a screw motion"))?;
    cubic::subdivisions(&d.taus, motion.pitch(), limit, budget)
}

const OP: &str = "surface::procedural_sweep::refined_net";

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// Choose a uniform subdivision of each original span. Across a cell of parameter
/// width 1/n, the turn advances at most 4 tau/n since atan has derivative at most one.
pub(super) fn subdivisions(d: &ProceduralSweep, max_spans: usize, budget: f64) -> Result<usize> {
    let max_pieces = max_spans
        .checked_div(d.taus.len())
        .ok_or_else(|| bad("a screw refinement needs angular spans"))?;
    let motion = d.screw().ok_or_else(|| bad("expected a screw motion"))?;
    let lambda = Ivl::from(motion.pitch().abs()) / Ivl::checked(TAU, TAU);
    let tau = d.taus.iter().copied().fold(0.0_f64, f64::max);
    for n in 1..=max_pieces {
        let sub_tau = tan_certified(Ivl::from(tau) / Ivl::from(n as f64));
        if (lambda * Ivl::from(lift_error_bound(sub_tau.hi))).hi <= budget {
            return Ok(n);
        }
    }
    Err(bad("screw refinement exceeds its station budget"))
}

fn atan(x: Ivl) -> Ivl {
    let endpoint = |value: f64| {
        let y = atan_ivl(Ivl::from(value.abs()));
        if value < 0.0 {
            Ivl::new(-y.hi, -y.lo)
        } else {
            y
        }
    };
    Ivl::new(endpoint(x.lo).lo, endpoint(x.hi).hi)
}

#[derive(Clone, Copy)]
struct Column {
    sin: Ivl,
    cos: Ivl,
    weight: Ivl,
    radial_scale: Ivl,
    lift: Ivl,
}

/// The ideal arc coefficients for a restriction of an original span. The
/// circle's middle control point is divided by C = B / sqrt(A D), where
/// A, B, D are the restricted denominator's Bernstein coefficients.
fn subarc(a: Ivl, b: Ivl, parent: Ivl, tau: Ivl, lambda: Ivl) -> Result<[Column; 3]> {
    let one = Ivl::from(1.0);
    let two = Ivl::from(2.0);
    let half = Ivl::from(0.5);
    let c = (one - tau * tau) / (one + tau * tau);
    let polar =
        |s: Ivl, t: Ivl| (one - s) * (one - t) + c * ((one - s) * t + s * (one - t)) + s * t;
    let weights = [polar(a, a), polar(a, b), polar(b, b)];
    if weights.iter().any(|w| !w.is_finite() || w.lo <= 0.0) {
        return Err(bad("screw subarc denominator is not positive"));
    }
    let [w0, w1, w2] = weights;
    let [lo, hi] = [a, b].map(|s| parent + two * atan(tau * (two * s - one)));
    let column = |angle, weight, radial_scale| {
        let (sin, cos) = sin_cos_certified(angle);
        Column {
            sin,
            cos,
            weight,
            radial_scale,
            lift: lambda * angle,
        }
    };
    Ok([
        column(lo, w0, one),
        column((lo + hi) * half, w1, (w0 * w2).sqrt() / w1),
        column(hi, w2, one),
    ])
}

/// Bound the rational point error globally using the maximum component error
/// of the homogeneous points, the minimum stored weight and the ideal
/// Euclidean reach. Positive B-spline basis functions sum to one.
#[derive(Default)]
struct CoefficientError {
    numerator: f64,
    weight: f64,
    ideal_reach: f64,
    min_actual_weight: Option<f64>,
}

impl CoefficientError {
    fn include(&mut self, h: Box3, w: Ivl, actual: CPoint) -> Result<()> {
        if !w.is_finite()
            || w.lo <= 0.0
            || !actual.w.is_finite()
            || actual.w <= 0.0
            || h.iter().any(|x| !x.is_finite())
        {
            return Err(bad("invalid homogeneous screw coefficient"));
        }
        let delta = subtract(
            h,
            [
                Ivl::from(actual.x),
                Ivl::from(actual.y),
                Ivl::from(actual.z),
            ],
        );
        self.numerator = self.numerator.max(norm(delta).hi);
        self.weight = self.weight.max((Ivl::from(actual.w) - w).mag());
        self.ideal_reach = self.ideal_reach.max((norm(h) / w).hi);
        self.min_actual_weight = Some(self.min_actual_weight.map_or(actual.w, |a| a.min(actual.w)));
        Ok(())
    }

    fn bound(&self) -> Ivl {
        (Ivl::from(self.numerator) + Ivl::from(self.weight) * Ivl::from(self.ideal_reach))
            / Ivl::from(self.min_actual_weight.unwrap_or(0.0))
    }
}

/// Pointwise distance of two positive-weight nets in the same parameter chart.
pub(super) fn chart_distance(actual: &Nurbs, rebuilt: &Nurbs) -> Result<Option<Ivl>> {
    if actual.array_sizes() != rebuilt.array_sizes()
        || actual.degrees() != rebuilt.degrees()
        || actual.u_knots() != rebuilt.u_knots()
        || actual.v_knots() != rebuilt.v_knots()
    {
        return Ok(None);
    }
    let mut error = CoefficientError::default();
    for (stored, expected) in actual.rows().flatten().zip(rebuilt.rows().flatten()) {
        if [stored.w, expected.w]
            .into_iter()
            .any(|w| !(w.is_finite() && w > 0.0))
        {
            return Ok(None);
        }
        error.include(
            [
                Ivl::from(expected.x),
                Ivl::from(expected.y),
                Ivl::from(expected.z),
            ],
            Ivl::from(expected.w),
            *stored,
        )?;
    }
    Ok(Some(error.bound()))
}

pub(super) struct RefinedNet {
    pub(super) net: BSplineSurface,
    pub(super) normal_offset_error: f64,
    pub(super) fitted_profile_error: f64,
}

/// Construct the refined net with bounds to the exact offset and the ideal
/// sweep of its fitted profile. The exact evaluator uses the stored axis,
/// while the net uses its exact normalization. Enclose that difference in
/// both bounds.
pub(super) fn build(
    k: &Kernel,
    d: &ProceduralSweep,
    divisions: usize,
    max_spans: usize,
    max_points: usize,
    lift: ScrewAxialLift,
) -> Result<RefinedNet> {
    let cubic = lift == ScrewAxialLift::Cubic;
    let motion = d.screw().ok_or_else(|| bad("expected a screw motion"))?;
    let normal = d
        .normal
        .as_ref()
        .ok_or_else(|| bad("expected a normal-offset screw"))?;
    let profile = d.profile.canonical()?;
    let spans = d
        .taus
        .len()
        .checked_mul(divisions)
        .filter(|&n| n > 0 && n <= max_spans)
        .ok_or_else(|| bad("invalid screw subdivision count"))?;
    let station_count = spans
        .checked_add(1)
        .ok_or_else(|| bad("screw station count overflow"))?;
    let degree: usize = if cubic { 3 } else { 2 };
    let columns = spans
        .checked_mul(degree)
        .and_then(|n| n.checked_add(1))
        .ok_or_else(|| bad("screw control count overflow"))?;
    if profile
        .control_points
        .len()
        .checked_mul(columns)
        .is_none_or(|n| n > max_points)
    {
        return Err(bad("refined screw control net exceeds its size budget"));
    }
    let origin = boxed(motion.origin().to_array());
    let raw_axis = boxed(motion.axis().to_array());
    let axis_sq = dot(raw_axis, raw_axis);
    let length = axis_sq.sqrt();
    if !length.is_finite() || length.lo <= 0.0 {
        return Err(bad("invalid screw axis"));
    }
    let axis = scale(raw_axis, Ivl::from(1.0) / length);
    let lambda = Ivl::from(motion.pitch()) / Ivl::checked(TAU, TAU);
    let mut stations = Vec::new();
    stations
        .try_reserve_exact(station_count)
        .map_err(|_| bad("cannot allocate refined screw stations"))?;
    let mut arcs = Vec::new();
    let mut cubic_arcs = Vec::new();
    if cubic {
        cubic_arcs
            .try_reserve_exact(spans)
            .map_err(|_| bad("cannot allocate cubic screw spans"))?;
    } else {
        arcs.try_reserve_exact(spans)
            .map_err(|_| bad("cannot allocate refined screw spans"))?;
    }
    let mut lift_error = 0.0_f64;
    for (parent, &tau) in d.stations.windows(2).zip(&d.taus) {
        k.check_cancelled(OP)?;
        let [start, end] = *parent else {
            return Err(bad("invalid screw span"));
        };
        let width = Ivl::from(end) - Ivl::from(start);
        let mid = (Ivl::from(end) + Ivl::from(start)) * Ivl::from(0.5);
        let to_unit = |x: f64| {
            let interval = (Ivl::from(x) - Ivl::from(start)) / width;
            Ivl::new(interval.lo.max(0.0), interval.hi.min(1.0))
        };
        let mut left = start;
        if stations.is_empty() {
            stations.push(start);
        }
        for j in 1..=divisions {
            let right = if j == divisions {
                end
            } else {
                start + (end - start) * (j as f64 / divisions as f64)
            };
            if !(left < right && right <= end) {
                return Err(bad("rounded screw subdivision is not ordered"));
            }
            let unit_left = if left == start {
                Ivl::from(0.0)
            } else {
                to_unit(left)
            };
            let unit_right = if right == end {
                Ivl::from(1.0)
            } else {
                to_unit(right)
            };
            if cubic {
                let (arc, bound) =
                    cubic::subarc(unit_left, unit_right, mid, Ivl::from(tau), lambda)?;
                lift_error = lift_error.max(bound);
                cubic_arcs.push(arc);
            } else {
                let actual_width = (Ivl::from(right) - Ivl::from(left)) / width;
                let sub_tau = tan_certified(Ivl::from(tau) * actual_width);
                lift_error = lift_error.max(lift_error_bound(sub_tau.hi));
                arcs.push(subarc(unit_left, unit_right, mid, Ivl::from(tau), lambda)?);
            }
            stations.push(right);
            left = right;
        }
    }
    let mut error = CoefficientError::default();
    let mut reach = 0.0_f64;
    let mut rows = Vec::new();
    rows.try_reserve_exact(profile.control_points.len())
        .map_err(|_| bad("cannot allocate refined screw control rows"))?;
    for p in profile.control_points {
        k.check_cancelled(OP)?;
        let arm = subtract(boxed(p.to_array()), origin);
        let along = scale(axis, dot(axis, arm));
        let radial = subtract(arm, along);
        let tangent = cross(axis, radial);
        reach = reach.max(norm(arm).hi);
        let base = add(origin, along);
        let mut row: Vec<CPoint> = Vec::new();
        row.try_reserve_exact(columns)
            .map_err(|_| bad("cannot allocate a refined screw control row"))?;
        for (span, arc) in cubic_arcs.iter().enumerate() {
            for (j, c) in arc.iter().enumerate() {
                let rotated = add(scale(radial, c.cos), scale(tangent, c.sin));
                let h = add(add(scale(base, c.weight), rotated), scale(axis, c.lift));
                let actual = if j == 0 && span > 0 {
                    *row.last()
                        .ok_or_else(|| bad("missing shared cubic screw control"))?
                } else {
                    let [x, y, z] = h.map(Ivl::mid);
                    let actual = CPoint::new(x, y, z, c.weight.mid());
                    row.push(actual);
                    actual
                };
                error.include(h, c.weight, actual)?;
            }
        }
        for (span, arc) in arcs.iter().enumerate() {
            for (j, c) in arc.iter().enumerate() {
                let turned = add(scale(radial, c.cos), scale(tangent, c.sin));
                let point = add(
                    add(base, scale(turned, c.radial_scale)),
                    scale(axis, c.lift),
                );
                let h = scale(point, c.weight);
                let actual = if j == 0 && span > 0 {
                    *row.last()
                        .ok_or_else(|| bad("missing shared screw control"))?
                } else {
                    let [x, y, z] = h.map(Ivl::mid);
                    let actual = CPoint::new(x, y, z, c.weight.mid());
                    row.push(actual);
                    actual
                };
                error.include(h, c.weight, actual)?;
            }
        }
        rows.push(row);
    }
    let u: Vec<_> = profile
        .knots
        .iter()
        .zip(profile.knot_multiplicities)
        .flat_map(|(&knot, count)| std::iter::repeat_n(knot, count))
        .collect();
    let v: Vec<_> = stations
        .iter()
        .enumerate()
        .flat_map(|(i, &knot)| {
            std::iter::repeat_n(
                knot,
                if i == 0 || i == spans {
                    degree + 1
                } else {
                    degree
                },
            )
        })
        .collect();
    let net = BSplineSurface::from_nurb(Nurbs::new(rows, 1, degree, u.clone(), v.clone())?, false);
    let installed = net
        .gw_nurb()
        .ok_or_else(|| bad("missing refined screw net"))?;
    let same = |a: &[f64], b: &[f64]| {
        a.iter()
            .map(|f| f.to_bits())
            .eq(b.iter().map(|f| f.to_bits()))
    };
    if !same(installed.u_knots(), &u) || !same(installed.v_knots(), &v) {
        return Err(bad("refined screw knots changed after construction"));
    }
    let one = Ivl::from(1.0);
    let angles = d.stations.iter().fold(0.0_f64, |m, a| m.max(a.abs())) + 1.0;
    let profile_error = Ivl::from(normal.profile_bound);
    let axis_error = (Ivl::from((length - one).mag())
        + Ivl::from(2.0) * Ivl::from((axis_sq - one).mag()))
        * (Ivl::from(reach) + profile_error)
        + Ivl::from(lambda.mag()) * Ivl::from((length - one).mag()) * Ivl::from(angles);
    let controls = error.bound();
    let lift = Ivl::from(lambda.mag()) * Ivl::from(lift_error);
    let evaluation = Ivl::from(net_evaluation_rounding(&net)?);
    let floor = Ivl::from(d.floor()?);
    let normal_offset = controls + profile_error + axis_error + lift + evaluation + floor;
    let fitted_profile = controls + axis_error + lift + evaluation + floor;
    if !normal_offset.is_finite() || normal_offset.hi <= 0.0 || !fitted_profile.is_finite() {
        return Err(bad("refined screw bound is not finite"));
    }
    Ok(RefinedNet {
        net,
        normal_offset_error: normal_offset.hi,
        fitted_profile_error: fitted_profile.hi,
    })
}

/// Enclose evaluation rounding of a degree-(1,2) tensor net with simple
/// profile knots and double internal turn knots. The actual local knot widths feed the shared
/// degree-one quotient bound. For a quadratic Bezier cell every quotient in
/// the two Cox levels has that same denominator; the endpoint basis values
/// are products of two quotients, and the middle is their two-product sum.
/// The returned bound is physical distance, including rational division.
fn net_evaluation_rounding(net: &BSplineSurface) -> Result<f64> {
    use crate::nurbs::knots::linear_basis_quotient_rounding;
    use crate::nurbs::math::{gamma, UNIT};
    let bad = |reason| SolidError::invalid_input(OP, reason);
    let c = net.canonical()?;
    let (u_degree, v_degree) = (c.u_degree, c.v_degree);
    let largest_degree = u_degree.max(v_degree);
    if !matches!((u_degree, v_degree), (1, 2) | (2, 1) | (1, 3) | (3, 1)) {
        return Err(bad(
            "runtime bound requires a linear profile and a quadratic or cubic angular chart",
        ));
    }
    let count = |knots: &[f64], multiplicities: &[usize], degree: usize| -> Result<usize> {
        if knots.len() < 2
            || knots.len() != multiplicities.len()
            || multiplicities.iter().enumerate().any(|(i, &m)| {
                m != if i == 0 || i + 1 == knots.len() {
                    degree + 1
                } else {
                    degree
                }
            })
        {
            return Err(bad("runtime bound requires Bezier cell multiplicities"));
        }
        knots
            .len()
            .checked_sub(1)
            .and_then(|n| n.checked_mul(degree))
            .and_then(|n| n.checked_add(1))
            .ok_or_else(|| bad("runtime dimensions overflow"))
    };
    let (nu, nv, control) = net.control_points()?;
    if nu != count(&c.u_knots, &c.u_multiplicities, u_degree)?
        || nv != count(&c.v_knots, &c.v_multiplicities, v_degree)?
    {
        return Err(bad("runtime bound has unexpected control dimensions"));
    }
    let mut wmin = f64::INFINITY;
    let mut wmax = 0.0_f64;
    let mut hmax = 0.0_f64;
    for h in &control {
        if !(h.w.is_finite() && h.w > 0.0 && h.x.is_finite() && h.y.is_finite() && h.z.is_finite())
        {
            return Err(bad(
                "runtime bound requires finite positive homogeneous weights",
            ));
        }
        wmin = wmin.min(h.w);
        wmax = wmax.max(h.w);
        hmax = hmax.max(h.x.abs()).max(h.y.abs()).max(h.z.abs());
    }
    let tiny = Ivl::from(f64::from_bits(1));
    let u = Ivl::from(UNIT);
    let one = Ivl::from(1.0);
    // The stored chart may swap the two axes. Use the larger operation count.
    let g = gamma(if largest_degree == 3 { 20 } else { 14 });
    let gamma_sum = Ivl::checked(g, g);
    let max_quotient = |knots: &[f64]| -> Result<Ivl> {
        let mut result = Ivl::from(0.0);
        for pair in knots.windows(2) {
            let [a, b] = *pair else {
                return Err(bad("invalid knot span"));
            };
            let current = linear_basis_quotient_rounding(Ivl::from(b) - Ivl::from(a));
            if !current.hi.is_finite() || current.hi >= 0.5 {
                return Err(bad("basis quotient rounding is not proved below one half"));
            }
            result = result.hull(current);
        }
        Ok(result)
    };
    let quadratic_error = |en: Ivl| -> Result<Ivl> {
        let product = Ivl::from(2.0) * en + en * en + u * (one + en) * (one + en) + tiny;
        let middle =
            Ivl::from(2.0) * product + u * (Ivl::from(2.0) + Ivl::from(2.0) * product) + tiny;
        if !middle.hi.is_finite() || middle.hi >= 0.5 {
            return Err(bad("quadratic basis rounding is not proved below one half"));
        }
        Ok(middle)
    };
    let eu = max_quotient(&c.u_knots)?;
    let ev = max_quotient(&c.v_knots)?;
    let cubic_error = |q: Ivl| -> Result<Ivl> {
        let quadratic = quadratic_error(q)?;
        let product = quadratic + q + quadratic * q + u * (one + quadratic) * (one + q) + tiny;
        let both = Ivl::from(2.0) * product;
        let total = both + u * (Ivl::from(2.0) + both) + tiny;
        if !total.hi.is_finite() || total.hi >= 0.5 {
            return Err(bad("cubic basis rounding is not proved below one half"));
        }
        Ok(total)
    };
    let extend_error = |degree, q| match degree {
        3 => cubic_error(q),
        2 => quadratic_error(q),
        _ => Ok(q),
    };
    let eu = extend_error(u_degree, eu)?;
    let ev = extend_error(v_degree, ev)?;
    let tensor = eu + ev + eu * ev + u * (one + eu) * (one + ev) + tiny;
    let terms = Ivl::from(if largest_degree == 3 { 8.0 } else { 6.0 });
    let bottom = Ivl::from(if largest_degree == 3 { 64.0 } else { 32.0 }) * tiny;
    let factor = terms * tensor + gamma_sum * (one + terms * tensor);
    let eh = factor * Ivl::from(hmax) + bottom;
    let ew = factor * Ivl::from(wmax) + bottom;
    let den = Ivl::from(wmin) - ew;
    if den.lo < f64::MIN_POSITIVE {
        return Err(bad("runtime weight denominator not normal and positive"));
    }
    // Surface::eval forms reciprocal_w then multiplies each coordinate, so
    // division-to-Euclidean has two roundings. Prove the reciprocal normal
    // even at the largest possible denominator before applying gamma_2.
    let reciprocal_min = one / (Ivl::from(wmax) + ew);
    if reciprocal_min.lo < f64::MIN_POSITIVE {
        return Err(bad("runtime weight reciprocal is not proved normal"));
    }
    let magnitude = Ivl::from(hmax) / Ivl::from(wmin);
    let g2 = gamma(2);
    let error =
        (eh + magnitude * ew) / den + Ivl::checked(g2, g2) * (Ivl::from(hmax) + eh) / den + tiny;
    let distance = (Ivl::from(3.0) * error * error).sqrt();
    if !distance.hi.is_finite() {
        return Err(bad("runtime evaluation error is not finite"));
    }
    Ok(distance.hi)
}
