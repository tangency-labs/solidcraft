//! The normal-offset section of a screw sweep of a straight generator.
//!
//! For a line P(x) with tangent b, screw axis k through o, and rise h per
//! radian, the unnormalised normal is V = b × (k × (P - o) + h k).
//! V is affine in x. The exact offset generator is C = P + d V/|V|,
//! because a rigid screw motion carries the normal along with the point.
//! This uses the surface normal, which can leave the source's axial plane.
//!
//! A chord over width w has error bounded by w² max|C″|/8. With B = V′,
//! |C″| ≤ 2 |d| |V × B| |B| / |V|³, and V × B is constant. The interval
//! arithmetic below encloses this bound and the endpoint rounding.
//!
//! Source for the normal offset: Patrikalakis, Maekawa and Cho,
//! Shape Interrogation for Computer Aided Design and Manufacturing, §11.3.1,
//! <https://web.mit.edu/hyperbook/Patrikalakis-Maekawa-Cho/node224.html>.
//!
//! Deviations: no upstream counterpart. Subdivision is iterative and bounded
//! to 16,384 leaves and depth 48. A varying radial law has no fixed screw motion.

use std::f64::consts::TAU;

use super::ScrewMotion;
use crate::blend::fillet_section::interval::Ivl;
use crate::error::{Result, SolidError};
use crate::math::{det, Point2, Point3, Vec3};

const OP: &str = "surface::procedural_sweep::screw_offset";
const MAX_LEAVES: usize = 16_384;
const MAX_DEPTH: u32 = 48;
type Box3 = [Ivl; 3];

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn boxed(v: Vec3) -> Box3 {
    [Ivl::from(v.x), Ivl::from(v.y), Ivl::from(v.z)]
}

fn add(a: Box3, b: Box3) -> Box3 {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ax + bx, ay + by, az + bz]
}

fn sub(a: Box3, b: Box3) -> Box3 {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ax - bx, ay - by, az - bz]
}

fn scale(a: Box3, b: Ivl) -> Box3 {
    a.map(|v| v * b)
}

