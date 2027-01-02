//! The fixed meridian of a shared station between two offset screw-wall pieces.

use super::section_order::{Affine, Flank};
use super::{NormalOffsetSource, ProceduralSweep};
use crate::blend::fillet_section::interval::{sin_cos_certified, tan_certified, Ivl};
use crate::blend::fillet_section::tay::Tay;
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::knots::linear_basis_quotient_rounding;

const OP: &str = "surface::procedural_sweep::meridian_separator";

fn invalid(message: &'static str) -> SolidError {
    SolidError::invalid_input(OP, message)
}

#[derive(Clone, Copy)]
struct Chart {
    center: Ivl,
    width: Ivl,
    center_tangent: Ivl,
    phase_tangent: Ivl,
    swap: bool,
}

fn chart(sweep: &ProceduralSweep, station: f64, correction: Ivl) -> Option<Chart> {
    let (a, b, swap) = sweep.definition_map();
    if a != [0.0, 0.0] || b != [1.0, 1.0] {
        return None;
    }
    let station = Ivl::from(station);
    let angle = station - correction;
    let (span, &half) = sweep
        .stations()
        .windows(2)
        .zip(sweep.half_angles())
        .find(|(span, _)| matches!(span, [a, b] if *a <= angle.lo && angle.hi <= *b))?;
    let [first, last] = *span else {
        return None;
    };
    let first = Ivl::from(first);
    let last = Ivl::from(last);
    let center = (first + last) / Ivl::from(2.0);
    let width = last - first;
    let center_tangent = tan_certified(Ivl::from(half) / Ivl::from(2.0));
    let phase_tangent = tan_certified((station - center) / Ivl::from(2.0));
    if !center_tangent.lo.is_finite()
        || center_tangent.lo <= 0.0
        || !center_tangent.hi.is_finite()
        || !phase_tangent.mag().is_finite()
    {
        return None;
    }
    Some(Chart {
        center,
        width,
        center_tangent,
        phase_tangent,
        swap,
    })
}

impl Chart {
    fn parameter(self, q: Tay<Ivl>) -> Result<Tay<Ivl>> {
        let constant = |c| Tay::of_terms(c, Ivl::from(0.0));
        let a = constant(self.phase_tangent);
        let d = constant(Ivl::from(1.0)) - a * q;
        if d.at(0).lo <= 0.0 {
            return Err(invalid("the fixed meridian has no regular angular chart"));
        }
        Ok(constant(self.center)
            + constant(self.width / (Ivl::from(2.0) * self.center_tangent)) * (a + q) / d)
    }
}

fn coordinate(v: Vec3) -> [Ivl; 3] {
    [Ivl::from(v.x), Ivl::from(v.y), Ivl::from(v.z)]
}

/// Whether every point lies within `tolerance` of the specified radial meridian,
/// on its positive half. A spline with positive weights inherits the bound
/// when its Euclidean control points pass this test.
#[must_use]
pub fn controls_in_meridian(
    points: &[Vec3],
    [origin, axis, radial]: [Vec3; 3],
    station: f64,
    tolerance: f64,
) -> bool {
    let (sin, cos) = sin_cos_certified(Ivl::from(station));
    let angular = axis.cross(radial);
    !points.is_empty()
        && points.iter().all(|point| {
            let dot = |e: Vec3| {
                coordinate(*point)
                    .into_iter()
                    .zip(coordinate(origin))
                    .zip(coordinate(e))
                    .fold(Ivl::from(0.0), |sum, ((p, o), e)| sum + (p - o) * e)
            };
            let (x, y) = (dot(radial), dot(angular));
            let signed = y * cos - x * sin;
            signed.mag() <= tolerance && (x * cos + y * sin).lo > 0.0
        })
}

fn closest(value: Ivl) -> (f64, f64) {
    let mid = value.mid();
    (mid, (value - Ivl::from(mid)).mag())
}

fn polyline(points: &[Vec3], knots: &[f64], dim: u64) -> Result<Curve> {
    let mut multiples = vec![1; knots.len()];
    if let Some(first) = multiples.first_mut() {
        *first = 2;
    }
    if let Some(last) = multiples.last_mut() {
        *last = 2;
    }
    let curve = BSplineCurve::create_canonical(&CanonicalData {
        dim,
        degree: 1,
        control_points: points,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &multiples,
        knots,
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })?;
    let made = curve.canonical()?;
    if !made
        .knots
        .iter()
        .map(|value| value.to_bits())
        .eq(knots.iter().map(|value| value.to_bits()))
        || !made
            .control_points
            .iter()
            .zip(points)
            .all(|(a, b)| a.x == b.x && a.y == b.y && (dim == 2 || a.z == b.z))
        || made.control_points.len() != points.len()
        || made.knot_multiplicities != multiples
        || !made.weights.is_empty()
    {
        return Err(invalid(
            "the stored meridian curve changed during construction",
        ));
    }
    Ok(Curve::from(curve))
}

