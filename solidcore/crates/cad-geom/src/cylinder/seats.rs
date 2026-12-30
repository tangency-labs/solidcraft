//! Constrained cross sections of bearing seats. All samples have the same weight.
//! A section's measured axis is the normal to its chosen section plane. The datum
//! supplies the direction in the constrained fit. It never moves to suit a bore.

use super::fit_along;
use crate::det;
use crate::plane_geom::PlaneGeom;
use crate::vec_geom::{Vec2Geom, Vec3Geom};
use cad_values::{Plane, Vec2, Vec3};

/// How the axes meet the locked plane.
#[derive(Clone, Copy, Debug)]
pub enum Axes {
    /// Each axis is perpendicular to the plane at its own position.
    Parallel,
    /// All centres project to one point.
    Common,
    /// Two projected centres have this midpoint (projected onto the datum).
    Symmetric(Vec3),
}

/// An axis and a diameter, in the coordinates and units of the scan.
#[derive(Clone, Copy, Debug)]
pub struct Seat {
    /// Point on the axis.
    pub origin: Vec3,
    /// Unit direction.
    pub axis: Vec3,
    /// Twice the fitted radius.
    pub diameter: f64,
}

impl Seat {
    /// Signed radial errors, positive outside. Keep source order for reporting.
    pub fn errors(&self, points: &[Vec3]) -> Vec<f64> {
        points
            .iter()
            .map(|&p| (p - self.origin).cross(self.axis).length() - self.diameter / 2.0)
            .collect()
    }
}

/// Evidence for one independently measured section.
pub struct Section {
    /// The cylinder given the section normal.
    pub seat: Seat,
    /// Angle between the section and datum planes, ignoring orientation.
    pub tilt_deg: f64,
    /// Smallest arc containing the directions of the samples.
    pub span_deg: f64,
    /// Depth of that arc, capped at the radius once it spans a semicircle.
    pub depth: f64,
    /// First-order amplification of radial noise in the fitted radius.
    pub noise_factor: f64,
    /// The fitted arc is no deeper than the noise. Even the noise factor is unreliable.
    pub shallow: bool,
}

// A small residual alone can be misleading on a very short arc (#40137).
fn arc_depth(radius: f64, span: f64) -> f64 {
    // 1 - cos(span/2), retaining precision on short arcs.
    let half_chord = det::sin(span.min(std::f64::consts::PI) / 4.0);
    2.0 * radius * half_chord * half_chord
}

/// Measure one section. The normal comes from a fit to that section only.
pub fn measure(points: &[Vec3], normal: Vec3, datum: &Plane) -> Option<Section> {
    let raw: Vec<_> = points.iter().copied().map(Into::into).collect();
    let fit = fit_along(&raw, normal.into())?;
    let axis = Vec3::from(fit.axis);
    let depth = arc_depth(fit.radius, fit.span);
    Some(Section {
        seat: Seat {
            origin: fit.origin.into(),
            axis,
            diameter: fit.radius * 2.0,
        },
        tilt_deg: det::acos(axis.dot(datum.normal()).abs().min(1.0)).to_degrees(),
        span_deg: fit.span.to_degrees(),
        depth,
        noise_factor: fit.radius_noise_factor,
        shallow: depth <= fit.rms,
    })
}

/// Root mean square of non-empty, finite errors in scan units.
pub fn rms(errors: &[f64]) -> Option<f64> {
    if errors.is_empty() {
        return None;
    }
    let v = (errors.iter().map(|e| e * e).sum::<f64>() / errors.len() as f64).sqrt();
    v.is_finite().then_some(v)
}

/// RMS distance across the narrowest in-plane direction of the samples.
/// The fitted datum's origin is their centroid. Measure perpendicular to the
/// major principal direction directly, so a long strip retains its small width.
#[must_use]
pub fn transverse_rms(points: &[Vec3], datum: &Plane) -> Option<f64> {
    if points.is_empty() {
        return None;
    }
    let local = || points.iter().map(|&p| datum.to_local(p));
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    for p in local() {
        xx += p.x * p.x;
        xy += p.x * p.y;
        yy += p.y * p.y;
    }
    let (s, c) = det::sin_cos(0.5 * det::atan2(2.0 * xy, xx - yy));
    let sum = local().map(|p| (c * p.y - s * p.x).powi(2)).sum::<f64>();
    let width = (sum / points.len() as f64).sqrt();
    width.is_finite().then_some(width)
}

/// Signed offsets from a locked datum.
pub fn offsets(points: &[Vec3], datum: &Plane) -> Vec<f64> {
    points
        .iter()
        .map(|&p| (p - datum.origin).dot(datum.normal()))
        .collect()
}