fn cross(a: Box3, b: Box3) -> Box3 {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

fn square(a: Ivl) -> Ivl {
    let lower = Ivl::from(a.mig()) * Ivl::from(a.mig());
    let upper = Ivl::from(a.mag()) * Ivl::from(a.mag());
    Ivl::new(lower.lo.max(0.0), upper.hi)
}

fn norm_squared(a: Box3) -> Ivl {
    let [x, y, z] = a.map(square);
    let sum = x + y + z;
    Ivl::new(sum.lo.max(0.0), sum.hi)
}

fn dot(a: Box3, b: Box3) -> Ivl {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    ax * bx + ay * by + az * bz
}

/// The exact normal-offset generator of a screw-swept line, parameterised on `[0,1]`.
/// Positive distance follows `dS/dx × dS/dtheta`; face orientation is the caller's job.
#[derive(Clone, Debug, PartialEq)]
pub struct ScrewOffsetSection {
    start: Point3,
    tangent: Vec3,
    origin: Point3,
    axis: Vec3,
    rise: f64,
    rise_box: Ivl,
    distance: f64,
    normal_start: Vec3,
    normal_rate: Vec3,
    start_box: Box3,
    tangent_box: Box3,
    normal_start_box: Box3,
    normal_rate_box: Box3,
}

/// A piecewise-linear section with a pointwise certificate against its exact generator.
#[derive(Clone, Debug)]
pub struct CertifiedSection {
    /// Strictly ascending parameters, including the requested interval's ends.
    pub parameters: Vec<f64>,
    /// The interpolant's control points, in the same order as `parameters`.
    pub points: Vec<Point3>,
    /// Upper bound of the distance from the interpolant to the mathematical definition
    /// at the same parameter, including rounding of these control points.
    pub bound: f64,
}

/// An exact offset generator's screw-invariant coordinates in an axial half-plane.
#[derive(Clone, Copy, Debug)]
pub struct MeridianPoint {
    /// Radius and axial height after undoing the point's angular phase.
    pub point: Point2,
    /// Derivative of `point` with respect to the line parameter.
    pub tangent: Point2,
    /// Angular phase of the offset generator. Its screw orbit starts at this angle.
    pub phase: f64,
    /// Derivative of `phase` with respect to the line parameter.
    pub phase_rate: f64,
}

impl ScrewOffsetSection {
    /// Offsets the line from `start` to `end` under `motion` by signed `distance`.
    /// A constant radial law is absorbed into the generator before taking its normal.
    ///
    /// # Errors
    /// Refuses nonfinite data, a zero-length generator, a varying radial law or
    /// arithmetic outside the finite range. Regularity is certified per interval by
    /// [`Self::approximate`]; individual evaluations refuse a singular normal.
    pub fn new(start: Point3, end: Point3, motion: &ScrewMotion, distance: f64) -> Result<Self> {
        if !finite(start) || !finite(end) || !distance.is_finite() {
            return Err(bad("a screw offset requires finite points and distance"));
        }
        let shift = if let Some(law) = motion.law() {
            let first = law
                .offsets()
                .first()
                .copied()
                .ok_or_else(|| bad("empty radial law"))?;
            if law.offsets().iter().any(|&value| value != first) {
                return Err(bad("a varying radial law has no invariant screw section"));
            }
            scale(boxed(law.direction()), Ivl::from(first))
        } else {
            boxed(Vec3::ZERO)
        };
        let start_box = add(boxed(start), shift);
        let tangent_box = sub(boxed(end), boxed(start));
        let [sx, sy, sz] = start_box;
        let start = Vec3::new(sx.mid(), sy.mid(), sz.mid());
        let [tx, ty, tz] = tangent_box;
        let tangent = Vec3::new(tx.mid(), ty.mid(), tz.mid());
        let axis = motion.axis();
        let origin = motion.origin();
        let rise = motion.pitch() / TAU;
        let rise_box = Ivl::from(motion.pitch()) / Ivl::checked(TAU, TAU);
        let axis_box = boxed(axis);
        let velocity_box = add(
            cross(axis_box, sub(start_box, boxed(origin))),
            scale(axis_box, rise_box),
        );
        let normal_start_box = cross(tangent_box, velocity_box);
        let normal_rate_box = cross(tangent_box, cross(axis_box, tangent_box));
        let normal_start = tangent.cross(axis.cross(start - origin) + axis * rise);
        let normal_rate = tangent.cross(axis.cross(tangent));
        if !finite(start)
            || !finite(tangent)
            || tangent.length_squared() <= 0.0
            || !finite(normal_start)
            || !finite(normal_rate)
            || !norm_squared(normal_start_box).hi.is_finite()
            || !norm_squared(normal_rate_box).hi.is_finite()
        {
            return Err(bad(
                "the screw generator is degenerate or outside the finite range",
            ));
        }
        Ok(Self {
            start,
            tangent,
            origin,
            axis,
            rise,
            rise_box,
            distance,
            normal_start,
            normal_rate,
            start_box,
            tangent_box,
            normal_start_box,
            normal_rate_box,
        })
    }

    /// The exact generator and its first derivative at `parameter`.
    ///
    /// # Errors
    /// Refuses a nonfinite parameter, singular normal or nonfinite result. Parameters
    /// outside `[0,1]` are allowed for continued support sections, with the same checks.
    pub fn evaluate(&self, parameter: f64) -> Result<(Point3, Vec3)> {
        if !parameter.is_finite() {
            return Err(bad("a screw section parameter must be finite"));
        }
        let v = self.normal_start + self.normal_rate * parameter;
        let length = v.length();
        if !length.is_finite() || length <= 0.0 {
            return Err(bad("the screw section has a singular normal"));
        }
        let normal = v / length;
        let normal_derivative = (self.normal_rate - normal * normal.dot(self.normal_rate)) / length;
        let point = self.start + self.tangent * parameter + normal * self.distance;
        let tangent = self.tangent + normal_derivative * self.distance;
        if !finite(point) || !finite(tangent) {
            return Err(bad(
                "the screw offset evaluation is outside the finite range",
            ));
        }
        Ok((point, tangent))
    }

    /// The section in the axial half-plane identified by `radial`.
    ///
    /// # Errors
    /// Refuses a reference on the axis or a point outside the open half-plane.
    pub fn meridian(&self, parameter: f64, radial: Vec3) -> Result<MeridianPoint> {
        let axis = self.axis / self.axis.length();
        let reference = radial - axis * radial.dot(axis);
        let length = reference.length();
        if !length.is_finite() || length <= 0.0 {
            return Err(bad("a screw section needs a radial reference off the axis"));
        }
        let e = reference / length;
        let f = axis.cross(e);
        let (point, tangent) = self.evaluate(parameter)?;
        let p = point - self.origin;
        let x = p.dot(e);
        let y = p.dot(f);
        let dx = tangent.dot(e);
        let dy = tangent.dot(f);
        let radius = det::hypot(x, y);
        if !radius.is_finite() || x <= 0.0 || radius <= 0.0 {
            return Err(bad("the offset leaves the chosen open axial half-plane"));
        }
        let phase = det::atan2(y, x);
        let phase_rate = (x * dy - y * dx) / (radius * radius);
        let result = MeridianPoint {
            point: Point2::new(radius, p.dot(axis) - self.rise * phase),
            tangent: Point2::new(
                (x * dx + y * dy) / radius,
                tangent.dot(axis) - self.rise * phase_rate,
            ),
            phase,
            phase_rate,
        };
        if !result.point.x.is_finite()
            || !result.point.y.is_finite()
            || !result.tangent.x.is_finite()
            || !result.tangent.y.is_finite()
            || !phase_rate.is_finite()
        {
            return Err(bad("the meridian section is outside the finite range"));
        }
        Ok(result)
    }

    fn normal_box(&self, parameter: Ivl) -> Box3 {
        add(
            self.normal_start_box,
            scale(self.normal_rate_box, parameter),
        )
    }

    /// At distance exactly zero the section is the source line itself, so its
    /// normal is never normalised: a line whose normal vanishes somewhere (a
    /// skew line, one crossing the axis) still has an exact enclosure.
    fn point_box(&self, t: Ivl) -> Box3 {
        let line = add(self.start_box, scale(self.tangent_box, t));
        if self.distance == 0.0 {
            return line;
        }
        let normal = self.normal_box(t);
        let inverse_length = Ivl::from(1.0) / norm_squared(normal).sqrt();
        add(
            line,
            scale(normal, inverse_length * Ivl::from(self.distance)),
        )
    }

    /// Proves that the offset has not passed a focal singularity on this support.
    /// An affine generator makes a ruled surface with nonpositive Gaussian
    /// curvature. Its oriented parallel-area factor is a concave quadratic in the
    /// distance, positive at zero; positivity at `distance` therefore also proves
    /// positivity at every intervening offset.
    ///
    /// # Errors
    /// Refuses a fold, a singular source or an interval not proved regular within
    /// the same fixed subdivision budget used by section approximation.
    pub fn certify_regular(&self, from: f64, to: f64) -> Result<()> {
        if !from.is_finite() || !to.is_finite() || from >= to {
            return Err(bad("regularity needs a finite ascending source interval"));
        }
        let mut pending = vec![(from, to, 0_u32)];
        let mut splits = 0_usize;
        while let Some((from, to, depth)) = pending.pop() {
            let parameter = Ivl::new(from, to);
            let v = self.normal_box(parameter);
            let length = norm_squared(v).sqrt();
            let inverse = Ivl::from(1.0) / length;
            let n = scale(v, inverse);
            let dn = scale(
                sub(self.normal_rate_box, scale(n, dot(n, self.normal_rate_box))),
                inverse,
            );
            let tangent = add(self.tangent_box, scale(dn, Ivl::from(self.distance)));
            let velocity = add(
                cross(
                    boxed(self.axis),
                    sub(self.point_box(parameter), boxed(self.origin)),
                ),
                scale(boxed(self.axis), self.rise_box),
            );
            let area = dot(cross(tangent, velocity), v);
            if length.lo > 0.0 && area.lo > 0.0 && area.hi.is_finite() {
                continue;
            }
            if area.hi <= 0.0 {
                return Err(bad(
                    "the requested screw offset reaches or passes a focal fold",
                ));
            }
            if depth >= MAX_DEPTH || splits >= MAX_LEAVES - 1 {
                return Err(bad(
                    "screw offset regularity is not proved within its subdivision budget",
                ));
            }
            let mid = from + (to - from) * 0.5;
            if mid <= from || mid >= to {
                return Err(bad("screw offset regularity cannot subdivide further"));
            }
            pending.push((mid, to, depth + 1));
            pending.push((from, mid, depth + 1));
            splits += 1;
        }
        Ok(())
    }

    fn endpoint_error(&self, parameter: Ivl, point: Point3) -> f64 {
        norm_squared(sub(self.point_box(parameter), boxed(point)))
            .sqrt()
            .hi
    }

    /// Encloses the error of a chord between two numerically evaluated endpoints.
    fn chord_bound(&self, from: f64, to: f64, a: Point3, b: Point3) -> f64 {
        self.chord_bound_enclosed(Ivl::from(from), Ivl::from(to), a, b)
    }

    /// Certifies a chord whose exact end parameters are enclosed, including the
    /// arithmetic of mapping a stored profile knot back to its source parameter.
    fn chord_bound_enclosed(&self, from: Ivl, to: Ivl, a: Point3, b: Point3) -> f64 {
        let lower = norm_squared(self.normal_box(Ivl::new(from.lo, to.hi))).lo;
        if lower <= 0.0 {
            return f64::INFINITY;
        }
        // V=A+xB, so V×B=A×B is constant over the whole source interval.
        // The header's norm identity bounds the exact second derivative, not
        // sampled derivatives; all coefficient and denominator rounding is enclosed.
        let cross_length = norm_squared(cross(self.normal_start_box, self.normal_rate_box)).sqrt();
        let rate_length = norm_squared(self.normal_rate_box).sqrt();
        let length_squared = Ivl::from(lower);
        let curvature =
            Ivl::from(2.0) * Ivl::from(self.distance.abs()) * cross_length * rate_length
                / (length_squared * length_squared.sqrt());
        let width = to - from;
        let interpolation = curvature * width * width / Ivl::from(8.0);
        let endpoints = self.endpoint_error(from, a).max(self.endpoint_error(to, b));
        (interpolation + Ivl::from(endpoints)).hi
    }

    /// Makes a piecewise-linear generator with a certified error at most `tolerance`.
    /// The certificate compares the mathematical interpolant with the mathematical
    /// normal offset; the screw-net builder must add its own evaluation/rounding bound.
    ///
    /// # Errors
    /// Refuses a nonpositive/nonfinite tolerance, a singular generator, or a requested
    /// tolerance not established within 16,384 leaves and subdivision depth 48.
    /// Refuses offsets that cannot be certified to preserve orientation.
    pub fn approximate(&self, tolerance: f64) -> Result<CertifiedSection> {
        self.approximate_over(0.0, 1.0, tolerance)
    }

    /// As [`Self::approximate`], on the continued generator interval `[from,to]`.
    /// Parameters retain the original source-line map, even beyond its original ends.
    ///
    /// # Errors
    /// Those of [`Self::approximate`], or a nonfinite/reversed/zero-length interval.
    pub fn approximate_over(&self, from: f64, to: f64, tolerance: f64) -> Result<CertifiedSection> {
        if !tolerance.is_finite() || tolerance <= 0.0 {
            return Err(bad("a section tolerance must be finite and positive"));
        }
        if !from.is_finite() || !to.is_finite() || from >= to {
            return Err(bad(
                "a section approximation interval must be finite and ascending",
            ));
        }
        self.certify_regular(from, to)?;
        let first = self.evaluate(from)?.0;
        let last = self.evaluate(to)?.0;
        let mut pending = vec![(from, to, first, last, 0_u32)];
        let mut result = CertifiedSection {
            parameters: vec![from],
            points: vec![first],
            bound: 0.0,
        };
        let mut splits = 0_usize;
        while let Some((from, to, a, b, depth)) = pending.pop() {
            let bound = self.chord_bound(from, to, a, b);
            if bound.is_finite() && bound <= tolerance {
                result.parameters.push(to);
                result.points.push(b);
                result.bound = result.bound.max(bound);
                continue;
            }
            if depth >= MAX_DEPTH || splits >= MAX_LEAVES - 1 {
                return Err(bad(
                    "the screw section error could not be certified within its budget",
                ));
            }
            let mid = from + (to - from) * 0.5;
            if mid <= from || mid >= to {
                return Err(bad(
                    "the screw section cannot subdivide its parameter further",
                ));
            }
            let point = self.evaluate(mid)?.0;
            // LIFO, left before right, so accepted endpoints are strictly ascending.
            pending.push((mid, to, point, b, depth + 1));
            pending.push((from, mid, a, point, depth + 1));
            splits += 1;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::procedural_sweep::RadialLaw;

    fn motion() -> ScrewMotion {
        ScrewMotion::new(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 2.5, None).unwrap()
    }

    #[test]
    fn a_flank_moves_along_the_three_dimensional_normal() {
        let start = Vec3::new(8.6, 0.0, -0.3);
        let end = Vec3::new(10.0, 0.0, 0.5);
        for distance in [-0.1, 0.1] {
            let section = ScrewOffsetSection::new(start, end, &motion(), distance).unwrap();
            for x in [0.0, 0.137, 0.5, 0.831, 1.0] {
                let source = start + (end - start) * x;
                let velocity = Vec3::new(-source.y, source.x, 2.5 / TAU);
                let normal = (end - start).cross(velocity).unitize().unwrap();
                let (point, tangent) = section.evaluate(x).unwrap();
                assert!((point - source - normal * distance).length() < 1e-14);
                assert!(point.y.abs() > 1e-3);
                assert!(tangent.dot(normal).abs() < 1e-13);
            }
        }
    }

    #[test]
    fn the_meridian_phase_recovers_the_original_generator() {
        let section = ScrewOffsetSection::new(
            Vec3::new(8.6, 0.0, -0.3),
            Vec3::new(10.0, 0.0, 0.5),
            &motion(),
            0.1,
        )
        .unwrap();
        for t in [0.0, 0.231, 0.719, 1.0] {
            let m = section.meridian(t, Vec3::new(1.0, 0.0, 0.0)).unwrap();
            let reconstructed = Vec3::new(
                m.point.x * det::cos(m.phase),
                m.point.x * det::sin(m.phase),
                m.point.y + (2.5 / TAU) * m.phase,
            );
            assert!((reconstructed - section.evaluate(t).unwrap().0).length() < 1e-13);
        }
    }

    #[test]
    fn the_certificate_covers_interior_parameters_off_the_interpolation_net() {
        let section = ScrewOffsetSection::new(
            Vec3::new(8.6, 0.0, -0.3),
            Vec3::new(10.0, 0.0, 0.5),
            &motion(),
            -0.1,
        )
        .unwrap();
        let net = section.approximate(1e-7).unwrap();
        assert!(net.bound <= 1e-7);
        assert!(net.parameters.len() > 2);
        for (parameters, points) in net.parameters.windows(2).zip(net.points.windows(2)) {
            let [a, b] = parameters else { unreachable!() };
            let [pa, pb] = points else { unreachable!() };
            for fraction in [0.113, 0.381, 0.719, 0.937] {
                let parameter = a + (b - a) * fraction;
                let interpolated = *pa + (*pb - *pa) * fraction;
                let actual = section.evaluate(parameter).unwrap().0;
                assert!((actual - interpolated).length() <= net.bound);
            }
        }
    }

    #[test]
    fn singular_and_noninvariant_inputs_are_refused() {
        assert!(ScrewOffsetSection::new(Vec3::ZERO, Vec3::ZERO, &motion(), 0.1).is_err());
        let law = RadialLaw::new(Vec3::new(1.0, 0.0, 0.0), vec![0.0, 1.0], vec![0.0, 1.0]).unwrap();
        let varying =
            ScrewMotion::new(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 2.5, Some(law)).unwrap();
        assert!(ScrewOffsetSection::new(
            Vec3::new(8.6, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.5),
            &varying,
            0.1
        )
        .is_err());
        let axial =
            ScrewOffsetSection::new(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), &motion(), 0.1).unwrap();
        assert!(axial.evaluate(0.5).is_err());
        assert!(axial.approximate(1e-6).is_err());
    }

    #[test]
    fn a_cylindrical_section_refuses_an_inward_offset_past_its_radius() {
        let start = Vec3::new(2.0, 0.0, 0.0);
        let end = Vec3::new(2.0, 0.0, 5.0);
        let fitting = ScrewOffsetSection::new(start, end, &motion(), 1.0).unwrap();
        let net = fitting.approximate(1e-7).unwrap();
        assert_eq!(
            net.points,
            [Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 5.0)]
        );

        let folded = ScrewOffsetSection::new(start, end, &motion(), 3.0).unwrap();
        let error = folded.approximate(1e-7).unwrap_err();
        assert!(error.to_string().contains("focal fold"), "{error}");
    }
}