/// One fixed-world meridian and its two parameter curves, all over the same
/// source interval between the target radii of the adjacent cylindrical lands.
/// Callers verify the station and the source face ownership before using it.
///
/// # Errors
/// An invalid section, an unproved radial root, or exhaustion of the fit budget.
pub fn build_meridian_separator(
    k: &Kernel,
    targets: [&ProceduralSweep; 2],
    radial: Vec3,
    station: f64,
    radii: [Ivl; 2],
    tolerance: f64,
) -> Result<Option<[Curve; 3]>> {
    let [a, b] = targets;
    let (Some(motion), Some(sa), Some(sb)) = (
        a.screw(),
        a.normal_offset_source(),
        b.normal_offset_source(),
    ) else {
        return Ok(None);
    };
    if sa != sb || a.screw() != b.screw() || !tolerance.is_finite() || tolerance <= 0.0 {
        return Ok(None);
    }
    let NormalOffsetSource {
        points: [start, end],
        parameters: [w0, w1],
        distance,
    } = sa;
    let axis = motion.axis();
    let origin = motion.origin();
    let lead =
        Ivl::from(motion.pitch()) / Ivl::checked(std::f64::consts::TAU, std::f64::consts::TAU);
    // The operation's recognized source plane is cardinal. This also makes
    // the phase/frame reconstruction a unit-axis orbit without a scale defect.
    let cardinals = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
    if !cardinals.contains(&axis) || !cardinals.contains(&radial) || axis.dot(radial) != 0.0 {
        return Ok(None);
    }
    let section = sa.section(motion)?;
    let extent_a = a.profile().natural_interval();
    let extent_b = b.profile().natural_interval();
    let width = Ivl::from(w1) - Ivl::from(w0);
    let x = |w| (Ivl::from(w) - Ivl::from(w0)) / width;
    let range = Ivl::new(
        x(extent_a.min().max(extent_b.min())).hi,
        x(extent_a.max().min(extent_b.max())).lo,
    );
    let dot = |p: Vec3| {
        coordinate(p)
            .into_iter()
            .zip(coordinate(radial))
            .fold(Ivl::from(0.0), |sum, (x, y)| sum + x * y)
    };
    let fixed = |value| Affine {
        origin: value,
        rate: Ivl::from(0.0),
    };
    let flank = Flank {
        section,
        radius: Affine {
            origin: dot(start) - dot(origin),
            rate: dot(end) - dot(start),
        },
        distance: fixed(Ivl::from(distance)),
        slide: None,
        radial,
        cancel: k.cancel.clone(),
    };
    let root = |radius| {
        flank
            .inverse(range, fixed(radius), Ivl::from(0.0))
            .map(|r| r.parameter())
    };
    let (root_a, root_b) = (root(radii[0])?, root(radii[1])?);
    let range = root_a.hull(root_b);
    let phase = flank
        .section
        .meridian_bounds(range.lo, range.hi, radial)?
        .phase;
    let (Some(a_chart), Some(b_chart)) = (chart(a, station, phase), chart(b, station, phase))
    else {
        return Ok(None);
    };
    let [span_a, span_b] = [a_chart, b_chart];
    let (s, c) = sin_cos_certified(Ivl::from(station));
    let [rx, ry, rz] = coordinate(radial);
    let [fx, fy, fz] = coordinate(axis.cross(radial));
    let [ex, ey, ez] = [rx * c + fx * s, ry * c + fy * s, rz * c + fz * s];
    let world = |radius: Ivl, height: Ivl| {
        let [ax, ay, az] = coordinate(axis);
        let [ox, oy, oz] = coordinate(origin);
        let h = height + lead * Ivl::from(station);
        [
            ox + ax * h + ex * radius,
            oy + ay * h + ey * radius,
            oz + az * h + ez * radius,
        ]
    };
    let stored_bound = Ivl::from(a.bound().max(b.bound())) + Ivl::from(a.floor()?.max(b.floor()?));
    let usable = (Ivl::from(tolerance) - stored_bound).lo;
    if !(usable > 0.0) {
        return Ok(None);
    }
    let [source_speed, angular_speed] = flank.section.speed_upper_bounds(range)?;
    let angular_rate = |chart: Chart| (Ivl::from(4.0) * chart.center_tangent / chart.width).hi;
    let time_speed =
        (Ivl::from(angular_speed) * Ivl::from(angular_rate(span_a).max(angular_rate(span_b)))).hi;
    let mut stack = vec![(range, 0)];
    let mut cells = Vec::new();
    while let Some((cell, depth)) = stack.pop() {
        k.check_cancelled(OP)?;
        let enclosure = flank.section.meridian_bounds(cell.lo, cell.hi, radial)?;
        let q = flank.section.meridian_half_angle_jet(cell, radial)?;
        let acc = span_a
            .parameter(q)?
            .at(2)
            .mag()
            .max(span_b.parameter(q)?.at(2).mag());
        let dx = Ivl::from(cell.hi) - Ivl::from(cell.lo);
        let q_error = Ivl::from(acc) * dx * dx / Ivl::from(4.0);
        let enclosure_width = |a: Ivl| Ivl::from(a.hi) - Ivl::from(a.lo);
        let chord =
            (enclosure_width(enclosure.radius_rate) + enclosure_width(enclosure.height_rate)) * dx
                / Ivl::from(4.0);
        let error = chord + q_error * Ivl::from(time_speed);
        if error.hi <= usable * 0.25 {
            cells.push(cell);
        } else {
            let mid = cell.mid();
            if depth >= 32 || cells.len() + stack.len() >= 4096 || !(cell.lo < mid && mid < cell.hi)
            {
                return Err(invalid("the fixed meridian fit could not be enclosed"));
            }
            stack.push((Ivl::new(mid, cell.hi), depth + 1));
            stack.push((Ivl::new(cell.lo, mid), depth + 1));
        }
    }

    let knots = cells
        .iter()
        .map(|cell| cell.lo)
        .chain(std::iter::once(range.hi))
        .collect::<Vec<_>>();
    let mut spatial = Vec::new();
    let mut trims = [Vec::new(), Vec::new()];
    let mut spatial_rounding = 0.0_f64;
    let mut trim_rounding = 0.0_f64;
    for &x in &knots {
        let bounds = flank.section.meridian_bounds(x, x, radial)?;
        let [px, py, pz] = world(bounds.radius, bounds.height).map(closest);
        spatial.push(Vec3::new(px.0, py.0, pz.0));
        spatial_rounding =
            spatial_rounding.max((Ivl::from(px.1) + Ivl::from(py.1) + Ivl::from(pz.1)).hi);
        let w = closest(Ivl::from(w0) + width * Ivl::from(x));
        let q = flank
            .section
            .meridian_half_angle_jet(Ivl::from(x), radial)?;
        for (trim, chart) in trims.iter_mut().zip([span_a, span_b]) {
            let t = closest(chart.parameter(q)?.at(0));
            let (u, v) = if chart.swap { (t.0, w.0) } else { (w.0, t.0) };
            trim.push(Vec3::new(u, v, 0.0));
            let uncertainty = Ivl::from(w.1) / width * Ivl::from(source_speed)
                + Ivl::from(t.1) * Ivl::from(time_speed);
            trim_rounding = trim_rounding.max(uncertainty.hi);
        }
    }
    // The common segment ends within each enclosed root. Bound its uncertainty
    // directly in model coordinates along the physical meridian.
    let mut corner = 0.0_f64;
    for root in [root_a, root_b] {
        let section = flank.section.meridian_bounds(root.lo, root.hi, radial)?;
        let speed = Ivl::from(section.radius_rate.mag()) + Ivl::from(section.height_rate.mag());
        corner = corner.max(((Ivl::from(root.hi) - Ivl::from(root.lo)) * speed).hi);
    }
    // Bound the computed linear basis at each actual knot span before using
    // the control magnitudes to bound its lift in world and parameter space.
    let mut quotient = Ivl::from(0.0);
    for pair in knots.windows(2) {
        let [a, b] = *pair else {
            return Ok(None);
        };
        let error = linear_basis_quotient_rounding(Ivl::from(b) - Ivl::from(a));
        if !error.hi.is_finite() || error.hi >= 0.5 {
            return Ok(None);
        }
        quotient = quotient.hull(error);
    }
    let round = crate::nurbs::math::gamma(24);
    let coefficient_error = Ivl::from(2.0) * quotient
        + Ivl::checked(round, round) * (Ivl::from(1.0) + Ivl::from(2.0) * quotient);
    let eval = |points: &[Vec3]| {
        let scale = points
            .iter()
            .map(|point| point.max_dimension())
            .fold(0.0, f64::max);
        Ivl::from(3.0) * coefficient_error * (Ivl::from(1.0) + Ivl::from(scale))
    };
    let rounding = Ivl::from(spatial_rounding)
        + Ivl::from(trim_rounding)
        + eval(&spatial)
        + eval(&trims[0]).hull(eval(&trims[1]))
            * (Ivl::from(source_speed) / width + Ivl::from(time_speed))
        + Ivl::from(corner);
    if !rounding.hi.is_finite() || rounding.hi > usable * 0.5 {
        return Ok(None);
    }
    let [a, b] = trims;
    Ok(Some([
        polyline(&spatial, &knots, 3)?,
        polyline(&a, &knots, 2)?,
        polyline(&b, &knots, 2)?,
    ]))
}