/// Half-angle of a possible taper from two radii measured on the same axis.
/// It is an alternative interpretation of two stations, not proof of a cone.
pub fn taper(first: (&[Vec3], Seat), last: (&[Vec3], Seat)) -> Option<f64> {
    let (a, seat) = first;
    let (b, other) = last;
    let station = |p: &[Vec3]| {
        p.iter()
            .map(|&q| (q - seat.origin).dot(seat.axis))
            .sum::<f64>()
            / p.len() as f64
    };
    let separation = (station(a) - station(b)).abs();
    let difference = (seat.diameter - other.diameter).abs();
    (separation > 1e-9 && difference > 1e-9)
        .then(|| det::atan2(difference / 2.0, separation).to_degrees())
}

struct Ring {
    points: Vec<Vec2>,
    centre: Vec2,
    radius: f64,
}

// Half the Hessian of sum (distance - radius)^2, and the negative gradient.
// Keep the curvature of distance so that a stationary saddle is refused.
#[derive(Default, Clone, Copy)]
struct System {
    xx: f64,
    xy: f64,
    yy: f64,
    rhs: Vec2,
}

impl System {
    fn solve(self, v: Vec2) -> Option<Vec2> {
        let d = self.xx * self.yy - self.xy * self.xy;
        if self.xx <= 0.0 || d <= 1e-12 * (self.xx + self.yy).powi(2) || !d.is_finite() {
            return None;
        }
        let x = Vec2::new(self.yy * v.x - self.xy * v.y, self.xx * v.y - self.xy * v.x) / d;
        (x.x.is_finite() && x.y.is_finite()).then_some(x)
    }

    fn accumulate(&mut self, ring: &Ring) -> Option<Vec2> {
        let mut sum = Vec2::ZERO;
        for &p in &ring.points {
            let v = p - ring.centre;
            let d = v.length();
            if !d.is_finite() || d <= 0.0 {
                return None;
            }
            let u = v / d;
            let residual = d - ring.radius;
            let bend = residual / d;
            self.xx += u.x * u.x + bend * u.y * u.y;
            self.xy += (1.0 - bend) * u.x * u.y;
            self.yy += u.y * u.y + bend * u.x * u.x;
            self.rhs += u * residual;
            sum += u;
        }
        Some(sum)
    }

    fn eliminate_radius(&mut self, sum: Vec2, count: f64) {
        self.xx -= sum.x * sum.x / count;
        self.xy -= sum.x * sum.y / count;
        self.yy -= sum.y * sum.y / count;
    }
}

fn steps(rings: &[Ring], common: bool, equal: bool, count: f64) -> Option<Vec<Vec2>> {
    if common {
        let mut h = System::default();
        let mut all = Vec2::ZERO;
        for r in rings {
            let sum = h.accumulate(r)?;
            all += sum;
            if !equal {
                h.eliminate_radius(sum, r.points.len() as f64);
            }
        }
        if equal {
            h.eliminate_radius(all, count);
        }
        return Some(vec![h.solve(h.rhs)?; rings.len()]);
    }
    // Parallel axes with one radius. Eliminate each centre's two coordinates
    // first. The remaining scalar equation is for the shared radius.
    let mut parts = Vec::new();
    let mut denominator = count;
    let mut rhs = 0.0;
    for r in rings {
        let mut h = System::default();
        let sum = h.accumulate(r)?;
        let a = h.solve(h.rhs)?;
        let b = h.solve(sum)?;
        denominator -= sum.dot(b);
        rhs -= sum.dot(a);
        parts.push((a, b));
    }
    if denominator <= 1e-12 * count {
        return None;
    }
    Some(
        parts
            .into_iter()
            .map(|(a, b)| a - b * (rhs / denominator))
            .collect(),
    )
}

