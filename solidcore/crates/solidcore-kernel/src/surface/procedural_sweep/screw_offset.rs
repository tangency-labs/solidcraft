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
use crate::blend::fillet_section::interval::box3::{
    add, boxed, cross, dot, norm, norm_squared, scale, subtract, Box3,
};
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::tay::{tay_sqrt, TayN};
use crate::error::{Result, SolidError};
use crate::kernel::CancelToken;
use crate::math::{det, Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};

const OP: &str = "surface::procedural_sweep::screw_offset";
const MAX_LEAVES: usize = 16_384;
const MAX_DEPTH: u32 = 48;
/// The most spans of a fitted meridian section ([`ScrewOffsetSection::approximate_meridian`]).
const MAX_MERIDIAN_SPANS: u32 = 256;

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// Stops a budgeted search when the operation is cancelled.
fn cancelled(cancel: Option<&CancelToken>) -> Result<()> {
    cancel.map_or(Ok(()), |token| token.check(OP))
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn profile_width([lo, hi]: [f64; 2]) -> Result<f64> {
    let width = hi - lo;
    if !lo.is_finite() || !hi.is_finite() || !width.is_finite() || width <= 0.0 {
        return Err(bad(
            "the original screw profile interval must be finite and ascending",
        ));
    }
    Ok(width)
}

/// Monotonic endpoint enclosure using the parent's certified alternating series.
/// Two half-angle reductions put every argument in `[0, 2]` below `1/2`.
fn atan_positive(value: f64) -> Ivl {
    if !value.is_finite() || value < 0.0 {
        return Ivl::whole();
    }
    let invert = value > 2.0;
    let mut x = if invert {
        Ivl::from(1.0) / Ivl::from(value)
    } else {
        Ivl::from(value)
    };
    for _ in 0..2 {
        x = x / (Ivl::from(1.0) + (Ivl::from(1.0) + x.square()).sqrt());
    }
    let result = Ivl::new(
        super::atan_point(x.lo.max(0.0)).lo,
        super::atan_point(x.hi).hi,
    ) * Ivl::from(4.0);
    if invert {
        // Widen TAU as well: its rounded representation encloses the mathematical pi.
        Ivl::checked(TAU, TAU) / Ivl::from(4.0) - result
    } else {
        result
    }
}

fn atan_interval(value: Ivl) -> Ivl {
    let point = |x: f64| {
        if x < 0.0 {
            let positive = atan_positive(-x);
            Ivl::new(-positive.hi, -positive.lo)
        } else {
            atan_positive(x)
        }
    };
    Ivl::new(point(value.lo).lo, point(value.hi).hi)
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

/// Interval enclosure of an axial section and its derivative for root isolation.
#[derive(Clone, Copy, Debug)]
pub struct MeridianBounds {
    /// All radii on the parameter interval.
    pub radius: Ivl,
    /// All phase-corrected axial heights on the interval.
    pub height: Ivl,
    /// Derivatives of radius with respect to the original line parameter.
    pub radius_rate: Ivl,
    /// Derivatives of phase-corrected height.
    pub height_rate: Ivl,
    /// The continuous angular phase on this open half-plane.
    pub phase: Ivl,
}

/// The same retained affine source over a whole interval of signed offsets.
/// Derivatives in `distance` hold the original source parameter fixed.
#[derive(Clone, Copy, Debug)]
pub struct MeridianFamilyBounds {
    /// Position, phase and derivatives in the source parameter.
    pub section: MeridianBounds,
    /// Rate of radius with respect to signed normal offset.
    pub radius_distance: Ivl,
    /// Rate of phase-corrected height with respect to signed normal offset.
    pub height_distance: Ivl,
    /// Oriented offset area against the original unnormalized normal. A positive
    /// lower bound proves regularity and preservation of the original side.
    pub oriented_area: Ivl,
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
            scale(boxed(law.direction().to_array()), Ivl::from(first))
        } else {
            boxed(Vec3::ZERO.to_array())
        };
        let start_box = add(boxed(start.to_array()), shift);
        let tangent_box = subtract(boxed(end.to_array()), boxed(start.to_array()));
        let [sx, sy, sz] = start_box;
        let start = Vec3::new(sx.mid(), sy.mid(), sz.mid());
        let [tx, ty, tz] = tangent_box;
        let tangent = Vec3::new(tx.mid(), ty.mid(), tz.mid());
        let axis = motion.axis();
        let origin = motion.origin();
        let rise = motion.pitch() / TAU;
        let rise_box = Ivl::from(motion.pitch()) / Ivl::checked(TAU, TAU);
        let axis_box = boxed(axis.to_array());
        let velocity_box = add(
            cross(axis_box, subtract(start_box, boxed(origin.to_array()))),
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

    /// Encloses the meridian section and its derivative on `[from,to]`, including
    /// continued support parameters outside `[0,1]`. This is suitable for exclusion,
    /// interval-Newton and Krawczyk intersection tests; a sampled box is never used.
    ///
    /// # Errors
    /// Refuses nonfinite/reversed intervals, a radial reference on the axis, or an
    /// interval whose normal regularity or open-half-plane membership is not proved.
    /// A caller may subdivide an undecided interval within its own fixed budget.
    pub fn meridian_bounds(&self, from: f64, to: f64, radial: Vec3) -> Result<MeridianBounds> {
        Ok(self
            .meridian_family_bounds(from, to, radial, Ivl::from(self.distance))?
            .section)
    }

    /// Bound the positions and derivatives for a family of signed offsets.
    ///
    /// # Errors
    /// Returns an error if the regular open meridian chart cannot be proved.
    pub fn meridian_family_bounds(
        &self,
        from: f64,
        to: f64,
        radial: Vec3,
        distance: Ivl,
    ) -> Result<MeridianFamilyBounds> {
        self.meridian_family_chart_bounds(from, to, radial, distance)?
            .ok_or_else(|| bad("the section interval does not prove a regular open meridian chart"))
    }

    /// The same enclosure oracle, with an explicit unresolved result for a
    /// normal or chart interval containing a singularity. Certificate callers
    /// may subdivide that parameter interval; malformed inputs remain errors.
    ///
    /// # Errors
    /// Returns an error for nonfinite parameters, an invalid reference or an unbounded enclosure.
    pub fn meridian_family_chart_bounds(
        &self,
        from: f64,
        to: f64,
        radial: Vec3,
        distance: Ivl,
    ) -> Result<Option<MeridianFamilyBounds>> {
        if !from.is_finite() || !to.is_finite() || from > to {
            return Err(bad("a meridian interval must be finite and ascending"));
        }
        if !distance.lo.is_finite() || !distance.hi.is_finite() || distance.lo > distance.hi {
            return Err(bad("a meridian offset family must be finite and ascending"));
        }
        let (e, f, axis) = self.meridian_frame(radial)?;
        let parameter = Ivl::new(from, to);
        let v = self.normal_box(parameter);
        let length = norm(v);
        if !length.lo.is_finite() || length.lo <= 0.0 {
            return Ok(None);
        }
        let inverse = Ivl::from(1.0) / length;
        let normal = scale(v, inverse);
        let normal_derivative = scale(
            subtract(
                self.normal_rate_box,
                scale(normal, dot(normal, self.normal_rate_box)),
            ),
            inverse,
        );
        let point = subtract(
            add(
                add(self.start_box, scale(self.tangent_box, parameter)),
                scale(normal, distance),
            ),
            boxed(self.origin.to_array()),
        );
        let tangent = add(self.tangent_box, scale(normal_derivative, distance));
        let x = dot(point, e);
        let y = dot(point, f);
        if x.lo <= 0.0 {
            return Ok(None);
        }
        let dx = dot(tangent, e);
        let dy = dot(tangent, f);
        let radius_squared = x.square() + y.square();
        let radius = radius_squared.sqrt();
        let phase = atan_interval(y / x);
        let phase_rate = (x * dy - y * dx) / radius_squared;
        let result = MeridianBounds {
            radius,
            height: dot(point, axis) - self.rise_box * phase,
            radius_rate: (x * dx + y * dy) / radius,
            height_rate: dot(tangent, axis) - self.rise_box * phase_rate,
            phase,
        };
        if [
            result.radius,
            result.height,
            result.radius_rate,
            result.height_rate,
            result.phase,
        ]
        .iter()
        .any(|value| !value.lo.is_finite() || !value.hi.is_finite())
        {
            return Err(bad("the meridian interval is outside the finite range"));
        }
        let nx = dot(normal, e);
        let ny = dot(normal, f);
        let radius_distance = (x * nx + y * ny) / radius;
        let height_distance =
            dot(normal, axis) - self.rise_box * (x * ny - y * nx) / radius_squared;
        let velocity = add(
            cross(boxed(self.axis.to_array()), point),
            scale(boxed(self.axis.to_array()), self.rise_box),
        );
        let oriented_area = dot(cross(tangent, velocity), v);
        let result = MeridianFamilyBounds {
            section: result,
            radius_distance,
            height_distance,
            oriented_area,
        };
        if [
            result.radius_distance,
            result.height_distance,
            result.oriented_area,
        ]
        .iter()
        .any(|v| !v.lo.is_finite() || !v.hi.is_finite())
        {
            return Err(bad(
                "the meridian family derivative is outside the finite range",
            ));
        }
        Ok(Some(result))
    }

    /// An orthonormal meridian frame about the mathematical unit direction of
    /// the stored axis. Enclose every projection/normalization operation before
    /// using its result as a coefficient in a phase or section certificate.
    fn meridian_frame(&self, radial: Vec3) -> Result<(Box3, Box3, Box3)> {
        let k = boxed(self.axis.to_array());
        let axis_length = norm(k);
        if axis_length.lo <= 0.0 || !axis_length.hi.is_finite() {
            return Err(bad("a meridian frame needs a nonzero finite axis"));
        }
        let axis = scale(k, Ivl::from(1.0) / axis_length);
        let radial = boxed(radial.to_array());
        let reference = subtract(radial, scale(axis, dot(radial, axis)));
        let length = norm(reference);
        if length.lo <= 0.0 || !length.hi.is_finite() {
            return Err(bad("a meridian reference cannot be proved off the axis"));
        }
        let e = scale(reference, Ivl::from(1.0) / length);
        Ok((e, cross(axis, e), axis))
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
        let inverse_length = Ivl::from(1.0) / norm(normal);
        add(
            line,
            scale(normal, inverse_length * Ivl::from(self.distance)),
        )
    }

    /// Exact retained source enclosure for checked definition evaluation.
    ///
    /// # Errors
    /// A nonfinite interval or a point with no finite enclosure.
    pub fn point_enclosure(&self, parameter: Ivl) -> Result<[Ivl; 3]> {
        if !parameter.lo.is_finite() || !parameter.hi.is_finite() || parameter.lo > parameter.hi {
            return Err(bad("source enclosure needs finite ordered parameters"));
        }
        let point = self.point_box(parameter);
        if point.iter().any(|v| !v.lo.is_finite() || !v.hi.is_finite()) {
            return Err(bad("source point has no finite regular enclosure"));
        }
        Ok(point)
    }

    /// Global lower bound of profile speed, including the stored axis's rounding.
    /// Since b.n'=0, |C'| >= |b|. Rodrigues rotation with q=|k|² has
    /// perpendicular singular value sqrt(cos²(theta)+q sin²(theta)) and axial
    /// value q+(1-q)cos(theta). Their positive lower bounds account for an axis
    /// which was normalised in floating point rather than being exactly unit.
    pub fn profile_speed_lower_bound(&self) -> f64 {
        let q = norm_squared(boxed(self.axis.to_array()));
        let perpendicular = Ivl::from(q.lo.min(1.0)).sqrt().lo;
        let axial = (Ivl::from(2.0) * q - Ivl::from(1.0)).lo.min(1.0);
        let rotation = perpendicular.min(axial).max(0.0);
        (norm(self.tangent_box) * Ivl::from(rotation)).lo
    }

    /// Lower bound of angular speed for every turn of the supplied profile range.
    /// Write r=C-o, q=|k|² and r_perp=r-k(k.r)/q. The squared perpendicular
    /// speed is `|r_perp|²(q cos²(theta)+sin²(theta))`; the axial coefficient is
    /// h+(q-1)(k.r)sin(theta)/q. These orthogonal terms give a global bound,
    /// with no assumption that the stored axis has exactly unit length.
    ///
    /// # Errors
    /// The source interval is invalid or a positive speed cannot be proved.
    pub fn turn_speed_lower_bound(&self, parameter: Ivl) -> Result<f64> {
        if !parameter.lo.is_finite() || !parameter.hi.is_finite() || parameter.lo >= parameter.hi {
            return Err(bad(
                "angular reach needs a finite ascending source interval",
            ));
        }
        let k = boxed(self.axis.to_array());
        let q = norm_squared(k);
        if !q.lo.is_finite() || q.lo <= 0.0 || !q.hi.is_finite() {
            return Err(bad("angular reach needs a nonzero finite screw axis"));
        }
        let r = subtract(self.point_box(parameter), boxed(self.origin.to_array()));
        let axial_coordinate = dot(k, r) / q;
        let radial = subtract(r, scale(k, axial_coordinate));
        let defect = (q - Ivl::from(1.0)) * axial_coordinate;
        // Enclose the division that produced rise, including subnormal rounding.
        let rise = self.rise_box;
        let axial = (Ivl::from(rise.mig()) - Ivl::from(defect.mag()))
            .lo
            .max(0.0);
        let speed_squared =
            norm_squared(radial) * Ivl::from(q.lo.min(1.0)) + q * Ivl::from(axial).square();
        let speed = speed_squared.sqrt().lo;
        if !speed.is_finite() || speed <= 0.0 {
            return Err(bad("angular reach has no proved positive speed"));
        }
        Ok(speed)
    }

    /// Encloses `tan(-phase/2)` and its Taylor coefficients on an entire
    /// source interval. The positive radial half-plane selects one meridian;
    /// `-y/(sqrt(x*x+y*y)+x)` avoids an angular inversion and its branch cut.
    /// The coefficients enclose derivatives divided by their factorials.
    pub(crate) fn meridian_half_angle_jet(
        &self,
        parameter: Ivl,
        radial: Vec3,
    ) -> Result<crate::blend::fillet_section::tay::Tay<Ivl>> {
        use crate::blend::fillet_section::tay::Tay;
        let constant = |v| Tay::of_terms(v, Ivl::from(0.0));
        let (e, f, _) = self.meridian_frame(radial)?;
        let mut x = constant(Ivl::from(0.0));
        let mut y = constant(Ivl::from(0.0));
        for ((component, ex), fy) in self.offset_series(parameter)?.into_iter().zip(e).zip(f) {
            x = x + constant(ex) * component;
            y = y + constant(fy) * component;
        }
        if x.at(0).lo <= 0.0 {
            return Err(bad("meridian Taylor interval leaves its radial half-plane"));
        }
        let radius = tay_sqrt(&(x * x + y * y));
        let denominator = radius + x;
        if denominator.at(0).lo <= 0.0 {
            return Err(bad("meridian half-angle has no positive denominator"));
        }
        let q = (constant(Ivl::from(0.0)) - y) / denominator;
        if q.c.iter().any(|v| !v.lo.is_finite() || !v.hi.is_finite()) {
            return Err(bad("meridian Taylor coefficients overflowed"));
        }
        Ok(q)
    }

    /// The Taylor series of the exact offset generator, measured from the motion's origin, about
    /// every parameter of the interval `parameter`: `N` coefficients of each coordinate, the
    /// `i`-th the enclosure of its `i`-th derivative over `i!`.
    ///
    /// # Errors
    /// An invalid interval, or one where the normal is not proved regular.
    fn offset_series<const N: usize>(&self, parameter: Ivl) -> Result<[TayN<Ivl, N>; 3]> {
        if !parameter.lo.is_finite() || !parameter.hi.is_finite() || parameter.lo > parameter.hi {
            return Err(bad("invalid meridian Taylor interval"));
        }
        let constant = |v| TayN::of_terms(v, Ivl::from(0.0));
        let variable = TayN::of_terms(parameter, Ivl::from(1.0));
        let along = |[ax, ay, az]: Box3, [bx, by, bz]: Box3| {
            [(ax, bx), (ay, by), (az, bz)].map(|(a, b)| constant(a) + constant(b) * variable)
        };
        let v = along(self.normal_start_box, self.normal_rate_box);
        let squared = v
            .iter()
            .fold(constant(Ivl::from(0.0)), |sum, &x| sum + x * x);
        if squared.at(0).lo <= 0.0 {
            return Err(bad("meridian Taylor normal is not proved regular"));
        }
        let length = tay_sqrt(&squared);
        let line = along(
            subtract(self.start_box, boxed(self.origin.to_array())),
            self.tangent_box,
        );
        let [[px, py, pz], [nx, ny, nz]] = [line, v];
        Ok([(px, nx), (py, ny), (pz, nz)]
            .map(|(point, normal)| point + constant(Ivl::from(self.distance)) * normal / length))
    }

    /// Upper speeds in source parameter and physical angle, over all turns.
    /// Triangle bounds for Rodrigues and its derivative remain valid for the
    /// rounded stored axis. These bounds convert pcurve coordinate certificates
    /// to model units; singular or unbounded source intervals are refused.
    /// At distance exactly zero the section's tangent is the source tangent and
    /// the normal is not needed, so a vanishing normal is not refused.
    pub(crate) fn speed_upper_bounds(&self, parameter: Ivl) -> Result<[f64; 2]> {
        let tangent = if self.distance == 0.0 {
            self.tangent_box
        } else {
            let v = self.normal_box(parameter);
            let length = norm(v);
            if !length.lo.is_finite() || length.lo <= 0.0 {
                return Err(bad("pcurve range has no regular normal enclosure"));
            }
            let inverse = Ivl::from(1.0) / length;
            let normal = scale(v, inverse);
            let dn = scale(
                subtract(
                    self.normal_rate_box,
                    scale(normal, dot(normal, self.normal_rate_box)),
                ),
                inverse,
            );
            add(self.tangent_box, scale(dn, Ivl::from(self.distance)))
        };
        let k = boxed(self.axis.to_array());
        let q = norm_squared(k);
        let rotation = Ivl::from(1.0) + q.sqrt() + Ivl::from(2.0) * q;
        let profile = (rotation * norm(tangent)).hi;
        let r = subtract(self.point_box(parameter), boxed(self.origin.to_array()));
        let turn = (norm_squared(cross(k, r)).sqrt()
            + norm_squared(subtract(scale(k, dot(k, r)), r)).sqrt()
            + Ivl::from(self.rise_box.mag()) * q.sqrt())
        .hi;
        if !profile.is_finite() || !turn.is_finite() {
            return Err(bad("pcurve derivative enclosure is not finite"));
        }
        Ok([profile, turn])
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
            let length = norm(v);
            let inverse = Ivl::from(1.0) / length;
            let n = scale(v, inverse);
            let dn = scale(
                subtract(self.normal_rate_box, scale(n, dot(n, self.normal_rate_box))),
                inverse,
            );
            let tangent = add(self.tangent_box, scale(dn, Ivl::from(self.distance)));
            let velocity = add(
                cross(
                    boxed(self.axis.to_array()),
                    subtract(self.point_box(parameter), boxed(self.origin.to_array())),
                ),
                scale(boxed(self.axis.to_array()), self.rise_box),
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
        norm_squared(subtract(self.point_box(parameter), boxed(point.to_array())))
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
        let rate_length = norm(self.normal_rate_box);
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

    /// Fit a degree-one B-spline to the exact section without changing the original generator
    /// parameters. `source` maps the unit source line to the original profile's interval;
    /// `domain` is the support needed by the new profile, including any continuation.
    /// The error is recomputed on the stored knot vector, including parameter-map rounding.
    ///
    /// # Errors
    /// Returns an error for an invalid map, a fold, or a fitted profile whose error exceeds
    /// `tolerance`.
    pub fn approximate_profile(
        &self,
        source: [f64; 2],
        domain: [f64; 2],
        tolerance: f64,
    ) -> Result<(BSplineCurve, f64)> {
        let [lo, _] = source;
        let width = profile_width(source)?;
        let [first, last] = domain;
        let fit =
            self.approximate_over((first - lo) / width, (last - lo) / width, tolerance * 0.5)?;
        let mut knots: Vec<_> = fit.parameters.iter().map(|&t| lo + width * t).collect();
        if let Some(knot) = knots.first_mut() {
            *knot = first;
        }
        if let Some(knot) = knots.last_mut() {
            *knot = last;
        }
        if knots
            .windows(2)
            .any(|k| matches!(k, [a, b] if !a.is_finite() || !b.is_finite() || a >= b))
        {
            return Err(bad("the mapped profile knots do not ascend strictly"));
        }
        let mut multiplicities = vec![1; knots.len()];
        if let Some(m) = multiplicities.first_mut() {
            *m = 2;
        }
        if let Some(m) = multiplicities.last_mut() {
            *m = 2;
        }
        let curve = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &fit.points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &multiplicities,
            knots: &knots,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })?;
        let bound = self.certify_profile(source, &curve)?;
        if bound > tolerance
            || curve.natural_interval().min() != first
            || curve.natural_interval().max() != last
        {
            return Err(bad(
                "the stored offset profile does not meet its certified support and tolerance",
            ));
        }
        Ok((curve, bound))
    }

    /// Fit a cubic B-spline with a continuous tangent to the exact section in the axial
    /// half-plane of `radial`, over the generator interval `domain`. Its points are the
    /// generator's, each taken back along its own screw orbit into that half-plane, so the
    /// screw motion carries the exact curve over the exact offset surface; it carries the fit
    /// as far from that surface as the fit is from the exact curve. The fit's two ends are put
    /// on `ends`, each a radius and an axial height, so that sections that meet share a point.
    /// The curve stands `lift` along the axis from the section.
    ///
    /// Returns the curve, parameterised as the generator, and a bound of its distance from the
    /// exact section at the same parameter, over the whole interval and with the rounding of
    /// its control points.
    ///
    /// # Errors
    /// Those of [`Self::meridian`] and of the regularity certificate, an interval that is not
    /// finite and ascending, a fit not certified within `tolerance` in
    /// [`MAX_MERIDIAN_SPANS`] spans, and a cancellation of `cancel`, checked for each fit and
    /// each span of its certificate.
    pub fn approximate_meridian(
        &self,
        domain: [f64; 2],
        radial: Vec3,
        ends: [Point2; 2],
        lift: f64,
        tolerance: f64,
        cancel: Option<&CancelToken>,
    ) -> Result<(BSplineCurve, f64)> {
        if !tolerance.is_finite() || tolerance <= 0.0 {
            return Err(bad("a section tolerance must be finite and positive"));
        }
        let width = profile_width(domain)?;
        let [from, to] = domain;
        self.certify_regular(from, to)?;
        let mut spans = 1_u32;
        while spans <= MAX_MERIDIAN_SPANS {
            cancelled(cancel)?;
            let mut knots = vec![from];
            for i in 1..spans {
                knots.push(from + width * (f64::from(i) / f64::from(spans)));
            }
            knots.push(to);
            let mut pieces = Vec::new();
            for pair in knots.windows(2) {
                let [a, b] = *pair else { continue };
                let (p, q) = (self.meridian(a, radial)?, self.meridian(b, radial)?);
                let start = if a == from { ends[0] } else { p.point };
                let end = if b == to { ends[1] } else { q.point };
                let third = (b - a) / 3.0;
                let ahead =
                    Point2::new(start.x + p.tangent.x * third, start.y + p.tangent.y * third);
                let behind = Point2::new(end.x - q.tangent.x * third, end.y - q.tangent.y * third);
                pieces.push([start, ahead, behind, end]);
            }
            if let Some(bound) =
                self.meridian_fit_bound(&knots, &pieces, radial, (tolerance, cancel))?
            {
                let (curve, rounding) = self.meridian_curve(&knots, &pieces, radial, lift)?;
                let bound = (Ivl::from(bound) + Ivl::from(rounding)).hi;
                if bound <= tolerance {
                    return Ok((curve, bound));
                }
            }
            spans *= 2;
        }
        Err(bad("the meridian section is not fitted within its budget"))
    }

    /// A bound of the distance of the cubic `pieces` between `knots` from the exact meridian
    /// section at the same parameters, or `None` where it is not proved to be within
    /// `tolerance`.
    ///
    /// The cubic that takes a function's values and derivatives at both ends of a span of the
    /// width `w` lies within `w^4 / 384` times its greatest fourth derivative of it (the error
    /// of Hermite interpolation). The derivative is enclosed over the span by its Taylor series
    /// in interval arithmetic. The poles of `pieces` stray from that cubic's by their rounding,
    /// and at the ends by the points put there, and a cubic strays no farther than its poles.
    fn meridian_fit_bound(
        &self,
        knots: &[f64],
        pieces: &[[Point2; 4]],
        radial: Vec3,
        (tolerance, cancel): (f64, Option<&CancelToken>),
    ) -> Result<Option<f64>> {
        let size = |x: Ivl, y: Ivl| (x.square() + y.square()).sqrt();
        let mut bound = 0.0_f64;
        for (pair, piece) in knots.windows(2).zip(pieces) {
            cancelled(cancel)?;
            let [a, b] = *pair else { continue };
            let width = Ivl::from(b) - Ivl::from(a);
            let third = width / Ivl::from(3.0);
            let [p, q] = [
                self.meridian_bounds(a, a, radial)?,
                self.meridian_bounds(b, b, radial)?,
            ];
            let exact = [
                (p.radius, p.height),
                (
                    p.radius + p.radius_rate * third,
                    p.height + p.height_rate * third,
                ),
                (
                    q.radius - q.radius_rate * third,
                    q.height - q.height_rate * third,
                ),
                (q.radius, q.height),
            ];
            let mut poles = 0.0_f64;
            for (&(r, h), pole) in exact.iter().zip(piece) {
                let off = size(r - Ivl::from(pole.x), h - Ivl::from(pole.y)).hi;
                if !off.is_finite() {
                    return Ok(None);
                }
                poles = poles.max(off);
            }
            let Some([radius, height]) = self.meridian_fourth(Ivl::new(a, b), radial)? else {
                return Ok(None);
            };
            // a fourth derivative is 24 times the series' coefficient
            let square = width.square();
            let share = square * square / Ivl::from(16.0);
            let span = (size(radius, height) * share + Ivl::from(poles)).hi;
            // (written to refuse a bound that is not a number)
            if !(span <= tolerance) {
                return Ok(None);
            }
            bound = bound.max(span);
        }
        Ok(Some(bound))
    }

    /// The fourth Taylor coefficients of the meridian section's radius and height about every
    /// parameter of `parameter`; `None` where the interval does not prove a regular open
    /// meridian chart.
    fn meridian_fourth(&self, parameter: Ivl, radial: Vec3) -> Result<Option<[Ivl; 2]>> {
        let chart = self.meridian_family_chart_bounds(
            parameter.lo,
            parameter.hi,
            radial,
            Ivl::from(self.distance),
        )?;
        if chart.is_none() {
            return Ok(None);
        }
        let constant = |v| TayN::<Ivl, 5>::of_terms(v, Ivl::from(0.0));
        let series = self.offset_series(parameter)?;
        let (e, f, axis) = self.meridian_frame(radial)?;
        let [x, y, z] = [e, f, axis].map(|direction| {
            series
                .iter()
                .zip(direction)
                .fold(constant(Ivl::from(0.0)), |sum, (&p, d)| {
                    sum + constant(d) * p
                })
        });
        let squared = x * x + y * y;
        let radius = tay_sqrt(&squared);
        // The phase is atan2(y, x), so its rate is (x y' - y x') / (x^2 + y^2), and its fourth
        // coefficient a quarter of the rate's third.
        let rate = |u: &TayN<Ivl, 5>| {
            let mut rate = constant(Ivl::from(0.0));
            for (i, factor) in [1.0, 2.0, 3.0, 4.0].into_iter().enumerate() {
                rate.set(i, u.at(i + 1) * Ivl::from(factor));
            }
            rate
        };
        let turning = (x * rate(&y) - y * rate(&x)) / squared;
        let phase = turning.at(3) / Ivl::from(4.0);
        Ok(Some([radius.at(4), z.at(4) - self.rise_box * phase]))
    }

    /// The cubic `pieces` of radii and heights between `knots` as one curve in the axial
    /// half-plane of `radial`, `lift` along the axis from where they stand, and a bound of the
    /// rounding of its control points.
    fn meridian_curve(
        &self,
        knots: &[f64],
        pieces: &[[Point2; 4]],
        radial: Vec3,
        lift: f64,
    ) -> Result<(BSplineCurve, f64)> {
        let axis = self.axis / self.axis.length();
        let reference = radial - axis * radial.dot(axis);
        let out = reference / reference.length();
        let (out_box, _, axis_box) = self.meridian_frame(radial)?;
        let mut poles = Vec::new();
        let (mut rounding, mut joint) = (0.0_f64, 0.0_f64);
        for (i, piece) in pieces.iter().enumerate() {
            let last = i + 1 == pieces.len();
            for (j, p) in piece.iter().enumerate() {
                // the curve has no pole where two pieces meet: its double knot puts it on the
                // segment between the poles beside that point
                if (j == 0 && i > 0) || (j == 3 && !last) {
                    continue;
                }
                let pole = self.origin + out * p.x + axis * (p.y + lift);
                let exact = add(
                    boxed(self.origin.to_array()),
                    add(
                        scale(out_box, Ivl::from(p.x)),
                        scale(axis_box, Ivl::from(p.y) + Ivl::from(lift)),
                    ),
                );
                rounding = rounding.max(norm(subtract(boxed(pole.to_array()), exact)).hi);
                poles.push(pole);
            }
        }
        for (pieces, knots) in pieces.windows(2).zip(knots.windows(3)) {
            let ([[_, _, p, at], [_, q, _, _]], [a, b, c]) = (pieces, knots) else {
                continue;
            };
            let share = (Ivl::from(*b) - Ivl::from(*a)) / (Ivl::from(*c) - Ivl::from(*a));
            let off = [(p.x, q.x, at.x), (p.y, q.y, at.y)].map(|(p, q, at)| {
                let p = Ivl::from(p);
                p + (Ivl::from(q) - p) * share - Ivl::from(at)
            });
            let [x, y] = off;
            joint = joint.max((x.square() + y.square()).sqrt().hi);
        }
        let mut multiplicities = vec![2; knots.len()];
        for end in [0, knots.len().saturating_sub(1)] {
            if let Some(m) = multiplicities.get_mut(end) {
                *m = 4;
            }
        }
        let curve = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 3,
            control_points: &poles,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &multiplicities,
            knots,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })?;
        let rounding = (Ivl::from(rounding) + Ivl::from(joint)).hi;
        if !rounding.is_finite() {
            return Err(bad("the fitted section is outside the finite range"));
        }
        Ok((curve, rounding))
    }

    /// Enclose the pointwise seed error at a fixed profile coordinate. Only a
    /// single span of the already certified piecewise-linear profile is needed;
    /// at a knot the caller can use the certificate for the whole profile.
    pub(super) fn profile_error_at(
        &self,
        [lo, hi]: [f64; 2],
        profile: &BSplineCurve,
        w: Ivl,
    ) -> Result<Option<f64>> {
        let c = profile.canonical()?;
        if !w.is_finite()
            || c.degree != 1
            || !c.weights.is_empty()
            || c.knots.len() != c.control_points.len()
        {
            return Ok(None);
        }
        let high = c.knots.partition_point(|knot| *knot <= w.lo);
        let Some(low) = high.checked_sub(1) else {
            return Ok(None);
        };
        let (Some(&a), Some(&b), Some(&p), Some(&q)) = (
            c.knots.get(low),
            c.knots.get(high),
            c.control_points.get(low),
            c.control_points.get(high),
        ) else {
            return Ok(None);
        };
        if !(a < b && w.hi <= b) {
            return Ok(None);
        }
        let t = (w - Ivl::from(a)) / (Ivl::from(b) - Ivl::from(a));
        let p = boxed(p.to_array());
        let q = boxed(q.to_array());
        let fitted = add(p, scale(subtract(q, p), t));
        let exact = self.point_enclosure((w - Ivl::from(lo)) / (Ivl::from(hi) - Ivl::from(lo)))?;
        let gap = norm_squared(subtract(fitted, exact)).sqrt();
        Ok(gap.is_finite().then_some(gap.hi))
    }

    /// Return a pointwise upper bound on the distance from a written, piecewise-linear
    /// profile to the exact section under the original parameter map `source`.
    ///
    /// # Errors
    /// Returns an error for an invalid map or curve, a fold, or an unbounded error.
    pub fn certify_profile(&self, source: [f64; 2], curve: &BSplineCurve) -> Result<f64> {
        profile_width(source)?;
        let [lo, hi] = source.map(Ivl::from);
        let width = hi - lo;
        let c = curve.canonical()?;
        let count = c.control_points.len();
        if c.dim != 3
            || c.degree != 1
            || !(2..=MAX_LEAVES + 1).contains(&count)
            || c.knots.len() != count
            || c.knot_multiplicities.len() != count
            || !c.weights.is_empty()
            || c.knot_multiplicities
                .iter()
                .enumerate()
                .any(|(i, &m)| m != if i == 0 || i + 1 == count { 2 } else { 1 })
            || c.knots
                .windows(2)
                .any(|k| matches!(k, [a, b] if !a.is_finite() || !b.is_finite() || a >= b))
            || !c.control_points.iter().copied().all(finite)
        {
            return Err(bad(
                "a screw offset net requires a clamped polynomial piecewise-linear profile",
            ));
        }
        let to_source = |w| (Ivl::from(w) - lo) / width;
        let from = to_source(
            *c.knots
                .first()
                .ok_or_else(|| bad("a profile has no first knot"))?,
        );
        let to = to_source(
            *c.knots
                .last()
                .ok_or_else(|| bad("a profile has no last knot"))?,
        );
        self.certify_regular(from.lo, to.hi)?;
        let mut bound = 0.0_f64;
        for (w, p) in c.knots.windows(2).zip(c.control_points.windows(2)) {
            let ([a, b], [p, q]) = (w, p) else { continue };
            bound = bound.max(self.chord_bound_enclosed(to_source(*a), to_source(*b), *p, *q));
        }
        if !bound.is_finite() {
            return Err(bad("the profile's exact section error is unbounded"));
        }
        Ok(bound)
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

    /// The fitted meridian section stays within its bound of the exact one, whose points are
    /// the generator's turned back by their phase and lowered by the screw's rise over it
    /// ([`the_meridian_phase_recovers_the_original_generator`]), and ends on the points given.
    #[test]
    fn a_fitted_meridian_section_stays_within_its_bound() {
        let section = ScrewOffsetSection::new(
            Vec3::new(8.6, 0.0, -0.3),
            Vec3::new(10.0, 0.0, 0.5),
            &motion(),
            -0.4,
        )
        .unwrap();
        let radial = Vec3::new(1.0, 0.0, 0.0);
        let (from, to, lift) = (-0.25, 1.1, 7.5);
        let exact = |x: f64| {
            let p = section.evaluate(x).unwrap().0;
            let phase = det::atan2(p.y, p.x);
            Vec3::new(det::hypot(p.x, p.y), 0.0, p.z - 2.5 / TAU * phase)
        };
        let ends = [from, to].map(|x| Point2::new(exact(x).x, exact(x).z));
        for tolerance in [1e-5, 1e-9] {
            let (curve, bound) = section
                .approximate_meridian([from, to], radial, ends, lift, tolerance, None)
                .unwrap();
            assert!(bound <= tolerance);
            for i in 0..=1000 {
                let x = from + (to - from) * f64::from(i) / 1000.0;
                let fitted = curve.evaluate(x, 0, false, false).unwrap()[0];
                let off = (fitted - exact(x) - Vec3::new(0.0, 0.0, lift)).length();
                assert!(off <= bound + 1e-13, "at {x}: {off}, {bound}");
            }
        }
        // an end given farther off than the tolerance is no fit of the section
        let apart = [Point2::new(ends[0].x + 1e-3, ends[0].y), ends[1]];
        assert!(section
            .approximate_meridian([from, to], radial, apart, lift, 1e-5, None)
            .is_err());
        for (domain, tolerance) in [
            ([to, from], 1e-5),
            ([from, f64::NAN], 1e-5),
            ([from, f64::INFINITY], 1e-5),
            ([from, to], 0.0),
            ([from, to], f64::NAN),
        ] {
            assert!(section
                .approximate_meridian(domain, radial, ends, lift, tolerance, None)
                .is_err());
        }
        // a cancelled token stops the fit, and a fit that is under way stops in its certificate
        for polls in [0, 3] {
            let token = CancelToken::after_polls(polls);
            let stopped =
                section.approximate_meridian([from, to], radial, ends, lift, 1e-9, Some(&token));
            assert!(
                stopped.is_err_and(|e| e.is_cancelled()),
                "after {polls} polls"
            );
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
    #[test]
    fn a_continued_profile_keeps_its_source_coordinates() {
        let section = ScrewOffsetSection::new(
            Vec3::new(8.6, 0.0, -0.3),
            Vec3::new(10.0, 0.0, 0.5),
            &motion(),
            0.1,
        )
        .unwrap();
        let (mut profile, bound) = section
            .approximate_profile([2.0, 4.0], [1.0, 5.0], 1e-5)
            .unwrap();
        assert!(bound <= 1e-5);
        for w in [1.0, 1.371, 2.719, 3.237, 4.813, 5.0] {
            let exact = section.evaluate((w - 2.0) / 2.0).unwrap().0;
            let actual = profile.evaluate(w, 0, false, false).unwrap()[0];
            assert!((exact - actual).length() <= bound);
        }
        let mut data = profile.canonical().unwrap();
        data.control_points[0].y += 0.01;
        profile
            .set_canonical(&CanonicalData {
                dim: data.dim,
                degree: data.degree,
                control_points: &data.control_points,
                form: data.form,
                knot_multiplicities: &data.knot_multiplicities,
                knots: &data.knots,
                knot_type: data.knot_type,
                weights: None,
                trim: None,
            })
            .unwrap();
        assert!(section.certify_profile([2.0, 4.0], &profile).unwrap() >= 0.0099);
    }
}