/// Solve the joint radial least-squares problem in the locked plane. The radius
/// is the mean distance at every iterate, per seat or across all samples. For
/// point symmetry reflecting the second section gives an ordinary shared axis.
/// Refuse degenerate data, a singular or indefinite solve, or failure to settle.
pub fn constrain(plane: &Plane, groups: &[&[Vec3]], axes: Axes, equal: bool) -> Option<Vec<Seat>> {
    if groups.is_empty() || groups.len() > 32 {
        return None;
    }
    let midpoint = match axes {
        Axes::Symmetric(p) if groups.len() == 2 => Some(plane.to_local(p)),
        Axes::Symmetric(_) => return None,
        _ => None,
    };
    let map = |i: usize, p: Vec2| match (i, midpoint) {
        (1, Some(m)) => m * 2.0 - p,
        _ => p,
    };
    let normal = plane.normal();
    let mut rings = Vec::new();
    let mut count = 0.0;
    let mut start = Vec2::ZERO;
    for (i, &points) in groups.iter().enumerate() {
        let measured = measure(points, normal, plane)?;
        if measured.shallow {
            return None;
        }
        let centre = map(i, plane.to_local(measured.seat.origin));
        let n = points.len() as f64;
        start += centre * n;
        count += n;
        rings.push(Ring {
            points: points.iter().map(|&p| map(i, plane.to_local(p))).collect(),
            centre,
            radius: measured.seat.diameter / 2.0,
        });
    }
    let common = !matches!(axes, Axes::Parallel);
    if common {
        for ring in &mut rings {
            ring.centre = start / count;
        }
    }
    for _ in 0..32 {
        let mut total = 0.0;
        for ring in &mut rings {
            let sum = ring
                .points
                .iter()
                .map(|&p| (p - ring.centre).length())
                .sum::<f64>();
            ring.radius = sum / ring.points.len() as f64;
            total += sum;
        }
        if equal {
            for ring in &mut rings {
                ring.radius = total / count;
            }
        }
        let delta = if !common && !equal {
            vec![Vec2::ZERO; rings.len()]
        } else {
            steps(&rings, common, equal, count)?
        };
        if rings
            .iter()
            .zip(&delta)
            .all(|(r, d)| d.length() <= 1e-11 * r.radius)
        {
            return rings
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let centre = map(i, r.centre);
                    let origin = plane.to_world(centre);
                    let rounded = plane.to_local(origin);
                    if !(r.radius > 0.0
                        && r.radius.is_finite()
                        && (rounded - centre).length() <= 1e-6 * r.radius)
                    {
                        return None;
                    }
                    Some(Seat {
                        origin,
                        axis: normal,
                        diameter: 2.0 * r.radius,
                    })
                })
                .collect();
        }
        for (ring, d) in rings.iter_mut().zip(delta) {
            ring.centre += d;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ring(centre: Vec3, r: f64, count: usize, step: f64, angle: f64) -> Vec<Vec3> {
        (0..count)
            .map(|i| {
                let (s, c) = det::sin_cos((i as f64 * step).to_radians());
                centre + Vec3::new(c * det::cos(angle), s, c * det::sin(angle)) * r
            })
            .collect()
    }
    fn datum() -> Plane {
        Plane::from_normal(Vec3::new(0.0, 0.0, 10.0), [0.0, 0.0, 1.0]).unwrap()
    }

    #[test]
    fn narrow_support_is_measured_across_the_strip_even_on_a_diagonal() {
        let p = datum();
        let along = Vec3::new(0.6, 0.8, 0.0);
        let across = Vec3::new(-0.8, 0.6, 0.0);
        let mut points = Vec::new();
        for x in [-20.0, 0.0, 20.0] {
            for offset in [across, -across, Vec3::Z, -Vec3::Z] {
                points.push(p.origin + along * x + offset * 0.01);
            }
        }
        // Half of the samples are displaced across the strip and half out of plane.
        let expected = 0.01 / 2.0_f64.sqrt();
        assert!((transverse_rms(&points, &p).unwrap() - expected).abs() < 1e-12);
        assert!((rms(&offsets(&points, &p)).unwrap() - expected).abs() < 1e-12);
        assert_eq!(transverse_rms(&[], &p), None);
    }

    #[test]
    fn nominal_size_changes_only_the_radius_and_loses_the_upper_ring() {
        let a = ring(Vec3::new(12.0, 12.0, 2.0), 3.02, 24, 15.0, 0.0);
        let b = ring(Vec3::new(12.0, 12.0, 8.0), 3.04, 24, 15.0, 0.0);
        let p = datum();
        let groups: [&[Vec3]; 2] = [&a, &b];
        let distinct = constrain(&p, &groups, Axes::Common, false).unwrap();
        assert!((taper((&a, distinct[0]), (&b, distinct[1])).unwrap() - 0.190985).abs() < 1e-6);
        let seats = constrain(&p, &groups, Axes::Common, true).unwrap();
        assert!((seats[0].diameter - 6.06).abs() < 1e-10);
        let face: Vec<_> = [4., 20., 36.]
            .into_iter()
            .flat_map(|x| [4., 12., 20.].map(|y| Vec3::new(x, y, 10.)))
            .collect();
        for (diameter, count, maximum) in [(6.06, 57, 0.01), (6.0, 33, 0.04)] {
            let mut errors = offsets(&face, &p);
            for (seat, points) in seats.iter().zip(groups) {
                assert!((seat.origin - Vec3::new(12., 12., 10.)).length() < 1e-10);
                errors.extend(Seat { diameter, ..*seat }.errors(points));
            }
            assert_eq!(errors.iter().filter(|x| x.abs() <= 0.03).count(), count);
            assert!((errors.into_iter().map(f64::abs).fold(0., f64::max) - maximum).abs() < 1e-10);
        }
    }

    #[test]
    fn position_and_equal_radius_are_separate_constraints() {
        let a = ring(Vec3::new(1., 0., 2.), 3., 24, 15., 0.);
        let b = ring(Vec3::new(1.05, 0., 8.), 3.04, 48, 7.5, 0.);
        let groups: [&[Vec3]; 2] = [&a, &b];
        let p = datum();
        let separate = constrain(&p, &groups, Axes::Parallel, true).unwrap();
        assert!((separate[0].diameter - 2. * (3. + 2. * 3.04) / 3.).abs() < 1e-10);
        assert!((separate[1].origin.x - 1.05).abs() < 1e-10);
        let common = constrain(&p, &groups, Axes::Common, false).unwrap();
        assert_eq!(common[0].origin, common[1].origin);
        assert!(common[0].origin.x > 1.025 && common[0].origin.x < 1.05);
        assert!(common[0].diameter < common[1].diameter);
        let middle = Vec3::new(1.04, 0., 0.);
        let pair = constrain(&p, &groups, Axes::Symmetric(middle), false).unwrap();
        assert!((pair[0].origin.x + pair[1].origin.x - 2.08).abs() < 1e-10);
        assert!(constrain(&p, &[&a], Axes::Symmetric(middle), false).is_none());
    }

    #[test]
    fn arc_depth_compared_with_radial_noise_in_the_same_units() {
        // A 120 degree arc has half a radius of depth. A 2 degree arc on
        // a 10 mm circle has less than two microns of depth.
        let noise = rms(&[-0.002, 0.002]).unwrap();
        assert!((arc_depth(10., 120_f64.to_radians()) - 5.).abs() < 1e-12);
        assert!(arc_depth(10., 2_f64.to_radians()) < noise);
        assert!(arc_depth(10., 3_f64.to_radians()) > noise);
        assert!(rms(&[]).is_none());
        assert!(rms(&[f64::INFINITY]).is_none());
    }

    #[test]
    fn one_radius_on_uneven_partial_arcs_minimises_both_centres() {
        let a = ring(Vec3::new(1., 2., 4.), 3., 17, 12., 0.);
        let b = ring(Vec3::new(8., 3., 5.), 3.04, 13, 16., 0.);
        let p = datum();
        let groups: [&[Vec3]; 2] = [&a, &b];
        let seats = constrain(&p, &groups, Axes::Parallel, true).unwrap();
        assert_eq!(seats[0].diameter, seats[1].diameter);
        // The derivative w.r.t. each centre vanishes independently. For a
        // common radius only the sum across both sections has to vanish.
        let mut radial = 0.;
        for (seat, points) in seats.iter().zip(groups) {
            let mut gradient = Vec2::ZERO;
            for (point, error) in points.iter().zip(seat.errors(points)) {
                let d = p.to_local(*point) - p.to_local(seat.origin);
                gradient += d * (error / d.length());
                radial += error;
            }
            assert!(gradient.length() < 1e-8);
        }
        assert!(radial.abs() < 1e-8);
    }

    #[test]
    fn preserve_outliers_and_show_tilt_and_poor_coverage() {
        let p = datum();
        let mut a = ring(Vec3::ZERO, 3., 24, 15., 0.2);
        let m = measure(&a, Vec3::new(-det::sin(0.2), 0., det::cos(0.2)), &p).unwrap();
        assert!((m.span_deg - 345.).abs() < 1e-9);
        assert!((m.tilt_deg - 0.2_f64.to_degrees()).abs() < 1e-9);
        let locked = constrain(&p, &[&a], Axes::Parallel, false).unwrap();
        assert!(locked[0].errors(&a).iter().any(|e| e.abs() > 0.02));
        a.push(Vec3::new(4., 0., 0.));
        let with_outlier = constrain(&p, &[&a], Axes::Parallel, false).unwrap();
        assert!(with_outlier[0].errors(&a)[24] > 0.7);
        let short = ring(Vec3::ZERO, 3., 24, 30. / 23., 0.);
        let m = measure(&short, p.normal(), &p).unwrap();
        assert!(m.noise_factor > 18. && m.span_deg < 30.01);
        assert!(constrain(&p, &[&[Vec3::ZERO; 4]], Axes::Common, false).is_none());
    }
}
