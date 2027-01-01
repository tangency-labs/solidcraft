//! Whether a NURBS surface lies on an analytic surface: the analytic surface's implicit
//! equation composed with the NURBS in homogeneous coordinates is a polynomial in Bernstein
//! form on each Bézier patch, which vanishes identically exactly when the patch lies on the
//! surface. Its coefficients are checked against their rounding (#2388: a support kept as
//! its analytic kind beside its NURBS form, the two refused when they disagree).
//!
//! Not upstream; the fork's `SmBallPatch::IsOnSphere` makes the sphere's check this way.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::blend::fillet_section::interval::Ivl;
use crate::error::surface::SurfaceFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR};
use crate::geom::axis2_placement::{axes_are_orthonormal, Axis2Placement};
use crate::geom::certificates::{self, Proof, Rigor};
use crate::geom::content::{Content, Digest};
use crate::geom::extent2d::Extent2d;
use crate::kernel::{CancelToken, Kernel};
use crate::math::det;
use crate::math::{Vec2, Vec3, PI};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::knots::MAX_DEGREE;
use crate::nurbs::math::{gamma, NOW, NOZ};
use crate::nurbs::srf_tool::p1::decompose_to_bez;
use crate::surface::cone::Cone;
use crate::surface::plane::Plane;
use crate::surface::sphere::Sphere;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::torus::Torus;

const OP: &str = "surface::implicit::lies_on";
/// [`lies_on_conic`]'s operation, so its failures name it (#30695 review).
const OP_CONIC: &str = "surface::implicit::lies_on_conic";

/// An analytic surface by its implicit equation's data.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Implicit {
    /// The plane through `origin` with unit `normal`: `n . X = 0`.
    Plane {
        /// A point of it.
        origin: Vec3,
        /// Its unit normal.
        normal: Vec3,
    },
    /// The cone (a cylinder for `tan_angle = 0`) about the unit `axis` through `origin`,
    /// of radius `radius + tan_angle (X . a)`: `|X - (X . a) a|^2 = (r + t X . a)^2`.
    Cone {
        /// A point of the axis, where the radius is `radius`.
        origin: Vec3,
        /// The unit axis.
        axis: Vec3,
        /// The radius at `origin`.
        radius: f64,
        /// The tangent of the semi-angle.
        tan_angle: f64,
    },
    /// The sphere about `centre`: `|X|^2 = r^2`.
    Sphere {
        /// Its centre.
        centre: Vec3,
        /// Its radius.
        radius: f64,
    },
    /// The torus about the unit `axis` through `centre`:
    /// `(|X|^2 + R^2 - r^2)^2 = 4 R^2 (|X|^2 - (X . a)^2)`.
    Torus {
        /// Its centre.
        centre: Vec3,
        /// The unit axis.
        axis: Vec3,
        /// The major radius R.
        major: f64,
        /// The minor radius r.
        minor: f64,
    },
}

impl Implicit {
    /// How far `x` is from this surface: the whole surface, not a bounded patch of it
    /// (`offset_faces::on_target`).
    #[must_use]
    pub fn distance(&self, x: Vec3) -> f64 {
        self.signed_distance(x).abs()
    }

    /// How far `x` is from this surface, signed: positive on the side the normal of the
    /// equation's data points to (a plane's `normal`; away from a cone's or torus's axis or
    /// circle, out of a sphere), negative on the other, zero on it. Its size is
    /// [`Self::distance`].
    #[must_use]
    pub fn signed_distance(&self, x: Vec3) -> f64 {
        // the axial and radial parts of `x` about an axis through `o`
        let about = |o: Vec3, axis: Vec3| {
            let v = x - o;
            let h = v.dot(axis);
            (h, (v - axis * h).length())
        };
        match *self {
            Self::Plane { origin, normal } => (x - origin).dot(normal),
            Self::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            } => {
                let (h, rho) = about(origin, axis);
                (rho - (radius + tan_angle * h)) / (1.0 + tan_angle * tan_angle).sqrt()
            }
            Self::Sphere { centre, radius } => (x - centre).length() - radius,
            Self::Torus {
                centre,
                axis,
                major,
                minor,
            } => {
                let (h, rho) = about(centre, axis);
                let (a, b) = (rho - major, h);
                (a * a + b * b).sqrt() - minor
            }
        }
    }
}

/// A polynomial in Bernstein form over a patch, degrees `(p, q)`, `c[i (q + 1) + j]`.
#[derive(Debug, Clone, PartialEq)]
struct BPoly {
    p: usize,
    q: usize,
    c: Vec<f64>,
}

/// `C(n, k)` as a double.
fn binom(n: usize, k: usize) -> f64 {
    let mut r = 1.0_f64;
    for i in 0..k {
        #[allow(clippy::cast_precision_loss)]
        let f = (n - i) as f64 / (i + 1) as f64;
        r *= f;
    }
    r
}

impl BPoly {
    fn at(&self, i: usize, j: usize) -> f64 {
        self.c.get(i * (self.q + 1) + j).copied().unwrap_or(0.0)
    }

    /// The product, of degrees `(p + p', q + q')`.
    fn mul(&self, o: &Self) -> Self {
        let (p, q) = (self.p + o.p, self.q + o.q);
        let mut c = vec![0.0; (p + 1) * (q + 1)];
        for i in 0..=self.p {
            for j in 0..=self.q {
                for k in 0..=o.p {
                    for l in 0..=o.q {
                        let f = binom(self.p, i) * binom(o.p, k) / binom(p, i + k)
                            * (binom(self.q, j) * binom(o.q, l) / binom(q, j + l));
                        if let Some(x) = c.get_mut((i + k) * (q + 1) + j + l) {
                            *x += f * self.at(i, j) * o.at(k, l);
                        }
                    }
                }
            }
        }
        Self { p, q, c }
    }

    /// `a self + b o`, of the same degrees.
    fn combine(&self, a: f64, o: &Self, b: f64) -> Self {
        Self {
            p: self.p,
            q: self.q,
            c: self
                .c
                .iter()
                .zip(&o.c)
                .map(|(x, y)| a * x + b * y)
                .collect(),
        }
    }

    fn max_abs(&self) -> f64 {
        self.c.iter().fold(0.0_f64, |m, x| m.max(x.abs()))
    }

    /// Each coefficient's absolute value.
    fn abs(&self) -> Self {
        Self {
            p: self.p,
            q: self.q,
            c: self.c.iter().map(|x| x.abs()).collect(),
        }
    }

    /// Each coefficient times `s`.
    fn scaled(&self, s: f64) -> Self {
        Self {
            p: self.p,
            q: self.q,
            c: self.c.iter().map(|x| x * s).collect(),
        }
    }
}

/// Whether `form` lies on `a`: on every Bézier patch, every Bernstein coefficient of the
/// implicit equation in the patch's homogeneous coordinates `(X W, W)` (`X` from the
/// surface's origin) is within the rounding of computing it, `gamma_K` times the size of
/// its terms, `K` four times the operations of the products of the equation's degree d
/// (`K = 4 d (p + 1) (q + 1) + 16`), the stored points a few ulps each. One factor of that
/// size is the absolute one, `|H| + |O| W`: the points are stored, and moved to `O`, in
/// absolute coordinates, so a patch far from the origin is known only to the rounding there,
/// however small it is (a 1.8 mm hole at (150, 150) holds its points to ulp(150)).
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of the Bézier decomposition.
pub fn lies_on(form: &BSplineSurface, a: &Implicit) -> Result<bool> {
    every_patch_on(form, a, OP)
}

/// [`lies_on`], its verdict kept in the kernel's certificates ([`Proof::OnImplicit`]): a pure
/// function of the form's numbers and the equation's, so a form met again is not checked again.
///
/// # Errors
///
/// Those of [`lies_on`].
pub fn lies_on_once(k: &Kernel, form: &BSplineSurface, a: &Implicit) -> Result<bool> {
    let key = certificates::key_of_content(k, Proof::OnImplicit, &[form, a], &[]);
    let verdict = certificates::proved_once(k, key, Rigor::Proved, || {
        lies_on(form, a).map(|on| f64::from(u8::from(on)))
    })?;
    Ok(verdict == 1.0)
}

impl Content for Implicit {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let (tag, point, direction, numbers) = match *self {
            Self::Plane { origin, normal } => (0, origin, normal, [0.0; 2]),
            Self::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            } => (1, origin, axis, [radius, tan_angle]),
            Self::Sphere { centre, radius } => (2, centre, centre, [radius, 0.0]),
            Self::Torus {
                centre,
                axis,
                major,
                minor,
            } => (3, centre, axis, [major, minor]),
        };
        d.tag(tag);
        point.content(d)?;
        direction.content(d)?;
        d.f64s(&numbers);
        Some(())
    }
}

/// Not upstream (#30689): whether `form` lies on the conic section `c`, as [`lies_on`] proves it
/// lies on an analytic surface: every Bernstein coefficient of `c`'s equation on every Bézier
/// patch within the rounding of computing it.
///
/// # Errors
///
/// `SM_ERR` without NURB data; `InvalidInput` for a section or stored control value that is not
/// a number; those of the Bézier decomposition.
pub fn lies_on_conic(form: &BSplineSurface, c: &ConicSection) -> Result<bool> {
    // A control point that is not a number, a weight that is not positive (no point where the
    // homogeneous denominator vanishes), or a section origin that is not a number lies on no
    // section: checked on the stored values first, since an axis the section does not read is
    // set aside patch by patch below, and without a size bound, so a long finite extent the
    // section ignores is still left to the residual (#30695 review). A section weight whose
    // `4 w^2` is not a normal double (it underflows or overflows) is refused too: the residual
    // reads that product, and once rounded to zero it would hold on patches off the conic.
    // A surface with no NURBS data goes on to the traversal, which reports it.
    //
    // Values that are not numbers (in the section or the stored controls) are a typed invalid
    // input, so a caller can tell them from finite geometry that is not on the section (#30695
    // review); finite data the check cannot certify (a weight not positive, a `4 w^2` that is
    // not normal) is `Ok(false)`.
    let finite3 = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    let (origin, weight, forms_finite) = match *c {
        ConicSection::Sweep {
            origin,
            weight,
            forms,
            offsets,
        } => (
            origin,
            weight,
            forms.into_iter().all(finite3) && offsets.iter().all(|o| o.is_finite()),
        ),
        ConicSection::Turn {
            origin,
            axis,
            weight,
            forms,
        } => (
            origin,
            weight,
            finite3(axis) && forms.iter().flatten().all(|f| f.is_finite()),
        ),
    };
    let weight_of = |c: &crate::nurbs::math::CPoint| if c.w == NOW { 1.0 } else { c.w };
    let finite_control = |c: &crate::nurbs::math::CPoint| {
        let z = if c.z == NOZ { 0.0 } else { c.z };
        c.x.is_finite() && c.y.is_finite() && z.is_finite() && weight_of(c).is_finite()
    };
    if let Some(nurb) = form.gw_nurb() {
        let finite = finite3(origin)
            && weight.is_finite()
            && forms_finite
            && nurb.rows().flatten().all(finite_control);
        if !finite {
            return Err(SolidError::invalid_input(
                OP_CONIC,
                "a section or control point value that is not a number",
            ));
        }
        let checkable = (4.0 * weight * weight).is_normal()
            && nurb.rows().flatten().all(|c| weight_of(c) > 0.0);
        if !checkable {
            return Ok(false);
        }
        // The residual is homogeneous of degree 2 in the patch's `(X W, W)`: where the weights
        // are tiny, every product of two coordinates underflows, and each coefficient reads
        // zero within the underflow allowance however far the patch lies off the conic
        // (weights 1e-170 turn a point with F = 1 into coefficients of 1e-340, #30695 review).
        // A net whose least weight squared, times the double's epsilon, is not a normal double
        // is not certified. The canonical constructor keeps weights in [`WEIGHT_MIN`,
        // `WEIGHT_MAX`], but a net built with `from_nurb` is not checked there. The Bézier
        // patches' weights are convex combinations of the net's, so none is smaller, and a
        // product of two of them stays 2^52 above the least normal.
        let least = nurb
            .rows()
            .flatten()
            .map(weight_of)
            .fold(f64::INFINITY, f64::min);
        if !(least * least * f64::EPSILON).is_normal() {
            return Ok(false);
        }
        // Every coefficient's rounding is set at the scale of the heavy end of a patch, while
        // at its light end the coefficient is `W^d F`, `d` the residual's degree in the
        // weights (2 for a sweep, 4 for a turn's quartic; a turn even in rho, as a sphere's,
        // checks the quadratic `G` and is held to the same, stricter cap): with weights 1e-20 and 1 the strip
        // of the test below, 4 off the section at its light end, read `1e-40 x 4` against a
        // radius of 1e-31 and passed (#30695 review). What the check accepts at the light end
        // is the heavy end's rounding times `(wmax / least)^d`. That factor is capped at 2^13,
        // and a net past it is not certified: a conservative refusal, which keeps the
        // check's allowance within a fixed multiple of the rounding it computes. It is not a
        // bound on distance (the check bounds the residual, as for any weights). A sweep's
        // net then takes weights up to 2^6.5 apart, and a turn's up to 2^3.25.
        let heaviest = nurb.rows().flatten().map(weight_of).fold(0.0_f64, f64::max);
        let degree = match *c {
            ConicSection::Sweep { .. } => 2,
            ConicSection::Turn { .. } => 4,
        };
        let amplification = det::powi(heaviest / least, degree);
        if amplification.is_nan() || amplification > pow2(13) {
            return Ok(false);
        }
        // A bound on the work (#30695 review): a conic section swept along a line is of
        // degrees (2, 1) and one turned about an axis (2, 2); up to two degree elevations
        // each way are taken, and a higher degree is not certified here. A clamped
        // degree-17 patch would square a degree-34 polynomial per product, about 10^7
        // operations a patch, with nothing to stop it.
        let (p, q) = nurb.degrees();
        if p > CONIC_DEGREE_MAX || q > CONIC_DEGREE_MAX {
            return Ok(false);
        }
        // The residual scales the forms by a power of two near the largest; a nonzero one so
        // much smaller that its scaled value is not a normal double would be read as zero, and
        // a strip off the conic could pass (forms of 1 and 1e-200 against 1e200, #30695
        // review). Such a section is not certified.
        if !c.forms_survive_scaling() {
            return Ok(false);
        }
        // A turn's residual squares its radial forms before `rho^2` multiplies them back: a
        // nonzero one whose square, scaled as the residual scales it, falls below the normal
        // range reads zero, and a patch far off passed (forms of 2^-601 at 2^600 from the axis,
        // #30695 review). Such a turn is not certified.
        if !c.radial_forms_resolved() {
            return Ok(false);
        }
    }
    every_patch_on(form, c, OP_CONIC)
}

/// The least subnormal double, 2^-1074: a product that underflows is off by at most half of
/// it, an error no bound relative to the result holds (Higham, Accuracy and Stability of
/// Numerical Algorithms, 2002, §2.1, the model with underflow).
const UNDERFLOW: f64 = 5e-324;

/// The highest degree each way [`lies_on_conic`] certifies: a conic sweep's or turn's own
/// degrees (2, 1) or (2, 2), elevated twice.
const CONIC_DEGREE_MAX: usize = 4;

/// An equation a Bézier patch's points are checked against: its residual on a patch of degrees
/// `p`, `q` with control points `points` (row by row, homogeneous where rational).
trait PatchEquation {
    fn residual<'a>(
        &self,
        p: usize,
        q: usize,
        points: impl Iterator<Item = &'a crate::nurbs::math::CPoint>,
    ) -> Residual;
}

impl PatchEquation for Implicit {
    fn residual<'a>(
        &self,
        p: usize,
        q: usize,
        points: impl Iterator<Item = &'a crate::nurbs::math::CPoint>,
    ) -> Residual {
        bezier_residual(p, q, points, self)
    }
}

/// [`lies_on`] and [`lies_on_conic`]: every Bézier patch of `form`'s residual of `e` within its
/// rounding.
fn every_patch_on(form: &BSplineSurface, e: &impl PatchEquation, op: &'static str) -> Result<bool> {
    let nurb = form.gw_nurb().ok_or_else(|| {
        Failure::new(op, SurfaceFailure::NoNurb)
            .with_status(SM_ERR)
            .into_error()
    })?;
    for row in decompose_to_bez(nurb)? {
        for patch in row {
            let (p, q) = patch.degrees();
            if !e.residual(p, q, patch.rows().flatten()).within() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Not upstream (#30689): the section of a fillet of two distances, the rational quadratic
/// through its feet, tangent there to the faces, its middle control point where the tangents
/// meet and its middle weight `w` (Piegl and Tiller, The NURBS Book, 1997, §7.2). In the
/// section's plane the barycentric coordinates `t` of its control triangle (foot, corner, foot)
/// meet `t_1^2 = 4 w^2 t_0 t_2` on it, a conic of the triangle's plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConicSection {
    /// Between two planes, swept along the line they meet in: `t_i = forms[i] . X + offsets[i]`
    /// with `X` from `origin` (each form square to the line).
    Sweep {
        /// The triangle's corner.
        origin: Vec3,
        /// Each barycentric coordinate's gradient.
        forms: [Vec3; 3],
        /// Each barycentric coordinate at `origin`.
        offsets: [f64; 3],
        /// The middle weight `w`.
        weight: f64,
    },
    /// Turned about the unit `axis` through `origin`: in the half-plane of `rho` (from the
    /// axis) and `z` (along it from `origin`), `t_i = a_i rho + b_i z + c_i` (`forms[i] = [a_i,
    /// b_i, c_i]`). Writing `t_1^2 - 4 w^2 t_0 t_2 = G + rho H` with `G`, `H` polynomial in
    /// `X`, the surface is `G^2 = rho^2 H^2` (`rho^2 = |X|^2 - (X . axis)^2`), the conic and its
    /// mirror image across the axis, as the torus's equation holds both its circles.
    Turn {
        /// A point of the axis, where `z` is 0.
        origin: Vec3,
        /// The unit axis.
        axis: Vec3,
        /// Each barycentric coordinate's `[a, b, c]`.
        forms: [[f64; 3]; 3],
        /// The middle weight `w`.
        weight: f64,
    },
}

impl ConicSection {
    /// A first-order estimate of how far `x` is from the surface, `|F| / |grad F|` of the
    /// section's equation in its plane: exact to first order near the surface and 0 on it (the
    /// distance to a conic needs a quartic's roots). A turn holds the conic and its mirror image
    /// across the axis, so `x` is taken at `rho` and at `-rho` in the half-plane, and the nearer
    /// branch counts.
    #[must_use]
    pub fn distance(&self, x: Vec3) -> f64 {
        let d = self.distance_scaled(x, None);
        if d.is_finite() {
            return d;
        }
        // Forms near f64::MAX, or a query whose affine values or radius pass it, overflow
        // before `first_order` can scale (#30695 review). The query and the origin are scaled
        // by `sv`, a power of two, and `distance_scaled` brings the terms back to about 1.
        // Ordinary inputs never reach this.
        let origin = match *self {
            Self::Sweep { origin, .. } | Self::Turn { origin, .. } => origin,
        };
        let largest = |v: Vec3| v.x.abs().max(v.y.abs()).max(v.z.abs());
        let sv = power_of_two_near(1.0 / largest(x).max(largest(origin)));
        self.distance_scaled(x, Some(sv))
    }

    /// Whether every nonzero form and offset stays a normal double once scaled by the power of
    /// two near the largest ([`lies_on_conic`]'s residual scales them so).
    fn forms_survive_scaling(&self) -> bool {
        let m = power_of_two_near(1.0 / self.largest_form());
        let ok = |v: f64| v == 0.0 || (m * v).is_normal();
        match *self {
            Self::Sweep { forms, offsets, .. } => forms
                .iter()
                .flat_map(|v| [v.x, v.y, v.z])
                .chain(offsets)
                .all(ok),
            Self::Turn { forms, .. } => forms.iter().flatten().copied().all(ok),
        }
    }

    /// Whether every nonzero radial form of a turn, scaled by the power of two near the
    /// largest form, keeps its square times `4 w^2` and the double's epsilon a normal double
    /// ([`lies_on_conic`]). A sweep has no radial forms: true.
    fn radial_forms_resolved(&self) -> bool {
        let Self::Turn { forms, weight, .. } = *self else {
            return true;
        };
        let m = power_of_two_near(1.0 / self.largest_form());
        let k = 4.0 * weight * weight;
        forms.iter().all(|[a, _, _]| {
            let x = m * a;
            *a == 0.0 || (k * x * x * f64::EPSILON).is_normal()
        })
    }

    /// The largest magnitude among the section's forms and offsets.
    fn largest_form(&self) -> f64 {
        match *self {
            Self::Sweep { forms, offsets, .. } => forms
                .iter()
                .flat_map(|v| [v.x, v.y, v.z])
                .chain(offsets)
                .fold(0.0_f64, |a, v| a.max(v.abs())),
            Self::Turn { forms, .. } => forms.iter().flatten().fold(0.0_f64, |a, v| a.max(v.abs())),
        }
    }

    /// [`Self::distance`] with the query and the origin scaled by `scale` (a power of two), or
    /// the plain estimate for `None`. Scaled, each barycentric coordinate becomes `sv t` and
    /// `F / |grad F|` scales by `sv`, which is divided out. The coordinates and gradients are
    /// [`Wide`] numbers from the forms on, so no product, sum or cancellation loses a term to
    /// the range of a double (#30695 review).
    fn distance_scaled(&self, x: Vec3, scale: Option<f64>) -> f64 {
        let sv = scale.unwrap_or(1.0);
        let wide = |v: Vec3| [Wide::of(v.x), Wide::of(v.y), Wide::of(v.z)];
        let d = match *self {
            Self::Sweep {
                origin,
                forms,
                offsets,
                weight,
            } => {
                let v = x * sv - origin * sv;
                // each affine value kept with its own exponent: `B y` of 2^-1200 is no zero
                let t = |f: Vec3, o: f64| {
                    let ([fx, fy, fz], [vx, vy, vz]) = (wide(f), wide(v));
                    fx.mul(vx)
                        .add(fy.mul(vy))
                        .add(fz.mul(vz))
                        .add(Wide::of(o).mul(Wide::of(sv)))
                };
                let ([f0, f1, f2], [o0, o1, o2]) = (forms, offsets);
                first_order([t(f0, o0), t(f1, o1), t(f2, o2)], forms.map(wide), weight)
            }
            Self::Turn {
                origin,
                axis,
                forms,
                weight,
            } => {
                let v = x * sv - origin * sv;
                let z = v.dot(axis);
                // the radius as the length of `v x axis`, not of `v - axis z`: far along the
                // axis that subtraction puts the axial rounding into the radial vector
                // (#30695 review); scaled, so a radius past sqrt(f64::MAX) does not overflow
                let across = v.cross(axis);
                // a cross product past f64::MAX is no zero radius: unscaled, the scaled
                // retry in [`Self::distance`] takes it (#30695 review)
                if !(across.x.is_finite() && across.y.is_finite() && across.z.is_finite()) {
                    return f64::INFINITY;
                }
                let rho = across.length_and_unit().map_or(0.0, |(length, _)| length);
                let at = |r: f64| {
                    let term = |a: f64, b: f64, c: f64| {
                        Wide::of(a)
                            .mul(Wide::of(r))
                            .add(Wide::of(b).mul(Wide::of(z)))
                            .add(Wide::of(c).mul(Wide::of(sv)))
                    };
                    first_order(
                        forms.map(|[a, b, c]| term(a, b, c)),
                        forms.map(|[a, b, _]| [Wide::of(a), Wide::of(b), Wide::of(0.0)]),
                        weight,
                    )
                };
                at(rho).min(at(-rho))
            }
        };
        d / sv
    }
}

/// `|F| / |grad F|` of `t_1^2 - 4 w^2 t_0 t_2` from the barycentric coordinates `t` and their
/// gradients `g` ([`ConicSection::distance`]).
///
/// Worked out in [`Wide`] numbers, each with its binary exponent kept apart from the double, so
/// no product, sum or quotient over- or underflows whatever the weight, the forms or the query:
/// a subnormal weight (1e-310) or `f64::MIN_POSITIVE` keeps its exponent in `4 w^2`, and a
/// gradient term that `t` multiplies by zero sets no scale for the others (forms of 2^1020
/// beside 2^-10). Only the final quotient is rounded to a double (#30695 review). Each term
/// keeps the rounding of one double operation, as before.
fn first_order(t: [Wide; 3], g: [[Wide; 3]; 3], weight: f64) -> f64 {
    let finite = |w: &Wide| w.m.is_finite();
    if !(t.iter().all(finite) && g.iter().flatten().all(finite) && weight.is_finite()) {
        return f64::INFINITY;
    }
    let ([t0, t1, t2], [g0, g1, g2]) = (t, g);
    let w = Wide::of(weight);
    let k = Wide::of(4.0).mul(w).mul(w);
    let f = t1.mul(t1).sub(k.mul(t0).mul(t2)).abs();
    // grad F = 2 t_1 g_1 - k (t_2 g_0 + t_0 g_2), one component at a time, each with its own
    // exponent through the cancellation: X terms of 2^1000 that cancel leave a Y term of
    // 2^-101 whole (#30695 review)
    let (two_t1, k_t2, k_t0) = (Wide::of(2.0).mul(t1), k.mul(t2), k.mul(t0));
    let component = |a: Wide, b: Wide, c: Wide| b.mul(two_t1).sub(a.mul(k_t2)).sub(c.mul(k_t0));
    let ([x0, y0, z0], [x1, y1, z1], [x2, y2, z2]) = (g0, g1, g2);
    let grad = wide_length([
        component(x0, x1, x2),
        component(y0, y1, y2),
        component(z0, z1, z2),
    ]);
    if grad.m == 0.0 {
        // no gradient: `F` itself
        return f.value();
    }
    f.div(grad).value()
}

/// The length of a vector of [`Wide`] components: each brought to the largest exponent among
/// the nonzero ones only now, after any cancellation, so a component more than 2^1022 times
/// smaller than the largest is all that rounds away.
fn wide_length(v: [Wide; 3]) -> Wide {
    let Some(top) = v.iter().filter(|w| w.m != 0.0).map(|w| w.e).max() else {
        return Wide::of(0.0);
    };
    let squares: f64 = v
        .iter()
        .map(|w| {
            let x = ldexp(w.m, w.e.saturating_sub(top));
            x * x
        })
        .sum();
    Wide::normal(squares.sqrt(), top)
}

/// A number `m 2^e` with `|m|` in [1, 2), or zero (`m` 0, `e` 0): [`first_order`]'s terms with
/// their exponents kept apart, as in counting-mode arithmetic (Hauser, "Handling floating-point
/// exceptions in numeric programs", ACM TOPLAS 18(2), 1996), so they never leave the range of
/// a double before the last step.
#[derive(Debug, Clone, Copy)]
struct Wide {
    m: f64,
    e: i32,
}

impl Wide {
    /// `x`, exactly; a value that is not finite is kept as it is.
    fn of(x: f64) -> Self {
        let (m, e) = split(x);
        Self { m, e }
    }

    /// `m 2^e` brought back to the form (`m` may be any finite double).
    fn normal(m: f64, e: i32) -> Self {
        let w = Self::of(m);
        if w.m == 0.0 {
            return Self { m: 0.0, e: 0 };
        }
        Self {
            m: w.m,
            e: w.e.saturating_add(e),
        }
    }

    fn mul(self, o: Self) -> Self {
        Self::normal(self.m * o.m, self.e.saturating_add(o.e))
    }

    /// `self / o` for a nonzero `o`.
    fn div(self, o: Self) -> Self {
        Self::normal(self.m / o.m, self.e.saturating_sub(o.e))
    }

    fn neg(self) -> Self {
        Self {
            m: -self.m,
            e: self.e,
        }
    }

    fn abs(self) -> Self {
        Self {
            m: self.m.abs(),
            e: self.e,
        }
    }

    /// `self - o`, both brought to the larger exponent first: the smaller loses only what
    /// falls below the larger's last bit, as in a plain subtraction.
    fn sub(self, o: Self) -> Self {
        if o.m == 0.0 {
            return self;
        }
        if self.m == 0.0 {
            return o.neg();
        }
        let top = self.e.max(o.e);
        Self::normal(
            ldexp(self.m, self.e.saturating_sub(top)) - ldexp(o.m, o.e.saturating_sub(top)),
            top,
        )
    }

    fn add(self, o: Self) -> Self {
        self.sub(o.neg())
    }

    /// The double nearest, infinite or zero where the value leaves the range.
    fn value(self) -> f64 {
        ldexp(self.m, self.e)
    }
}

/// `x` as `(m, e)` with `x = m 2^e` and `|m|` in [1, 2), exactly, subnormals included; `(x, 0)`
/// for zero or a value that is not finite.
fn split(x: f64) -> (f64, i32) {
    if x == 0.0 || !x.is_finite() {
        return (x, 0);
    }
    if !x.is_normal() {
        // 2^64 brings every subnormal to a normal double, exactly
        let (m, e) = split(x * pow2(64));
        return (m, e.saturating_sub(64));
    }
    let bits = x.to_bits();
    let field = i32::try_from((bits >> 52) & 0x7ff).unwrap_or(1023);
    let m = f64::from_bits((bits & !(0x7ff_u64 << 52)) | (1023_u64 << 52));
    (m, field.saturating_sub(1023))
}

/// `m 2^e`, by steps of 2^1000 that are exact while the result is in range, so it is rounded
/// once, where it leaves the normal range (to a subnormal, zero or infinity).
fn ldexp(m: f64, e: i32) -> f64 {
    let (mut m, mut e) = (m, e);
    while e > 1000 && m.is_finite() && m != 0.0 {
        m *= pow2(1000);
        e = e.saturating_sub(1000);
    }
    while e < -1000 && m != 0.0 {
        m *= pow2(-1000);
        e = e.saturating_add(1000);
    }
    if m == 0.0 || !m.is_finite() {
        return m;
    }
    m * pow2(e)
}

/// `2^e` for `e` in [-1022, 1023], exactly; 1 outside it (never asked for by [`ldexp`]).
fn pow2(e: i32) -> f64 {
    match u64::try_from(e.saturating_add(1023)) {
        Ok(field) if (1..=2046).contains(&field) => f64::from_bits(field << 52),
        _ => 1.0,
    }
}

impl PatchEquation for ConicSection {
    /// The section's equation on the patch, each Bernstein coefficient with a bound on its error
    /// worked out alongside it ([`Bounded`]): from the stored points, the forms and the weight,
    /// each known to a few ulps, through every product and sum, so no size of the terms is
    /// derived by hand. Coordinates and forms are first scaled by powers of two, exactly, so no
    /// product overflows (#30689 review).
    fn residual<'a>(
        &self,
        p: usize,
        q: usize,
        points: impl Iterator<Item = &'a crate::nurbs::math::CPoint>,
    ) -> Residual {
        let points: Vec<&crate::nurbs::math::CPoint> = points.collect();
        // A turn's section far along its axis from `origin` is checked from a point of the
        // axis level with the patch: `t_i = a_i rho + b_i z + c_i` loses the cancellation of
        // its axial terms at `z ~ D` otherwise (#30695 review). Moved by `z0`, the forms keep
        // their meaning with `c_i + b_i z0`, and the rounded new origin is off the exact one by
        // `shift` per coordinate, carried as an error of every point.
        let (origin, z0, shift) = match *self {
            Self::Sweep { origin, .. } => (origin, 0.0, [0.0; 3]),
            Self::Turn { origin, axis, .. } => match level_with(&points, origin, axis) {
                Some(z0) => {
                    let along = axis * z0;
                    let shift = [
                        (origin.x, along.x),
                        (origin.y, along.y),
                        (origin.z, along.z),
                    ]
                    .map(|(o, a)| gamma(3) * (o.abs() + a.abs()));
                    (origin + along, z0, shift)
                }
                None => (origin, 0.0, [0.0; 3]),
            },
        };
        let Moved {
            xs,
            ws,
            size,
            absolute,
            absolutes,
            wmax,
            ..
        } = moved(p, q, points.into_iter(), origin);
        // the axes the equation reads: a sweep reads only those its forms have a component
        // along; a turn reads all three (its rho)
        let read: [bool; 3] = match *self {
            Self::Sweep { forms, .. } => {
                [0, 1, 2].map(|c| forms.iter().any(|v| [v.x, v.y, v.z].get(c) != Some(&0.0)))
            }
            Self::Turn { .. } => [true; 3],
        };
        // the homogeneous coordinates scaled by one power of two: the equation is homogeneous
        // in them, so its zero set is the same. The scale comes from the coordinates it reads:
        // an axis it does not read (a sweep's long extrusion) must not shrink the others until
        // their products underflow to a zero coefficient with a zero radius (#30695 review)
        let used = xs
            .iter()
            .zip(read)
            .filter(|(_, r)| *r)
            .fold(0.0_f64, |a, (x, _)| a.max(x.max_abs()));
        // the forms, each scaled by `m` (a power of two) to a largest term of about 1; a
        // turn's constant terms are `c_i + b_i z0` from the level of the patch
        // (a sweep has none: zeros, unread)
        let turn_forms = match *self {
            Self::Sweep { .. } => [[Scalar::exact(0.0); 3]; 3],
            Self::Turn { forms, .. } => forms.map(|[a, b, c]| {
                [
                    Scalar::near(a),
                    Scalar::near(b),
                    Scalar::near(c).add(Scalar::near(b).mul(Scalar::exact(z0))),
                ]
            }),
        };
        let m = power_of_two_near(
            1.0 / match *self {
                Self::Sweep { forms, offsets, .. } => forms
                    .iter()
                    .flat_map(|v| [v.x, v.y, v.z])
                    .chain(offsets)
                    .fold(0.0_f64, |a, v| a.max(v.abs())),
                Self::Turn { .. } => turn_forms
                    .iter()
                    .flatten()
                    .fold(0.0_f64, |a, v| a.max(v.v.abs())),
            },
        );
        // One scale for the coordinates, from the size of the barycentric terms they make, not
        // of the coordinates alone: forms of 1e-200 against coordinates of 1e200 make terms of
        // 1, which a scale from the coordinates took to 1e-200 and their products to zero, so
        // a patch off the conic passed (#30695 review). Capped, so no scaled coordinate (nor a
        // turn's squared one) overflows where a form is tiny.
        let (terms, cap) = match *self {
            Self::Sweep { forms, offsets, .. } => (
                forms
                    .iter()
                    .zip(offsets)
                    .map(|(f, o)| {
                        [f.x, f.y, f.z]
                            .iter()
                            .zip(&xs)
                            .map(|(c, x)| (m * c).abs() * x.max_abs())
                            .sum::<f64>()
                            + (m * o).abs() * wmax
                    })
                    .fold(0.0_f64, f64::max),
                det::powi(2.0, 1000),
            ),
            // |rho| and |z| are at most sqrt 3 `used`, under 2 `used`
            Self::Turn { .. } => (
                turn_forms
                    .iter()
                    .map(|[a, b, c]| {
                        ((m * a.v).abs() + (m * b.v).abs()) * 2.0 * used + (m * c.v).abs() * wmax
                    })
                    .fold(0.0_f64, f64::max),
                det::powi(2.0, 500),
            ),
        };
        let by_coordinates = power_of_two_near(1.0 / used.max(wmax));
        let s = if terms.is_finite() && terms > 0.0 {
            power_of_two_near(1.0 / terms).min(by_coordinates * cap)
        } else {
            by_coordinates
        };
        // Every nonzero term `form x coordinate`, at its largest on the patch and scaled, must
        // keep its square times `4 w^2` and the double's epsilon a normal double: a term whose
        // square underflows adds nothing the coefficients resolve, and where it is all the
        // equation has left, a patch far off passed (a turn's radial forms of 2^-600 beside 1,
        // at rho in [1, 2], #30695 review). Worked out with the exponents kept apart, so the
        // test itself does not underflow. Such a patch is not certified.
        let unresolved = {
            let weight = match *self {
                Self::Sweep { weight, .. } | Self::Turn { weight, .. } => weight,
            };
            let k = Wide::of(4.0)
                .mul(Wide::of(weight))
                .mul(Wide::of(weight))
                .mul(Wide::of(f64::EPSILON));
            let term = |form: f64, reach: f64| {
                Wide::of(m)
                    .mul(Wide::of(form))
                    .mul(Wide::of(reach))
                    .mul(Wide::of(s))
            };
            let lost = |t: Wide| t.m != 0.0 && !k.mul(t).mul(t).value().is_normal();
            match *self {
                Self::Sweep { forms, offsets, .. } => forms.iter().zip(offsets).any(|(f, o)| {
                    [f.x, f.y, f.z]
                        .iter()
                        .zip(&xs)
                        .zip(read)
                        .any(|((c, x), r)| r && lost(term(*c, x.max_abs())))
                        || lost(term(o, wmax))
                }),
                Self::Turn { .. } => turn_forms.iter().any(|[a, b, c]| {
                    lost(term(a.v, 2.0 * used))
                        || lost(term(b.v, 2.0 * used))
                        || lost(term(c.v, wmax))
                }),
            }
        };
        let xb: [Bounded; 3] = [0, 1, 2].map(|c| {
            if read.get(c) == Some(&false) {
                // not read: zero, so a scaled huge extent cannot overflow into a 0 x inf term
                return Bounded::with_radius(ws.scaled(0.0), 0.0);
            }
            let x = xs.get(c).map_or_else(|| ws.scaled(0.0), |x| x.scaled(s));
            // each stored coordinate a few ulps off at its absolute size, then moved to `O`;
            // a turn's origin moved level with the patch is off by `shift` more, times W
            let moved_by = shift.get(c).copied().unwrap_or(0.0) * wmax * (1.0 + gamma(2));
            let r = gamma(8) * s * absolutes.get(c).copied().unwrap_or(absolute) + s * moved_by;
            Bounded::with_radius(x, r)
        });
        let wb = {
            let w = ws.scaled(s);
            let r: Vec<f64> = w.c.iter().map(|v| gamma(4) * v.abs()).collect();
            Bounded { v: w, r }
        };
        let least_weight = ws.c.iter().copied().fold(f64::INFINITY, f64::min);
        let k = {
            let w = Scalar::near(match *self {
                Self::Sweep { weight, .. } | Self::Turn { weight, .. } => weight,
            });
            w.mul(w).mul(Scalar::exact(4.0))
        };
        let (f, slack, degree) = match *self {
            Self::Sweep { forms, offsets, .. } => {
                let t = |v: Vec3, o: f64| {
                    let [x, y, z] = &xb;
                    x.combine(Scalar::near(m * v.x), y, Scalar::near(m * v.y))
                        .combine(Scalar::exact(1.0), z, Scalar::near(m * v.z))
                        .combine(Scalar::exact(1.0), &wb, Scalar::near(m * o))
                };
                let [f0, f1, f2] = forms;
                let [o0, o1, o2] = offsets;
                let (t0, t1, t2) = (t(f0, o0), t(f1, o1), t(f2, o2));
                (
                    t1.mul(&t1)
                        .combine(Scalar::exact(1.0), &t0.mul(&t2), k.neg()),
                    0.0,
                    2,
                )
            }
            Self::Turn { axis, .. } => {
                let [x, y, z] = &xb;
                let along = x
                    .combine(Scalar::near(axis.x), y, Scalar::near(axis.y))
                    .combine(Scalar::exact(1.0), z, Scalar::near(axis.z));
                let one = Scalar::exact(1.0);
                // rho^2 from the components square to the axis, never |x|^2 - along^2: there the
                // radial part is the small difference of two large squares, and their rounding
                // hides it (a strip far along the axis of a long, thin turn passed off its section,
                // #30695 review). On an axis along a coordinate axis, `along` drops out of two of them.
                let perp = |c: &Bounded, a: f64| c.combine(one, &along, Scalar::near(a).neg());
                let (px, py, pz) = (perp(x, axis.x), perp(y, axis.y), perp(z, axis.z));
                let rho2 =
                    px.mul(&px)
                        .combine(one, &py.mul(&py), one)
                        .combine(one, &pz.mul(&pz), one);
                let [[a0, b0, c0], [a1, b1, c1], [a2, b2, c2]] =
                    turn_forms.map(|f| f.map(|v| Scalar::exact(m).mul(v)));
                // t_i = a_i rho + M_i, M_i = b_i z + c_i W
                let mi = |b: Scalar, c: Scalar| along.combine(b, &wb, c);
                let (m0, m1, m2) = (mi(b0, c0), mi(b1, c1), mi(b2, c2));
                let g = rho2
                    .combine(a1.mul(a1).sub(k.mul(a0).mul(a2)), &m1.mul(&m1), one)
                    .combine(one, &m0.mul(&m2), k.neg());
                let h = m1
                    .combine(a1.mul(Scalar::exact(2.0)), &m2, k.mul(a0).neg())
                    .combine(one, &m0, k.mul(a2).neg());
                // H = hz z + hw W. Where both vanish within their bounds (a section whose turn
                // is even in rho, as a circle about a centre on the axis: a sphere), the section
                // is G + rho H = 0 with rho H within `slack`, so G itself is checked: squared, a
                // patch 1e-7 off would pass (G^2 ~ 1e-14 under the quartic's rounding).
                let hz = a1
                    .mul(b1)
                    .mul(Scalar::exact(2.0))
                    .sub(k.mul(a0.mul(b2).add(a2.mul(b0))));
                let hw = a1
                    .mul(c1)
                    .mul(Scalar::exact(2.0))
                    .sub(k.mul(a0.mul(c2).add(a2.mul(c0))));
                if hz.vanishes() && hw.vanishes() {
                    // |rho| <= √3 size and |z| <= √3 size, both under 2 size (scaled by `s`)
                    let ss = s * size;
                    let slack = 2.0 * ss * (2.0 * ss * hz.magnitude() + s * wmax * hw.magnitude());
                    (g, slack * (1.0 + gamma(8)), 2)
                } else {
                    (
                        g.mul(&g).combine(one, &rho2.mul(&h.mul(&h)), one.neg()),
                        0.0,
                        4,
                    )
                }
            }
        };
        // an unresolved term bounds nothing: every coefficient's rounding is infinite
        let radii: Vec<f64> =
            f.r.iter()
                .map(|r| if unresolved { f64::INFINITY } else { r + slack })
                .collect();
        let tol = radii.iter().copied().fold(0.0_f64, f64::max);
        Residual {
            degree,
            coefficients: f.v.c,
            radii,
            tol,
            absolute,
            wmax,
            least_weight,
        }
    }
}

/// Where along `axis` from `origin` a patch lies, when it is far from `origin` against its own
/// length along the axis (more than four times it): the middle of the stored points' range,
/// or `None` (a point at infinity, a weight not positive, values that are not numbers, or a
/// patch near `origin`, which is checked from `origin` as before).
fn level_with(points: &[&crate::nurbs::math::CPoint], origin: Vec3, axis: Vec3) -> Option<f64> {
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for c in points {
        let w = if c.w == NOW { 1.0 } else { c.w };
        if !(w > 0.0 && w.is_finite()) {
            return None;
        }
        let z = if c.z == NOZ { 0.0 } else { c.z };
        let along = (Vec3::new(c.x / w, c.y / w, z / w) - origin).dot(axis);
        if !along.is_finite() {
            return None;
        }
        low = low.min(along);
        high = high.max(along);
    }
    let middle = low * 0.5 + high * 0.5;
    (middle.is_finite() && middle.abs() > 4.0 * (high - low)).then_some(middle)
}

/// `2^e` nearest `x` from below for a positive finite `x`, else 1: a scale that rounds nothing.
fn power_of_two_near(x: f64) -> f64 {
    if !(x.is_finite() && x > 0.0) {
        return 1.0;
    }
    let mut s = 1.0_f64;
    // at most about 1074 halvings or doublings: the exponent range of a double
    while s * 2.0 <= x && s < f64::MAX / 2.0 {
        s *= 2.0;
    }
    while s > x && s > f64::MIN_POSITIVE {
        s *= 0.5;
    }
    s
}

/// A number and a bound on its error (midpoint and radius), for the constants of a section's
/// equation: each operation adds the error its operands carry into it and its own rounding.
#[derive(Debug, Clone, Copy)]
struct Scalar {
    v: f64,
    r: f64,
}

impl Scalar {
    /// A value known exactly.
    fn exact(v: f64) -> Self {
        Self { v, r: 0.0 }
    }

    /// A value computed elsewhere, known to a few ulps.
    fn near(v: f64) -> Self {
        Self {
            v,
            r: gamma(4) * v.abs(),
        }
    }

    fn neg(self) -> Self {
        Self {
            v: -self.v,
            r: self.r,
        }
    }

    fn mul(self, o: Self) -> Self {
        let v = self.v * o.v;
        // a product that underflows is off by up to half the least subnormal, which no
        // relative bound holds (#30695 review): [`UNDERFLOW`] per product
        let r = (self.v.abs() * o.r + self.r * o.v.abs() + self.r * o.r + gamma(1) * v.abs())
            * (1.0 + gamma(4))
            + 4.0 * UNDERFLOW;
        Self { v, r }
    }

    fn add(self, o: Self) -> Self {
        let v = self.v + o.v;
        Self {
            v,
            r: (self.r + o.r + gamma(1) * v.abs()) * (1.0 + gamma(4)),
        }
    }

    fn sub(self, o: Self) -> Self {
        self.add(o.neg())
    }

    /// Zero within its bound.
    fn vanishes(self) -> bool {
        self.v.abs() <= self.r
    }

    /// Its largest possible size.
    fn magnitude(self) -> f64 {
        (self.v.abs() + self.r) * (1.0 + gamma(2))
    }
}

/// A Bernstein polynomial with a bound on each coefficient's error (running error analysis:
/// Higham, Accuracy and Stability of Numerical Algorithms, 2002, ch. 3; Jeannerod and Rump,
/// "Improved error bounds for inner products in floating-point arithmetic", 2013): every
/// operation carries its operands' bounds into the result and adds its own rounding,
/// `gamma_n` times the sum of the absolute terms it adds, so the bound of each coefficient is
/// worked out with it, not derived by hand.
#[derive(Debug, Clone)]
struct Bounded {
    v: BPoly,
    r: Vec<f64>,
}

impl Bounded {
    fn with_radius(v: BPoly, r: f64) -> Self {
        let r = vec![r; v.c.len()];
        Self { v, r }
    }

    fn radii(&self) -> BPoly {
        BPoly {
            p: self.v.p,
            q: self.v.q,
            c: self.r.clone(),
        }
    }

    /// The product: `|a| r_b + r_a |b| + r_a r_b` carried, plus the product's own rounding (a
    /// binomial weight of up to some 60 operations, two products and the sum of the terms).
    fn mul(&self, o: &Self) -> Self {
        let v = self.v.mul(&o.v);
        let (a, b) = (self.v.abs(), o.v.abs());
        let (ra, rb) = (self.radii(), o.radii());
        let carried = a
            .mul(&rb)
            .combine(1.0, &ra.mul(&b), 1.0)
            .combine(1.0, &ra.mul(&rb), 1.0);
        let size = a.mul(&b);
        let n = (self.v.p + 1) * (self.v.q + 1) * (o.v.p + 1) * (o.v.q + 1) + 64;
        let g = gamma(n);
        // each of the up to `n` products of a coefficient and of its carried bound may
        // underflow, off by up to [`UNDERFLOW`] each, which no relative bound holds: a residual
        // whose products all underflow read 0 within 0, though it was not 0 (#30695 review)
        let eta = 4.0 * UNDERFLOW * f64::from(u32::try_from(n).unwrap_or(u32::MAX));
        let r = carried
            .c
            .iter()
            .zip(&size.c)
            .map(|(c, m)| (c + g * m) * (1.0 + g) + eta)
            .collect();
        Self { v, r }
    }

    /// `a self + b o`, of the same degrees.
    fn combine(&self, a: Scalar, o: &Self, b: Scalar) -> Self {
        let v = self.v.combine(a.v, &o.v, b.v);
        let r = self
            .v
            .c
            .iter()
            .zip(&self.r)
            .zip(o.v.c.iter().zip(&o.r))
            .map(|((x, rx), (y, ry))| {
                let size = (a.v * x).abs() + (b.v * y).abs();
                let carried =
                    a.v.abs() * rx + a.r * (x.abs() + rx) + b.v.abs() * ry + b.r * (y.abs() + ry);
                (carried + gamma(3) * size) * (1.0 + gamma(4)) + 8.0 * UNDERFLOW
            })
            .collect();
        Self { v, r }
    }
}

/// Whether the rational curve `curve` lies on `a`, as [`lies_on`] checks it of a surface:
/// on every Bézier segment (a patch of degrees `(p, 0)`), every Bernstein coefficient of the
/// implicit equation is within the rounding of computing it from the segment's control
/// points as they are stored. Nothing is sampled.
///
/// What it shows is that the segments' points are on `a` to the rounding of evaluating
/// the equation at part scale, not exact containment: the bound does not cover the
/// rounding of the Bézier decomposition (its knot insertion), nor of any trim or
/// construction that made `curve`; a curve moved off `a` by more than that rounding is
/// refused.
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of the Bézier decomposition.
pub fn curve_lies_on(curve: &BSplineCurve, a: &Implicit) -> Result<bool> {
    let nurb = curve
        .nurb
        .as_ref()
        .ok_or_else(|| SolidError::surface(OP, SurfaceFailure::CurveWithoutNurb))?;
    for seg in nurb.decompose_bez()? {
        if !bezier_on(seg.degree(), 0, seg.cpts().iter(), a) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The plane `form` lies on, certified by [`lies_on`]: through its first control point,
/// normal to the two of its control points' chords from there that span the most (the
/// farthest point, then the one farthest off that chord), so the normal is as well
/// conditioned as the net allows. `None` where the net spans no plane (its points on one
/// line) or does not lie on that one: a net off a plane by more than the rounding of its
/// stored points is no plane.
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of [`lies_on`].
pub fn plane_of_net(form: &BSplineSurface) -> Result<Option<Implicit>> {
    let (net, _, _) = euclidean_net(form)?;
    let points: Vec<Vec3> = net.into_iter().flatten().collect();
    let Some(&origin) = points.first() else {
        return Ok(None);
    };
    let far = |a: &&Vec3, b: &&Vec3| (**a - origin).length().total_cmp(&(**b - origin).length());
    let Some(&along) = points.iter().max_by(far) else {
        return Ok(None);
    };
    let chord = along - origin;
    let off = |a: &&Vec3, b: &&Vec3| {
        let (x, y) = (chord.cross(**a - origin), chord.cross(**b - origin));
        x.length().total_cmp(&y.length())
    };
    let Some(&across) = points.iter().max_by(off) else {
        return Ok(None);
    };
    let Ok(normal) = chord.cross(across - origin).unitize() else {
        return Ok(None);
    };
    let plane = Implicit::Plane { origin, normal };
    Ok(lies_on(form, &plane)?.then_some(plane))
}

/// A Bezier patch's control points `points` moved to `origin` in homogeneous coordinates
/// (`X W = H - O W`), as [`bezier_residual`] and the conic sections' residual read them, with
/// their sizes: the largest coordinate (`size`), the largest absolute homogeneous term of the
/// move (`absolute`, `|H| + |O| W`, at least `size`) and the largest weight.
struct Moved {
    xs: [BPoly; 3],
    ws: BPoly,
    size: f64,
    absolute: f64,
    /// `absolute` of each coordinate: a coordinate's stored points are known to the rounding at
    /// its own size, so a coordinate no form uses adds nothing (#30689 review)
    absolutes: [f64; 3],
    wmax: f64,
}

fn moved<'a>(
    p: usize,
    q: usize,
    points: impl Iterator<Item = &'a crate::nurbs::math::CPoint>,
    origin: Vec3,
) -> Moved {
    let mut x = [Vec::new(), Vec::new(), Vec::new()];
    let mut w = Vec::new();
    // the largest absolute homogeneous term of the move to O, `|H| + |O| W`: the
    // stored points are known to their rounding at this size, and the move rounds
    // at it, however near O they lie
    let mut absolute = 0.0_f64;
    let mut absolutes = [0.0_f64; 3];
    let om = origin.x.abs().max(origin.y.abs()).max(origin.z.abs());
    for c in points {
        // (stored weighted when rational: H, homogeneous either way)
        let wi = if c.w == NOW { 1.0 } else { c.w };
        // a net in the XY plane stores no Z: it is 0, as for the net's other readers
        // (#30695 review)
        let cz = if c.z == NOZ { 0.0 } else { c.z };
        let hm = c.x.abs().max(c.y.abs()).max(cz.abs());
        absolute = absolute.max(hm + om * wi.abs());
        for (a, (h, o)) in
            absolutes
                .iter_mut()
                .zip([(c.x, origin.x), (c.y, origin.y), (cz, origin.z)])
        {
            *a = a.max(h.abs() + o.abs() * wi.abs());
        }
        // X W = H - O W
        let xw = Vec3::new(c.x, c.y, cz) - origin * wi;
        x[0].push(xw.x);
        x[1].push(xw.y);
        x[2].push(xw.z);
        w.push(wi);
    }
    let poly = |c: Vec<f64>| BPoly { p, q, c };
    let [x0, x1, x2] = x;
    let (xs, ws) = ([poly(x0), poly(x1), poly(x2)], poly(w));
    let sizes = xs.each_ref().map(BPoly::max_abs);
    let size = sizes.iter().copied().fold(0.0_f64, f64::max);
    let absolute = absolute.max(size);
    for (a, s) in absolutes.iter_mut().zip(sizes) {
        *a = a.max(s);
    }
    let wmax = ws.max_abs();
    Moved {
        xs,
        ws,
        size,
        absolute,
        absolutes,
        wmax,
    }
}

/// The [`Residual`] of `a`'s equation over the Bézier patch of degrees `(p, q)` with
/// homogeneous points `points` (row by row).
fn bezier_residual<'a>(
    p: usize,
    q: usize,
    points: impl Iterator<Item = &'a crate::nurbs::math::CPoint>,
    a: &Implicit,
) -> Residual {
    let origin = match *a {
        Implicit::Plane { origin, .. } | Implicit::Cone { origin, .. } => origin,
        Implicit::Sphere { centre, .. } | Implicit::Torus { centre, .. } => centre,
    };
    let Moved {
        xs,
        ws,
        size,
        absolute,
        wmax,
        ..
    } = moved(p, q, points, origin);
    let dot = |v: Vec3| xs[0].combine(v.x, &xs[1], v.y).combine(1.0, &xs[2], v.z);
    let norm2 = || {
        xs[0]
            .mul(&xs[0])
            .combine(1.0, &xs[1].mul(&xs[1]), 1.0)
            .combine(1.0, &xs[2].mul(&xs[2]), 1.0)
    };
    let w2 = ws.mul(&ws);
    let (f, scale, degree) = match *a {
        Implicit::Plane { normal, .. } => (dot(normal), absolute, 1),
        Implicit::Cone {
            axis,
            radius,
            tan_angle,
            ..
        } => {
            let along = dot(axis);
            let r = ws.combine(radius, &along, tan_angle);
            let f = norm2()
                .combine(1.0, &along.mul(&along), -1.0)
                .combine(1.0, &r.mul(&r), -1.0);
            let s = size + (radius + tan_angle.abs() * size) * wmax;
            let sa = absolute + (radius + tan_angle.abs() * absolute) * wmax;
            (f, s * sa, 2)
        }
        Implicit::Sphere { radius, .. } => {
            let f = norm2().combine(1.0, &w2, -radius * radius);
            let s = size + radius * wmax;
            (f, s * (absolute + radius * wmax), 2)
        }
        Implicit::Torus {
            axis, major, minor, ..
        } => {
            let n2 = norm2();
            let along = dot(axis);
            let g = n2.combine(1.0, &w2, major * major - minor * minor);
            let radial = n2.combine(1.0, &along.mul(&along), -1.0);
            let f = g
                .mul(&g)
                .combine(1.0, &radial.mul(&w2), -4.0 * major * major);
            let s = size + (major + minor) * wmax;
            (f, s * s * s * (absolute + (major + minor) * wmax), 4)
        }
    };
    let tol = gamma(4 * degree * (p + 1) * (q + 1) + 16) * scale;
    let least_weight = ws.c.iter().copied().fold(f64::INFINITY, f64::min);
    Residual {
        coefficients: f.c,
        radii: Vec::new(),
        tol,
        degree,
        absolute,
        wmax,
        least_weight,
    }
}

/// Whether the Bézier patch of degrees `(p, q)` with homogeneous points `points` (row by
/// row) lies on `a` ([`lies_on`]): every coefficient of its [`Residual`] within the
/// rounding of computing it.
fn bezier_on<'a>(
    p: usize,
    q: usize,
    points: impl Iterator<Item = &'a crate::nurbs::math::CPoint>,
    a: &Implicit,
) -> bool {
    bezier_residual(p, q, points, a).within()
}

/// [`lies_on`]'s acceptance turned into a distance, ARGUED (not checked by a certificate):
/// how far a point of the surface `form` describes can lie from `a`'s surface, where
/// [`lies_on`] accepts `form`; `None` where it does not, for a torus, for a weight that is
/// not positive, for a patch whose rounding `τ` is below `MIN_POSITIVE / ε` or whose weight
/// power `W₀^d` is below `MIN_POSITIVE`, or for a bound (any patch's) that is not finite.
/// The `γ` model of `τ` leaves out underflow: each of a coefficient's `n` operations
/// (`n = 4d(p+1)(q+1) + 16`) may add up to `2⁻¹⁰⁷⁴` absolutely, `n · 2⁻¹⁰⁷⁴` in all. With
/// `τ ≥ MIN_POSITIVE / ε = 2⁻⁹⁷⁰` that is at most `n · 2⁻¹⁰⁴ · τ`, far inside the final
/// growth by `8ε` for any `n` below `2⁴⁹`. Points of tiny weight, whose coefficients
/// underflow to zeros that pass on nothing, are refused that way.
///
/// On a Bézier patch with least weight `W₀ > 0` (a rational patch's weight is a convex
/// combination of its points' weights, so at least `W₀` everywhere), every coefficient of
/// `a`'s equation of degree `d` in `(X W, W)` is computed within `τ` ([`lies_on`]'s
/// rounding) and accepted within `τ`, so the exact coefficient is within `2τ`, and by the
/// convex hull property of the Bernstein basis `|W^d F(X)| ≤ 2τ` over the whole patch:
/// `|F(X)| ≤ 2τ / W₀^d`. For a plane `F` is the signed distance (over the normal's
/// length, a few roundings from 1). For a cone whose stored axis `a` has `|a|² = 1 + δ`
/// (`δ` enclosed in `delta` by the caller; [`AnalyticSupport::implicit`] need not give a
/// unit axis), with `s` the height along the unit axis `â`, `ρ` the distance from it and
/// `R = r + t |a| s`: `|X|² − (a · X)² = ρ² − δ s²`, so `F = ρ² − δ s² − R²`. The surface is
/// one of revolution about `â`, of radius `ρ_P = √(R² + δ s²)` at height `s` where
/// `R² + δ s² ≥ 0`; there `ρ² − ρ_P² = F` and `|ρ − ρ_P| ≤ ρ + ρ_P`, so the point is within
/// `|ρ − ρ_P| ≤ √|F|` of the surface, radially at its height. With `δ < 0` the surface has
/// no point at a height where `|R| < √|δ| |s|` (a band about the apex), and a point there
/// has no such bound: a patch whose heights reach that band gives `None` (conservative;
/// with `δ ≥ 0`, or `δ` exactly 0 for a cardinal axis, every height has a point). A sphere
/// is the same with `|X|` for `ρ` and `R = r`. The square root is the bound near a cone's
/// apex, where `ρ_P` is small; elsewhere `|F| / (ρ + ρ_P)` is far smaller, but the bound
/// does not need it.
///
/// [`lies_on`] does not cover the rounding of the Bézier decomposition (knot insertion,
/// a chain of at most `p + q` convex combinations per point, each a few roundings of the
/// homogeneous terms' size): a patch point is moved by at most `γ · 2 absolute` in `H`
/// and `γ · W_max` in `W` (`γ = γ_{4(p+q)+4}`, `absolute` the largest coordinate of
/// `|H| + |O| W`), so the Euclidean point `X = H / W` by at most
/// `(|δH| + |X| |δW|) / W₀ ≤ 2 γ absolute (1 + W_max / W₀) / W₀`. That slack is added to
/// each patch's bound. The whole is the largest over the patches, grown by a few roundings.
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of the Bézier decomposition.
pub fn distance_bound(form: &BSplineSurface, a: &Implicit, delta: [f64; 2]) -> Result<Option<f64>> {
    if matches!(a, Implicit::Torus { .. }) {
        return Ok(None);
    }
    // the most negative `δ` may be (0 when it cannot be below 0)
    let below = match delta {
        [lo, hi] if lo <= hi => (-lo).max(0.0),
        _ => return Ok(None),
    };
    let nurb = form.gw_nurb().ok_or_else(|| {
        Failure::new(OP, SurfaceFailure::NoNurb)
            .with_status(SM_ERR)
            .into_error()
    })?;
    let mut bound = 0.0_f64;
    for row in decompose_to_bez(nurb)? {
        for patch in row {
            let (p, q) = patch.degrees();
            let points: Vec<_> = patch.rows().flatten().collect();
            let Some(patch_bound) = segment_distance_bound(p, q, &points, a, below, false) else {
                return Ok(None);
            };
            bound = bound.max(patch_bound);
        }
    }
    let bound = bound * (1.0 + 8.0 * f64::EPSILON);
    Ok(bound.is_finite().then_some(bound))
}

/// [`distance_bound`] of the rational curve `curve`: the same bound on every Bézier segment
/// of it (a patch of degrees `(p, 0)`, as [`curve_lies_on`] checks it), the decomposition's
/// rounding that of a chain of at most `p` convex combinations per point. On a cone the
/// distance is the smaller of `√|F|` and `|F| / ρ_P` (`|ρ − ρ_P| = |F| / (ρ + ρ_P)`), `ρ_P`
/// at least [`radius_floor`] over the segment's heights where it has one: away from the
/// apex a residual `|F|` of a circle of radius `ρ` moves it by about `|F| / 2ρ`, not `√|F|`.
/// `None` where [`curve_lies_on`] does not accept it, and as [`distance_bound`].
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of the Bézier decomposition.
pub fn curve_distance_bound(
    curve: &BSplineCurve,
    a: &Implicit,
    delta: [f64; 2],
) -> Result<Option<f64>> {
    if matches!(a, Implicit::Torus { .. }) {
        return Ok(None);
    }
    let below = match delta {
        [lo, hi] if lo <= hi => (-lo).max(0.0),
        _ => return Ok(None),
    };
    let nurb = curve
        .nurb
        .as_ref()
        .ok_or_else(|| SolidError::surface(OP, SurfaceFailure::CurveWithoutNurb))?;
    let mut bound = 0.0_f64;
    for seg in nurb.decompose_bez()? {
        let points: Vec<_> = seg.cpts().iter().collect();
        let Some(seg_bound) = segment_distance_bound(seg.degree(), 0, &points, a, below, true)
        else {
            return Ok(None);
        };
        bound = bound.max(seg_bound);
    }
    let bound = bound * (1.0 + 8.0 * f64::EPSILON);
    Ok(bound.is_finite().then_some(bound))
}

/// Not upstream: a certified bound on how far every point of the rational curve `curve` lies
/// from the plane or cone (a cylinder included) `a`, whether or not it lies on it, as
/// [`off_surface_bound`] bounds a surface; `None` for a sphere or torus, a weight that is not
/// positive, a cone segment reaching the band about the apex where the bound does not hold,
/// or a bound that is not finite (not a number included).
///
/// PROVEN, per Bézier segment (a patch of degrees `(p, 0)`, as [`curve_lies_on`] checks it):
/// every Bernstein coefficient of `a`'s equation of degree `d` in the segment's homogeneous
/// coordinates is computed within `τ`, so `|W^d F(X)| ≤ c + τ` over the segment by the convex
/// hull property, `c` the largest computed coefficient's size, and `|F(X)| ≤ (c + τ) / W₀^d`
/// with `W₀ > 0` the least control weight. For a plane `F` is the signed distance times the
/// normal's length; for a cone the point of the surface at the same height and angle lies
/// `d = |F| / (ρ + ρ_P) ≤ |F| / ρ_P = e₁` away, `ρ_P` bounded below by [`radius_floor`] (`None`
/// near the apex), and since `ρ ≥ ρ_P - d ≥ ρ_P - e₁`, `d ≤ |F| / (2 ρ_P - e₁)` where that
/// denominator is positive. The decomposition's rounding is [`segment_distance_bound`]'s slack, a chain of
/// at most `p` convex combinations per point. Where the curve lies on `a` the bound is that
/// rounding ([`curve_distance_bound`]); where it lies off by `e`, about `e`.
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of the Bézier decomposition.
pub fn curve_off_bound(curve: &BSplineCurve, a: &Implicit) -> Result<Option<f64>> {
    let below = match *a {
        Implicit::Plane { .. } => 0.0,
        Implicit::Cone { axis, .. } => {
            let sq = |x: f64| Ivl::from(x) * Ivl::from(x);
            let delta = sq(axis.x) + sq(axis.y) + sq(axis.z) - Ivl::from(1.0);
            if !delta.is_finite() {
                return Ok(None);
            }
            (-delta.lo).max(0.0)
        }
        Implicit::Sphere { .. } | Implicit::Torus { .. } => return Ok(None),
    };
    let nurb = curve
        .nurb
        .as_ref()
        .ok_or_else(|| SolidError::surface(OP, SurfaceFailure::CurveWithoutNurb))?;
    let mut bound = 0.0_f64;
    for seg in nurb.decompose_bez()? {
        let p = seg.degree();
        let points: Vec<_> = seg.cpts().iter().collect();
        let r = bezier_residual(p, 0, points.iter().copied(), a);
        let w0 = r.least_weight;
        if !(w0 > 0.0 && w0.is_finite()) {
            return Ok(None);
        }
        let mut top = 0.0_f64;
        for c in &r.coefficients {
            // (not a number refuses: `max` would drop it)
            if !c.is_finite() {
                return Ok(None);
            }
            top = top.max(c.abs());
        }
        let power = match r.degree {
            1 => Ivl::from(w0),
            _ => Ivl::from(w0) * Ivl::from(w0),
        };
        // (as [`distance_bound`], the `γ` model leaves out underflow, inside the final growth
        // only with `τ ≥ MIN_POSITIVE / ε`)
        if !(power.lo >= f64::MIN_POSITIVE && r.tol >= f64::MIN_POSITIVE / f64::EPSILON) {
            return Ok(None);
        }
        let f = (Ivl::from(top) + Ivl::from(r.tol)) / power;
        let off = match *a {
            // the normal's length, a few roundings from its computed value
            Implicit::Plane { normal, .. } => {
                (f / Ivl::from(normal.length() * (1.0 - 4.0 * f64::EPSILON))).hi
            }
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            } => {
                let Some(floor) = radius_floor(
                    points.iter().copied(),
                    origin,
                    axis,
                    radius,
                    tan_angle,
                    below,
                ) else {
                    return Ok(None);
                };
                // `|F| / ρ_P` bounds the radial distance `d = |ρ - ρ_P|` by `e₁`; then
                // `ρ ≥ ρ_P - e₁`, so `ρ + ρ_P ≥ 2 ρ_P - e₁` and `d ≤ |F| / (2 ρ_P - e₁)`, about
                // half (not upstream: the first bound alone is twice the distance)
                let first = (f / Ivl::from(floor)).hi;
                let across = Ivl::from(2.0) * Ivl::from(floor) - Ivl::from(first);
                if across.lo > 0.0 {
                    (f / across).hi.min(first)
                } else {
                    first
                }
            }
            Implicit::Sphere { .. } | Implicit::Torus { .. } => return Ok(None),
        };
        let g = gamma(4 * p + 4);
        // (`absolute` is a largest coordinate: a Euclidean length is under twice it)
        let slack = 2.0 * g * r.absolute * (1.0 + r.wmax / w0) / w0;
        let seg_bound = off + slack;
        if !seg_bound.is_finite() {
            return Ok(None);
        }
        bound = bound.max(seg_bound);
    }
    let bound = bound * (1.0 + 8.0 * f64::EPSILON);
    Ok(bound.is_finite().then_some(bound))
}

/// [`distance_bound`]'s bound over one Bézier patch of degrees `(p, q)` with homogeneous
/// points `points` (row by row), `below` the most negative a cone's `δ` may be, on a cone
/// with `radial` the smaller of `√|F|` and `|F|` over [`radius_floor`] ([`curve_distance_bound`]);
/// `None` where it has none.
fn segment_distance_bound(
    p: usize,
    q: usize,
    points: &[&crate::nurbs::math::CPoint],
    a: &Implicit,
    below: f64,
    radial: bool,
) -> Option<f64> {
    let r = bezier_residual(p, q, points.iter().copied(), a);
    let w0 = r.least_weight;
    if !(r.within() && w0 > 0.0 && w0.is_finite()) {
        return None;
    }
    if let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = *a
    {
        if below > 0.0
            && !clear_of_apex(
                points.iter().copied(),
                origin,
                axis,
                radius,
                tan_angle,
                below,
            )
        {
            return None;
        }
    }
    // `τ`'s rounding model leaves out underflow: with `τ ≥ MIN_POSITIVE / ε` the
    // coefficients' underflow (`n · 2⁻¹⁰⁷⁴`) is a relative `n · 2⁻¹⁰⁴` of `τ`, inside
    // the final growth; a smaller residual scale, or a weight power that underflows
    // (homogeneous points of tiny weight), has no bound
    let power = match r.degree {
        1 => w0,
        _ => w0 * w0,
    };
    if !(r.tol >= f64::MIN_POSITIVE / f64::EPSILON && power >= f64::MIN_POSITIVE) {
        return None;
    }
    let exact = 2.0 * r.tol;
    let residual = exact / power;
    let off = match *a {
        // the normal's length, a few roundings from 1
        Implicit::Plane { normal, .. } => residual / (normal.length() * (1.0 - 4.0 * f64::EPSILON)),
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } if radial => {
            let floor = radius_floor(
                points.iter().copied(),
                origin,
                axis,
                radius,
                tan_angle,
                below,
            );
            // (`|F| / ρ_P` rounded up; `min` keeps `√|F|` where there is no floor)
            let over = floor.map_or(f64::INFINITY, |f| residual / f * (1.0 + 2.0 * f64::EPSILON));
            residual.sqrt().min(over)
        }
        _ => residual.sqrt(),
    };
    let g = gamma(4 * (p + q) + 4);
    // (`absolute` is a largest coordinate: a Euclidean length is under twice it)
    let slack = 2.0 * g * r.absolute * (1.0 + r.wmax / w0) / w0;
    // (`max` would drop a value that is not a number)
    let patch_bound = off + slack;
    patch_bound.is_finite().then_some(patch_bound)
}

/// Not upstream (tangency-labs/solidcraft#18166): a certified bound on how far every point
/// of the surface `form` lies from the plane or cone (a cylinder included) `a`, whether or
/// not it lies on it; `None` for a sphere or torus, a weight that is not positive, a cone
/// patch reaching the band about the apex where the bound does not hold, or a bound that is
/// not finite (not a number included).
///
/// PROVEN, per Bézier patch (as [`distance_bound`], whose terms these are): every Bernstein
/// coefficient of `a`'s equation of degree `d` in the patch's homogeneous coordinates is
/// computed within `τ` ([`lies_on`]'s rounding), so the exact one is within `τ` of the
/// computed, and by the convex hull property of the Bernstein basis
/// `|W^d F(X)| ≤ c + τ` over the whole patch, `c` the largest computed coefficient's size.
/// The weight is at least the least control weight `W₀ > 0` (a convex combination of
/// them), so `|F(X)| ≤ (c + τ) / W₀^d`. For a plane `F` is the signed distance times the
/// normal's length. For a cone, with `s` the height along the unit axis, `ρ` the distance
/// from it and `R = r + t |a| s` (`|a|² = 1 + δ`, `δ` enclosed from the stored axis),
/// `F = ρ² − ρ_P²` with `ρ_P = √(R² + δ s²)` the surface's radius at that height, and the
/// point of the surface at the same height and angle lies `|ρ − ρ_P| = |F| / (ρ + ρ_P) ≤
/// |F| / ρ_P` away. `ρ_P` is bounded below over the patch's heights by [`radius_floor`]
/// (`None` near the apex, where it is not).
///
/// PROVEN, the rounding of the extraction and decomposition (`γ_n = n u / (1 − n u)`,
/// `u = ε / 2` the unit roundoff, [`gamma`]): the patches are made from the net of
/// `source` (the surface `form` was cut from, or `form` itself) by knot insertions, each a
/// level of
/// [`CPoint::combine2`](crate::nurbs::math::CPoint::combine2) `α a + (1 − α) b` per
/// homogeneous coordinate, `0 ≤ α ≤ 1`:
/// - the ratio `α` takes 3 roundings, two subtractions and a division, so
///   `α̂ = α (1 + θ₃)`: `alf = (ul − left) / (knot − left)` in
///   [`extract_patch`](crate::nurbs::srf_tool::p1::extract_patch), and
///   `x = num / (u[isu + i] − u[isu])` with `num = u[ieu] − u[isu]` in
///   [`decompose_to_bez`];
/// - its complement `1 − α̂` takes 1 (`oma = 1.0 − alf`, `1.0 − x`);
/// - `combine2` takes 3, two products and a sum;
/// - so, against `α a + (1 − α) b` of the computed `a` and `b`, the `a` term carries
///   `α (1 + θ₅)` (ratio, product, sum) and the `b` term
///   `(1 − α) (1 + θ₃) − α θ₃ (1 + θ₃)` (complement, product, sum, and the ratio's error
///   through the complement); with `|a|, |b| ≤ M̂`, the largest computed size, the level's
///   new error is at most `(α (γ₅ + γ₃ + γ₃²) + (1 − α) γ₃) M̂ ≤ γ₈ M̂`
///   (`γ_j + γ_k + γ_j γ_k ≤ γ_{j+k}`), and the earlier errors pass through with the
///   exact factors `α` and `1 − α`, so a level's error is at most the larger of its two
///   inputs' plus `γ₈ M̂`.
///
/// `M` is the size of the original net: every intermediate point is within its error of a
/// convex combination of its control points, so each homogeneous coordinate is within
/// `max |H|∞` and each weight within `W_max` up to that error. After a chain of `L` levels
/// the error is at most `L γ₈ M̂ ≤ γ_{8L} M̂`, and with `M̂ ≤ M + γ_{8L} M̂` at most
/// `γ_{8L} / (1 − γ_{8L}) M ≤ γ_{8L+1} M` (as `8L (8L + 1) u ≤ 1`).
///
/// `L`, the longest chain of levels behind one point of a patch, is at most
/// `L_u + L_v` with `L_u = 2p + p (p − 1) / 2` and `L_v` alike in `q`
/// (`insertion_levels`), counted from the loops that run (`nurbs/srf_tool/p1.rs`):
/// - the extraction in u ([`extract_patch`](crate::nurbs::srf_tool::p1::extract_patch),
///   per column): the left knot's round `i` (`1..=p − mul`) sets `aw[j]` from `aw[j]` and
///   `aw[j + 1]` of round `i − 1`, one level per round, so at most `p − mul`; the right
///   knot's round `i` (`1..=p − mur`) sets `aw[k]` from `aw[k]` and `aw[k − 1]`, which may
///   be left-inserted points, so at most `(p − mul) + (p − mur) ≤ 2p`; then in v, per
///   row of those points, `(q − mvl) + (q − mvr)` more;
/// - the decomposition in u ([`decompose_to_bez`], per column): at a knot of multiplicity
///   `μ < p` it runs `r = p − μ` rounds; round `i` sets `bw[j]` for `j = p` down to `μ + i`
///   from `bw[j]` and `bw[j − 1]`, and saves `bw[p]` as the next strip's point `r − i`
///   (`nbw[save]`), whose points `r..=p` come fresh from the net. So a chain runs on
///   through the saves of earlier knots: at the start of every strip the point at
///   position `x` is at most `B(x) = (p − x) (p − x − 1) / 2` levels past the net it is
///   decomposed from. Fresh points are 0; a saved point `r − i` is `bw[p]` after `i`
///   rounds, at most `i + B(p − i) = i (i + 1) / 2 ≤ B(r − i) = (μ + i) (μ + i − 1) / 2`
///   (`μ ≥ 1`, `B` falls with `x`). The strip's point `j`, set in `n` rounds
///   (`j − n ≥ μ`, so `k = p − (j − n) ≤ p − 1` and `n ≤ k`), is at most
///   `n + B(j − n) ≤ k (k + 1) / 2 ≤ p (p − 1) / 2`, and an untouched one at most
///   `B(0) = p (p − 1) / 2`. Simple knots reach it: the chain runs back through the saves
///   of `p − 1` earlier knots, `Σ_{i=1}^{p−1} i`;
/// - the decomposition in v, per row of each strip, the same on the strip's points:
///   `q (q − 1) / 2` more.
///
/// `γ_{8L+16}` covers `γ_{8L+1}` and `8` more roundings for the coefficients' scale. The
/// test `the_rounding_count_covers_the_insertion_chains` runs the loops above on tracked
/// points for degrees 1 to 10 (bit-equal to the real extraction and decomposition) and
/// checks the count against the deepest chain they make. In the coordinates moved to the equation's origin
/// `O` the error is at most `γ A` with `A = max |H|∞ + |O|∞ W_max`, and in the weight at
/// most `γ W_max`, so at a point with weight `W ≥ W₀`, `X − O = (H − O W) / W` moves by at
/// most `γ A / W₀ + A (1 + γ) γ W_max / (W₀ (W₀ − γ W_max))`, twice that as a Euclidean
/// length (`√3 < 2`); `None` where `W₀ ≤ γ W_max`. The net's size is the larger of
/// `source`'s and `form`'s and the patch's own (so `form` alone, as `source`, is sound when
/// it was not cut from another net). The margin against the uses is wide: the slack is a
/// relative `2 γ_{160} ≈ 3.6e-14` for a bicubic patch (`L = 18`), against bounds compared with
/// tolerances of `1e-6` and more. A patch whose rounding `τ` is below `MIN_POSITIVE / ε`
/// (where the coefficients' underflow is not inside the `γ` model, as [`distance_bound`])
/// has no bound. The whole is the largest over the patches, grown by a few roundings.
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of the Bézier decomposition.
pub fn off_surface_bound(
    form: &BSplineSurface,
    a: &Implicit,
    source: &BSplineSurface,
) -> Result<Option<f64>> {
    let below = match *a {
        Implicit::Plane { .. } => 0.0,
        Implicit::Cone { axis, .. } => {
            let sq = |x: f64| Ivl::from(x) * Ivl::from(x);
            let delta = sq(axis.x) + sq(axis.y) + sq(axis.z) - Ivl::from(1.0);
            if !delta.is_finite() {
                return Ok(None);
            }
            (-delta.lo).max(0.0)
        }
        Implicit::Sphere { .. } | Implicit::Torus { .. } => return Ok(None),
    };
    let nurb = form.gw_nurb().ok_or_else(|| {
        Failure::new(OP, SurfaceFailure::NoNurb)
            .with_status(SM_ERR)
            .into_error()
    })?;
    let origin = match *a {
        Implicit::Plane { origin, .. } | Implicit::Cone { origin, .. } => origin,
        Implicit::Sphere { centre, .. } | Implicit::Torus { centre, .. } => centre,
    };
    let Some(net) = source.gw_nurb() else {
        return Ok(None);
    };
    let (Some(from), Some(own)) = (net_size(net, origin), net_size(nurb, origin)) else {
        return Ok(None);
    };
    let (net_absolute, net_wmax) = (from.0.max(own.0), from.1.max(own.1));
    let mut bound = 0.0_f64;
    for row in decompose_to_bez(nurb)? {
        for patch in row {
            let (p, q) = patch.degrees();
            let r = bezier_residual(p, q, patch.rows().flatten(), a);
            let w0 = r.least_weight;
            if !(w0 > 0.0 && w0.is_finite()) {
                return Ok(None);
            }
            let mut top = 0.0_f64;
            for c in &r.coefficients {
                // (not a number refuses: `max` would drop it)
                if !c.is_finite() {
                    return Ok(None);
                }
                top = top.max(c.abs());
            }
            let power = match r.degree {
                1 => Ivl::from(w0),
                _ => Ivl::from(w0) * Ivl::from(w0),
            };
            // (not a number refuses; as [`distance_bound`], the `γ` model leaves out
            // underflow, inside the final growth only with `τ ≥ MIN_POSITIVE / ε`)
            let normal = power.lo >= f64::MIN_POSITIVE && r.tol >= f64::MIN_POSITIVE / f64::EPSILON;
            if !normal {
                return Ok(None);
            }
            let f = (Ivl::from(top) + Ivl::from(r.tol)) / power;
            let off = match *a {
                // the normal's length, a few roundings from its computed value
                Implicit::Plane { normal, .. } => {
                    (f / Ivl::from(normal.length() * (1.0 - 4.0 * f64::EPSILON))).hi
                }
                Implicit::Cone {
                    origin,
                    axis,
                    radius,
                    tan_angle,
                } => {
                    let Some(floor) = radius_floor(
                        patch.rows().flatten(),
                        origin,
                        axis,
                        radius,
                        tan_angle,
                        below,
                    ) else {
                        return Ok(None);
                    };
                    (f / Ivl::from(floor)).hi
                }
                Implicit::Sphere { .. } | Implicit::Torus { .. } => return Ok(None),
            };
            let g = gamma(rounding_index(p, q));
            let absolute = net_absolute.max(r.absolute);
            let wmax = net_wmax.max(r.wmax);
            // (the true weight is at least `W₀ − γ W_max`)
            let low = w0 - g * wmax;
            if !(low > 0.0 && low.is_finite()) {
                return Ok(None);
            }
            // (`absolute` is a largest coordinate: a Euclidean length is under twice it)
            let slack = 2.0 * g * absolute * (1.0 / w0 + (1.0 + g) * wmax / (w0 * low));
            let patch_bound = off + slack;
            if !patch_bound.is_finite() {
                return Ok(None);
            }
            bound = bound.max(patch_bound);
        }
    }
    let bound = bound * (1.0 + 8.0 * f64::EPSILON);
    Ok(bound.is_finite().then_some(bound))
}

/// A complete surface of revolution as the certified line pass's side test reads it
/// (`surface::surface::certified_line`, module docs "Typing"): its side function `f` is
/// defined from the placement's stored axes `x`, `y`, `z` and origin `O` as they are, with
/// `w = X − O`, `ρ = √((x · w)² + (y · w)²)` and `h = z · w`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Revolution {
    /// `f = |w| − radius`, from `F = |w|² − radius²` (the stored axes are not read).
    Sphere {
        /// The centre `O`.
        centre: Vec3,
        /// The radius, positive.
        radius: f64,
    },
    /// `f = (ρ − R) / √(1 + slope²)` with `R = radius + slope h`, from
    /// `F = ρ² − R² = (ρ − R)(ρ + R)` (a cylinder for `slope = 0`).
    Cone {
        /// `O`.
        origin: Vec3,
        /// The stored axes `x`, `y`, `z`.
        frame: [Vec3; 3],
        /// The radius at `h = 0`.
        radius: f64,
        /// The radius's change per unit `h`.
        slope: f64,
    },
    /// `f = d − minor` with `d = √((ρ − major)² + h²)`, a ring torus (`major > minor > 0`),
    /// from `F = (ρ² + h² + major² − minor²)² − 4 major² ρ²
    /// = (d − minor)(d + minor)((ρ + major)² + h² − minor²)`.
    Torus {
        /// `O`.
        origin: Vec3,
        /// The stored axes `x`, `y`, `z`.
        frame: [Vec3; 3],
        /// The major radius.
        major: f64,
        /// The minor radius.
        minor: f64,
    },
}

/// What [`side_bounds`] proves of one Bézier patch of a net.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SideBound {
    /// The patch's parameter rectangle, `[[u0, u1], [v0, v1]]`.
    pub span: [[f64; 2]; 2],
    /// A certified bound on `|F|` ([`Revolution`]) at every point of the net over the
    /// patch; `None` where none is shown (a weight not proved positive, a bound that is not
    /// finite).
    pub residual: Option<f64>,
}

/// A polynomial in Bernstein form over a patch with interval coefficients, degrees
/// `(p, q)`, `c[i (q + 1) + j]`: each coefficient encloses the exact one of every
/// polynomial whose inputs lie in the inputs' intervals.
#[derive(Debug, Clone, PartialEq)]
struct IPoly {
    p: usize,
    q: usize,
    c: Vec<Ivl>,
}

/// `C(n, k)` exactly, as a double (exact for every `n` the degrees here reach: the
/// products are integers below `2⁵³`); `None` past that.
fn exact_binom(n: usize, k: usize) -> Option<f64> {
    let mut r: u64 = 1;
    for i in 0..k {
        // (r C(n, i) times (n − i) is divisible by i + 1)
        let n_i = u64::try_from(n.checked_sub(i)?).ok()?;
        let d = u64::try_from(i + 1).ok()?;
        r = r.checked_mul(n_i)?.checked_div(d)?;
    }
    #[allow(clippy::cast_precision_loss)]
    let f = r as f64;
    (r < (1_u64 << 53)).then_some(f)
}

impl IPoly {
    fn at(&self, i: usize, j: usize) -> Ivl {
        self.c
            .get(i * (self.q + 1) + j)
            .copied()
            .unwrap_or_else(Ivl::whole)
    }

    /// The product, of degrees `(p + p', q + q')`; `None` past the exact binomials.
    fn mul(&self, o: &Self) -> Option<Self> {
        let (p, q) = (self.p + o.p, self.q + o.q);
        let mut c = vec![Ivl::from(0.0); (p + 1) * (q + 1)];
        for i in 0..=self.p {
            for j in 0..=self.q {
                for k in 0..=o.p {
                    for l in 0..=o.q {
                        let num = Ivl::from(exact_binom(self.p, i)?)
                            * Ivl::from(exact_binom(o.p, k)?)
                            * Ivl::from(exact_binom(self.q, j)?)
                            * Ivl::from(exact_binom(o.q, l)?);
                        let den =
                            Ivl::from(exact_binom(p, i + k)?) * Ivl::from(exact_binom(q, j + l)?);
                        let slot = c.get_mut((i + k) * (q + 1) + j + l)?;
                        *slot = *slot + num / den * self.at(i, j) * o.at(k, l);
                    }
                }
            }
        }
        Some(Self { p, q, c })
    }

    /// `a self + b o`, of the same degrees.
    fn combine(&self, a: Ivl, o: &Self, b: Ivl) -> Self {
        Self {
            p: self.p,
            q: self.q,
            c: self
                .c
                .iter()
                .zip(&o.c)
                .map(|(&x, &y)| a * x + b * y)
                .collect(),
        }
    }

    /// The largest magnitude of a coefficient, rounded up (not a number: the whole line's).
    fn mag(&self) -> f64 {
        self.c.iter().fold(0.0_f64, |m, x| {
            if x.is_finite() {
                m.max(x.mag())
            } else {
                f64::INFINITY
            }
        })
    }
}

/// Whether the whole native spline clears the cylinder's closed band of radius `reach`.
/// A witness is a sign, not a sample: on each Bézier segment every coefficient of
/// `rho² - (radius + reach)² W²` is positive, or every coefficient of
/// `rho² - (radius - reach)² W²` is negative. Positive weights and the Bernstein
/// convex-hull property then prove every point outside the band. The cylinder axis
/// is normalized in interval arithmetic; the decomposition's points are enclosed with
/// [`rounding_index`]'s knot-insertion bound, as in [`side_bounds`].
///
/// No proof (including an unsupported degree or a nonpositive weight) keeps the contact.
/// The whole natural interval is tested, so a proof also holds on every trim of it.
///
/// # Errors
/// Cancellation. A failed decomposition supplies no proof.
pub(crate) fn curve_clears_cylinder(
    k: &Kernel,
    curve: &BSplineCurve,
    placement: &Axis2Placement,
    radius: f64,
    reach: f64,
) -> Result<bool> {
    use crate::geom::interval_vector::{cross, unit};

    if !(radius.is_finite()
        && radius > 0.0
        && reach.is_finite()
        && reach >= 0.0
        && axes_are_orthonormal(placement.x_axis(), placement.y_axis()))
    {
        return Ok(false);
    }
    let xyz = |v: Vec3| [v.x, v.y, v.z].map(Ivl::from);
    let Some(axis) = unit(cross(xyz(placement.x_axis()), xyz(placement.y_axis()))) else {
        return Ok(false);
    };
    let Some(nurb) = curve.nurb.as_ref() else {
        return Ok(false);
    };
    if nurb.degree() > MAX_DEGREE || nurb.cpts().is_empty() {
        return Ok(false);
    }
    let origin = placement.origin();
    let mut absolute = 0.0_f64;
    let mut wmax = 0.0_f64;
    for c in nurb.cpts() {
        k.check_cancelled(OP)?;
        let w = if c.w == NOW { 1.0 } else { c.w };
        let size = Ivl::from(c.x.abs().max(c.y.abs()).max(c.z.abs()))
            + Ivl::from(origin.max_dimension()) * Ivl::from(w.abs());
        if !size.is_finite() || !w.is_finite() || w <= 0.0 {
            return Ok(false);
        }
        absolute = absolute.max(size.hi);
        wmax = wmax.max(w);
    }
    let g = gamma(rounding_index(nurb.degree(), 0));
    // The decomposition's computed controls can exceed the original controls by
    // their own rounding. Include that feedback in the size, as `side_bounds` does.
    absolute = (Ivl::from(absolute) * (Ivl::from(1.0) + Ivl::from(g))).hi;
    wmax = (Ivl::from(wmax) * (Ivl::from(1.0) + Ivl::from(g))).hi;
    let spread = (Ivl::from(g) * Ivl::from(absolute)).hi;
    let wspread = (Ivl::from(g) * Ivl::from(wmax)).hi;
    if !(spread.is_finite() && wspread.is_finite()) {
        return Ok(false);
    }
    let outer = Ivl::from(radius) + Ivl::from(reach);
    let inner = Ivl::from(radius) - Ivl::from(reach);
    let one = Ivl::from(1.0);
    let segments = match nurb.decompose_bez_with_poll(|| k.check_cancelled(OP)) {
        Ok(segments) => segments,
        Err(error) if error.is_cancelled() => return Err(error),
        Err(_) => return Ok(false),
    };
    for segment in segments {
        k.check_cancelled(OP)?;
        let mut coords = [Vec::new(), Vec::new(), Vec::new()];
        let mut weights = Vec::new();
        for c in segment.cpts() {
            let w = if c.w == NOW { 1.0 } else { c.w };
            let weight = Ivl::from(w) + Ivl::new(-wspread, wspread);
            if !weight.is_finite() || weight.lo <= 0.0 {
                return Ok(false);
            }
            for ((slot, coordinate), o) in coords.iter_mut().zip([c.x, c.y, c.z]).zip(xyz(origin)) {
                slot.push(Ivl::from(coordinate) - o * Ivl::from(w) + Ivl::new(-spread, spread));
            }
            weights.push(weight);
        }
        let poly = |c| IPoly {
            p: segment.degree(),
            q: 0,
            c,
        };
        let [x, y, z] = coords.map(poly);
        let w = poly(weights);
        let [nx, ny, nz] = axis;
        let along = x.combine(nx, &y, ny).combine(one, &z, nz);
        let zero = Ivl::from(0.0);
        let radial = [
            x.combine(one, &along, zero - nx),
            y.combine(one, &along, zero - ny),
            z.combine(one, &along, zero - nz),
        ];
        let [Some(xx), Some(yy), Some(zz)] = radial.each_ref().map(|p| p.mul(p)) else {
            return Ok(false);
        };
        let Some(ww) = w.mul(&w) else {
            return Ok(false);
        };
        let rho2 = xx.combine(one, &yy, one).combine(one, &zz, one);
        let outside = rho2.combine(one, &ww, zero - outer * outer);
        let inside = rho2.combine(one, &ww, zero - inner * inner);
        let positive = outside.c.iter().all(|v| v.is_finite() && v.lo > 0.0);
        let negative = inner.lo > 0.0 && inside.c.iter().all(|v| v.is_finite() && v.hi < 0.0);
        if !positive && !negative {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream (#20499): for each Bézier patch of the net `net`, a certified bound on the
/// implicit polynomial `F` of `rev` ([`Revolution`]) over the net's points there, which the
/// certified line pass's side test divides by `F`'s other factor to bound its side function
/// (`surface::surface::certified_line`, module docs "Typing"), in place of a check at
/// sample points.
///
/// PROVEN, per patch. The patches are made from the net by knot insertions, so each
/// computed homogeneous point, moved to `O`, is within `γ A` of the exact one in every
/// coordinate and its weight within `γ W_max` (`γ = γ_(8L+16)`, `A = max |H|∞ + |O|∞ W_max`
/// of the net and the patch: [`off_surface_bound`]'s derivation, §4.4). Each point is
/// enclosed in intervals that widen it by those, moved to `O` and, for the cone and the
/// torus, into the frame (`q = M (H − O W)`, `M` the rows `x`, `y`, `z`) in rounded interval
/// arithmetic; the exact patch's points then lie in the boxes. `W^d F` (`d` = 2 for the
/// sphere and the cone, 4 for the torus) is composed from them in Bernstein form with
/// interval coefficients (each product's binomial weights exact integers), so each encloses
/// the exact patch's coefficient, and by the convex hull property of the Bernstein basis
/// `|W^d F| ≤ c` over the patch, `c` the largest coefficient magnitude. The exact weight is a
/// convex combination of the exact control weights, so at least their least lower end
/// `W₀ > 0`: `|F| ≤ c / W₀^d`. Nothing is sampled.
///
/// A decomposition that fails gives no patch with a bound (an empty list, as a net that is
/// not finite does), and so does a net of more than [`MAX_SIDE_POINTS`] control points,
/// one whose decomposition would make more, or one whose knot vectors are not as long as its
/// points and degrees ask ([`side_points`]): the reading of the net and its decomposition
/// poll nothing, so their work is bounded before it starts. The token `cancel` is polled before
/// each patch's residual, so a stop asked for while the patches are composed ends the work
/// at the next patch.
///
/// # Errors
///
/// A cancel ([`SolidError::Cancelled`], or [`SolidError::OutOfFuel`] for a fuel budget),
/// never a missing bound.
pub(crate) fn side_bounds(
    net: &crate::nurbs::srf_basic::Surface,
    rev: &Revolution,
    cancel: Option<&CancelToken>,
) -> Result<Vec<SideBound>> {
    let (origin, frame) = match *rev {
        Revolution::Sphere { centre, .. } => (centre, None),
        Revolution::Cone { origin, frame, .. } | Revolution::Torus { origin, frame, .. } => {
            (origin, Some(frame))
        }
    };
    // (the work of reading the net and decomposing it bounded before it starts: past it, no
    // patch has a bound)
    if side_points(net).is_none_or(|n| n > MAX_SIDE_POINTS) {
        return Ok(Vec::new());
    }
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    let frame_ok = frame.is_none_or(|f| f.iter().all(|&a| finite(a)));
    let Some(net_size) = net_size(net, origin).filter(|_| finite(origin) && frame_ok) else {
        // (no patch with a bound: a component reads none as no bound)
        return Ok(Vec::new());
    };
    let Ok(rows) = decompose_to_bez(net) else {
        // (no patch with a bound: a component reads none as no bound)
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for row in rows {
        for patch in row {
            if let Some(token) = cancel {
                token.check(SIDE_BOUNDS_OP)?;
            }
            let (p, q) = patch.degrees();
            let span = |knots: &[f64], d: usize| match (knots.get(d), knots.get(d + 1)) {
                (Some(&a), Some(&b)) => Some([a, b]),
                _ => None,
            };
            let (Some(su), Some(sv)) = (span(patch.u_knots(), p), span(patch.v_knots(), q)) else {
                // (a patch left out would leave its points unbounded: no patch has a bound)
                return Ok(Vec::new());
            };
            let residual = patch_residual(&patch, rev, (origin, frame), net_size);
            out.push(SideBound {
                span: [su, sv],
                residual,
            });
        }
    }
    Ok(out)
}

/// The operation a cancel in [`side_bounds`] names.
const SIDE_BOUNDS_OP: &str = "surface::implicit::side_bounds";

/// The most control points [`side_bounds`] reads in a net, and the most its Bézier
/// decomposition makes (the patches' together): 65,536 each, of degrees at most
/// [`MAX_DEGREE`]. Neither the reading nor the decomposition polls. The reading visits each
/// point once; the decomposition's knot insertions take at most `p² (n + 1)(m + 1)` point
/// updates for its u strips and `q²` for each point it makes, so with both counts and both
/// degrees bounded its work is bounded before it starts. A net past either count, or of a
/// higher degree, has no bound (its side tests are undecided). The nets that reach it (a
/// sphere's, a cone's or a ring torus's NURB, of degree 2 at most) are of a few spans each
/// way: a full torus, 4 × 4 patches of 9 points, makes 144.
pub(crate) const MAX_SIDE_POINTS: usize = 1 << 16;

/// The larger of the control points of `net` and those its Bézier decomposition makes
/// ([`bezier_points`]); `None` when either does not fit in a `usize`, a degree is above
/// [`MAX_DEGREE`], or a knot vector is not as long as its control points and degree ask
/// (`n + p + 2` in u, `m + q + 2` in v). The control points are counted first, from the
/// net's sizes: past [`MAX_SIDE_POINTS`] no knot is read. Below it, each knot vector so
/// checked is at most [`MAX_SIDE_POINTS`]` + MAX_DEGREE + 1` long, which bounds the scan
/// of the spans.
fn side_points(net: &crate::nurbs::srf_basic::Surface) -> Option<usize> {
    side_points_reading(net, &mut 0)
}

/// [`side_points`], adding to `reads` the knots it reads.
fn side_points_reading(net: &crate::nurbs::srf_basic::Surface, reads: &mut usize) -> Option<usize> {
    let (p, q) = net.degrees();
    if p > MAX_DEGREE || q > MAX_DEGREE {
        return None;
    }
    let (rows, cols) = (net.n().checked_add(1)?, net.m().checked_add(1)?);
    let held = rows.checked_mul(cols)?;
    if held > MAX_SIDE_POINTS {
        // (past the limit already: no knot is read)
        return Some(held);
    }
    let long_as_asked = |knots: &[f64], points: usize, d: usize| {
        points
            .checked_add(d)?
            .checked_add(1)
            .map(|len| knots.len() == len)
    };
    if long_as_asked(net.u_knots(), rows, p) != Some(true)
        || long_as_asked(net.v_knots(), cols, q) != Some(true)
    {
        return None;
    }
    Some(held.max(bezier_points(net, reads)?))
}

/// The control points the Bézier decomposition of `net` makes: its knot spans of positive
/// length in u times those in v (counted as the decomposition counts them), times
/// `(p + 1)(q + 1)`; `None` when that does not fit in a `usize` or the knots are too few.
/// The knots it reads are added to `reads`.
fn bezier_points(net: &crate::nurbs::srf_basic::Surface, reads: &mut usize) -> Option<usize> {
    let (p, q) = net.degrees();
    let mut spans = |knots: &[f64], d: usize| {
        let end = knots.len().checked_sub(1)?.checked_sub(d)?;
        knots.get(d..=end).map(|w| {
            *reads = reads.saturating_add(w.len());
            w.windows(2)
                .filter(|pair| matches!(pair, [a, b] if a != b))
                .count()
        })
    };
    let su = spans(net.u_knots(), p)?;
    let sv = spans(net.v_knots(), q)?;
    su.checked_mul(sv)?
        .checked_mul(p.checked_add(1)?.checked_mul(q.checked_add(1)?)?)
}

/// [`side_bounds`] on one Bézier patch: `None` where it shows none.
fn patch_residual(
    patch: &crate::nurbs::srf_basic::Surface,
    rev: &Revolution,
    (origin, frame): (Vec3, Option<[Vec3; 3]>),
    (net_absolute, net_wmax): (f64, f64),
) -> Option<f64> {
    let (p, q) = patch.degrees();
    let own = net_size(patch, origin)?;
    let g = gamma(rounding_index(p, q));
    let absolute = net_absolute.max(own.0);
    let wmax = net_wmax.max(own.1);
    let (spread, wspread) = (
        Ivl::new(-g * absolute, g * absolute),
        Ivl::new(-g * wmax, g * wmax),
    );
    if !(spread.is_finite() && wspread.is_finite()) {
        return None;
    }
    let o = [origin.x, origin.y, origin.z].map(Ivl::from);
    // the exact patch's points, enclosed: moved to `O` (and into the frame), and weights
    let mut coords: [Vec<Ivl>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut weights: Vec<Ivl> = Vec::new();
    for c in patch.rows().flatten() {
        let wi = if c.w == NOW { 1.0 } else { c.w };
        let cz = if c.z == NOZ { 0.0 } else { c.z };
        let w = Ivl::from(wi) + wspread;
        let [o0, o1, o2] = o;
        let moved = [
            Ivl::from(c.x) - o0 * Ivl::from(wi) + spread,
            Ivl::from(c.y) - o1 * Ivl::from(wi) + spread,
            Ivl::from(cz) - o2 * Ivl::from(wi) + spread,
        ];
        let x = match frame {
            None => moved,
            Some(rows) => rows.map(|a| {
                let [m0, m1, m2] = moved;
                Ivl::from(a.x) * m0 + Ivl::from(a.y) * m1 + Ivl::from(a.z) * m2
            }),
        };
        for (slot, xi) in coords.iter_mut().zip(x) {
            slot.push(xi);
        }
        weights.push(w);
    }
    let w0 = weights.iter().fold(f64::INFINITY, |m, w| m.min(w.lo));
    if !(w0 > 0.0 && w0.is_finite()) {
        return None;
    }
    let poly = |c: Vec<Ivl>| IPoly { p, q, c };
    let [x0, x1, x2] = coords;
    let (a, b, h, w) = (poly(x0), poly(x1), poly(x2), poly(weights));
    let one = Ivl::from(1.0);
    let sq = |x: &IPoly| x.mul(x);
    let (f, degree) = match *rev {
        Revolution::Sphere { radius, .. } => {
            let r2 = Ivl::from(radius) * Ivl::from(radius);
            let n2 = sq(&a)?
                .combine(one, &sq(&b)?, one)
                .combine(one, &sq(&h)?, one);
            (n2.combine(one, &sq(&w)?, Ivl::from(0.0) - r2), 2)
        }
        Revolution::Cone { radius, slope, .. } => {
            let r = w.combine(Ivl::from(radius), &h, Ivl::from(slope));
            let rho2 = sq(&a)?.combine(one, &sq(&b)?, one);
            (rho2.combine(one, &sq(&r)?, Ivl::from(-1.0)), 2)
        }
        Revolution::Torus { major, minor, .. } => {
            let (big, small) = (Ivl::from(major), Ivl::from(minor));
            let rho2 = sq(&a)?.combine(one, &sq(&b)?, one);
            let w2 = sq(&w)?;
            let n2 = rho2.combine(one, &sq(&h)?, one);
            let gw = n2.combine(one, &w2, big * big - small * small);
            let four = Ivl::from(4.0) * big * big;
            (
                sq(&gw)?.combine(one, &rho2.mul(&w2)?, Ivl::from(0.0) - four),
                4,
            )
        }
    };
    let top = f.mag();
    let w0i = Ivl::new(w0, w0);
    let power = if degree == 2 {
        w0i * w0i
    } else {
        let w2 = w0i * w0i;
        w2 * w2
    };
    if power.lo.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return None;
    }
    let bound = (Ivl::from(top) / Ivl::new(power.lo, power.lo)).hi;
    bound.is_finite().then_some(bound)
}

/// The longest chain of knot-insertion levels behind a point of [`off_surface_bound`]'s
/// Bézier patches of degrees `(p, q)`, `L_u + L_v` with `L_u = 2p + p (p − 1) / 2` (the
/// extraction's two ends and the decomposition's saved points; derived there) and `L_v`
/// alike in `q`. Saturates (a degree that large has no net to decompose).
fn insertion_levels(p: usize, q: usize) -> usize {
    let per = |d: usize| {
        d.saturating_mul(2)
            .saturating_add(d.saturating_mul(d.saturating_sub(1)) / 2)
    };
    per(p).saturating_add(per(q))
}

/// The `n` of [`off_surface_bound`]'s `γ_n`: `8 L + 16`, `L` the [`insertion_levels`]
/// (eight roundings a level, one for the size's feedback, eight for the coefficients'
/// scale, the rest spare).
#[must_use]
pub fn rounding_index(p: usize, q: usize) -> usize {
    insertion_levels(p, q).saturating_mul(8).saturating_add(16)
}

/// The size of the control net `net` for [`off_surface_bound`]'s rounding, moved to the
/// origin `origin`: `(max |H|∞ + |O|∞ W_max, W_max)` over its homogeneous points `H`
/// (stored weighted when rational) and weights `W` (1 when not rational); `None` when a
/// value is not finite.
#[must_use]
pub fn net_size(net: &crate::nurbs::srf_basic::Surface, origin: Vec3) -> Option<(f64, f64)> {
    let mut hmax = 0.0_f64;
    let mut wmax = 0.0_f64;
    for c in net.rows().flatten() {
        let wi = if c.w == NOW { 1.0 } else { c.w };
        let z = if c.z == NOZ { 0.0 } else { c.z };
        // (each coordinate checked: `max` would drop a value that is not a number)
        if !(c.x.is_finite() && c.y.is_finite() && z.is_finite() && wi.is_finite()) {
            return None;
        }
        let hm = c.x.abs().max(c.y.abs()).max(z.abs());
        hmax = hmax.max(hm);
        wmax = wmax.max(wi.abs());
    }
    let om = origin.x.abs().max(origin.y.abs()).max(origin.z.abs());
    let absolute = (hmax + om * wmax) * (1.0 + 2.0 * f64::EPSILON);
    absolute.is_finite().then_some((absolute, wmax))
}

/// A lower bound of the cone's radius `ρ_P = √(R² + δ s²)` over the heights `s` of the
/// Bézier patch with homogeneous points `points` ([`off_surface_bound`]), `δ ≥ −below`:
/// `ρ_P ≥ √(R_min² − below s_max²)`, `R_min` the least `|R|` over the heights (`R` linear
/// in `s`, of one sign over them, so reached at an end) and `s_max` the largest `|s|`. The
/// heights lie between the Euclidean points' (the patch is in their convex hull, `s`
/// linear), widened by their rounding as [`clear_of_apex`]'s ([`radius_at_height_ends`]).
/// `None` where `R` changes sign over them, the floor is not positive, or a value is not a
/// number.
fn radius_floor<'a>(
    points: impl Iterator<Item = &'a crate::nurbs::math::CPoint>,
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    tan_angle: f64,
    below: f64,
) -> Option<f64> {
    let (r_lo, r_hi, s_max) = radius_at_height_ends(points, origin, axis, radius, tan_angle, 0.0)?;
    let r_min = if r_lo.lo > 0.0 && r_hi.lo > 0.0 {
        r_lo.lo.min(r_hi.lo)
    } else if r_lo.hi < 0.0 && r_hi.hi < 0.0 {
        (-r_lo.hi).min(-r_hi.hi)
    } else {
        return None;
    };
    let floor2 = Ivl::from(r_min) * Ivl::from(r_min)
        - Ivl::from(below) * Ivl::from(s_max) * Ivl::from(s_max);
    let floor = floor2.sqrt().lo;
    (floor > 0.0 && floor.is_finite()).then_some(floor)
}

/// The cone's `R = r + t |a| s` enclosed at the least and at the largest height `s` along
/// its unit axis of the homogeneous points `points`, and the largest `|s|` there: the
/// heights of their Euclidean points, widened by their rounding as [`clear_of_apex`]'s and
/// by `moved`, how far each point may lie from the one it stands for. `None` where a weight
/// is not positive or a value is not a number.
fn radius_at_height_ends<'a>(
    points: impl Iterator<Item = &'a crate::nurbs::math::CPoint>,
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    tan_angle: f64,
    moved: f64,
) -> Option<(Ivl, Ivl, f64)> {
    let length = axis.length();
    if !(length > 0.0 && length.is_finite()) {
        return None;
    }
    let unit = axis * (1.0 / length);
    let (mut lo, mut hi, mut size) = (f64::INFINITY, f64::NEG_INFINITY, 0.0_f64);
    for c in points {
        let w = if c.w == NOW { 1.0 } else { c.w };
        // (not a number is not positive)
        if w.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return None;
        }
        let x = Vec3::new(c.x, c.y, c.z) * (1.0 / w) - origin;
        let s = x.dot(unit);
        lo = lo.min(s);
        hi = hi.max(s);
        size = size.max(x.x.abs().max(x.y.abs()).max(x.z.abs()));
    }
    // (a point moved by `moved` moves its height along the unit axis, of length within a
    // few ε of 1, by at most that)
    let spread =
        32.0 * f64::EPSILON * (size + origin.x.abs().max(origin.y.abs()).max(origin.z.abs()))
            + moved * (1.0 + 4.0 * f64::EPSILON);
    let (lo, hi) = (lo - spread, hi + spread);
    if !(lo <= hi && spread.is_finite()) {
        return None;
    }
    // `R = r + t |a| s` at the ends, enclosed (the unit axis's length rounds within a few ε)
    let slope = Ivl::from(tan_angle)
        * Ivl::new(
            length * (1.0 - 4.0 * f64::EPSILON),
            length * (1.0 + 4.0 * f64::EPSILON),
        );
    let r_at = |s: f64| Ivl::from(radius) + slope * Ivl::from(s);
    Some((r_at(lo), r_at(hi), lo.abs().max(hi.abs())))
}

/// Not upstream (solidcore#3472): a lower bound of the cone `a`'s radius function
/// `R = r + t |a| s` over every point of the surface `form`, `s` the point's height along
/// `a`'s unit axis, `source` the net `form` was cut from (or `form` itself) as
/// [`off_surface_bound`] takes it. Positive where all of `form` stands at heights of the
/// cone's own nappe (the half where `R` is its radius, not the other half through its
/// apex), and at least the bound in radius from the apex. `None` for an `a` that is not a
/// cone, a weight that is not positive, or a value that is not a number.
///
/// PROVEN: `R` is linear in `s`, and the surface lies in the convex hull of its Euclidean
/// control points (its weights positive), so over the surface `R` lies between its values
/// at the least and at the largest of their heights ([`radius_at_height_ends`]). Each
/// height is widened by its rounding and by how far a control point of a net cut from
/// `source` may lie from the exact one: [`off_surface_bound`]'s slack
/// `2 γ A (1 / W₀ + (1 + γ) W_max / (W₀ (W₀ − γ W_max)))`, `γ = γ_{8L+16}` of the net's
/// degrees, which counts the extraction's knot insertions and more.
///
/// # Errors
///
/// `SM_ERR` without NURB data.
pub fn cone_radius_floor(
    form: &BSplineSurface,
    a: &Implicit,
    source: &BSplineSurface,
) -> Result<Option<f64>> {
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = *a
    else {
        return Ok(None);
    };
    let nurb = form.gw_nurb().ok_or_else(|| {
        Failure::new(OP, SurfaceFailure::NoNurb)
            .with_status(SM_ERR)
            .into_error()
    })?;
    let Some(net) = source.gw_nurb() else {
        return Ok(None);
    };
    let (Some(from), Some(own)) = (net_size(net, origin), net_size(nurb, origin)) else {
        return Ok(None);
    };
    let (absolute, wmax) = (from.0.max(own.0), from.1.max(own.1));
    // the least weight (a weight not a number fails the test below, which `min` would not)
    let mut w0 = f64::INFINITY;
    for c in nurb.rows().flatten() {
        let w = if c.w == NOW { 1.0 } else { c.w };
        if w.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return Ok(None);
        }
        w0 = w0.min(w);
    }
    let (p, q) = nurb.degrees();
    let g = gamma(rounding_index(p, q));
    // (the true weight is at least `W₀ − γ W_max`)
    let low = w0 - g * wmax;
    if !(low > 0.0 && low.is_finite()) {
        return Ok(None);
    }
    let slack = 2.0 * g * absolute * (1.0 / w0 + (1.0 + g) * wmax / (w0 * low));
    let Some((r_lo, r_hi, _)) = radius_at_height_ends(
        nurb.rows().flatten(),
        origin,
        axis,
        radius,
        tan_angle,
        slack,
    ) else {
        return Ok(None);
    };
    let least = r_lo.lo.min(r_hi.lo);
    Ok(least.is_finite().then_some(least))
}

/// Whether every height `s` of the Bézier patch with homogeneous points `points` along
/// the cone's unit axis keeps `|R(s)| > √below |s|` (`R = r + t |a| s`): the cone with
/// `|a|² = 1 + δ`, `δ ≥ −below`, has a point at each of them ([`distance_bound`]). The
/// heights lie between the Euclidean points' (the patch is in their convex hull, `s`
/// linear), widened by their rounding; `R` keeps one sign over them, so `|R(s)| − √below |s|`
/// is linear between the ends and 0 and is checked there. Not a number fails.
fn clear_of_apex<'a>(
    points: impl Iterator<Item = &'a crate::nurbs::math::CPoint>,
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    tan_angle: f64,
    below: f64,
) -> bool {
    let length = axis.length();
    if !(length > 0.0 && length.is_finite()) {
        return false;
    }
    let unit = axis * (1.0 / length);
    let (mut lo, mut hi, mut size) = (f64::INFINITY, f64::NEG_INFINITY, 0.0_f64);
    for c in points {
        let w = if c.w == NOW { 1.0 } else { c.w };
        // (not a number is not positive)
        if w.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return false;
        }
        let x = Vec3::new(c.x, c.y, c.z) * (1.0 / w) - origin;
        let s = x.dot(unit);
        lo = lo.min(s);
        hi = hi.max(s);
        size = size.max(x.x.abs().max(x.y.abs()).max(x.z.abs()));
    }
    // each height's rounding: the division, the move to the origin, the unit axis and the
    // dot product, a few roundings of the coordinates' size each
    let spread =
        32.0 * f64::EPSILON * (size + origin.x.abs().max(origin.y.abs()).max(origin.z.abs()));
    let (lo, hi) = (lo - spread, hi + spread);
    if !(lo <= hi && spread.is_finite()) {
        return false;
    }
    let slope = tan_angle * length;
    let r_of = |s: f64| radius + slope * s;
    // `R`'s own rounding at a height
    let r_err = |s: f64| 4.0 * f64::EPSILON * (radius.abs() + (slope * s).abs());
    let (r_lo, r_hi) = (r_of(lo), r_of(hi));
    let same_sign = (r_lo - r_err(lo) > 0.0 && r_hi - r_err(hi) > 0.0)
        || (r_lo + r_err(lo) < 0.0 && r_hi + r_err(hi) < 0.0);
    if !same_sign {
        return false;
    }
    let root = below.sqrt() * (1.0 + 4.0 * f64::EPSILON);
    let clear = |s: f64| r_of(s).abs() - r_err(s) > root * s.abs();
    clear(lo) && clear(hi) && (!(lo < 0.0 && hi > 0.0) || clear(0.0))
}

/// `a`'s equation over a Bézier patch in its homogeneous coordinates ([`lies_on`]).
struct Residual {
    /// Its Bernstein coefficients.
    coefficients: Vec<f64>,
    /// Each coefficient's own bound, where it was worked out with it ([`Bounded`]); empty
    /// where `tol` bounds them all.
    radii: Vec<f64>,
    /// The rounding each is computed within (the largest of `radii` where those are given).
    tol: f64,
    /// The equation's degree.
    degree: usize,
    /// The largest absolute homogeneous term, `|H| + |O| W`.
    absolute: f64,
    /// The largest weight.
    wmax: f64,
    /// The least weight.
    least_weight: f64,
}

impl Residual {
    /// Every coefficient within its rounding (not a number is not). A rounding that overflowed
    /// bounds nothing, so an infinite one, or an infinite coefficient, is not within.
    fn within(&self) -> bool {
        let within = |v: f64, tol: f64| {
            tol.is_finite()
                && matches!(
                    v.abs().partial_cmp(&tol),
                    Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
                )
        };
        if self.radii.is_empty() {
            self.coefficients.iter().all(|v| within(*v, self.tol))
        } else {
            self.radii.len() == self.coefficients.len()
                && self
                    .coefficients
                    .iter()
                    .zip(&self.radii)
                    .all(|(v, r)| within(*v, *r))
        }
    }
}

pub(crate) const OP_EXACT: &str = "surface::implicit::check_exact_net";

/// A quadric `x.A.x + 2 b.x + c = 0` as `(A, b, c)`.
pub type QuadricEquation = ([[f64; 3]; 3], [f64; 3], f64);

/// The size of the terms a quadric's linear part `b` and constant `c` were computed from,
/// `[b, c]` (the largest over `b`'s components): where they cancel, each is rounded at that
/// size, not at its own.
pub type QuadricSizes = [f64; 2];

/// The surface an exact class lies on (#2485), derived from its supports: an analytic
/// surface by its implicit equation (the line, circle and point classes), or the canal
/// surface of a rational spine (the conic, conic-pair and nodal-quartic classes): the
/// points at the ball's radius from the spine, the spine on both faces' offsets.
#[derive(Debug, Clone)]
pub enum ClassSurface {
    /// An analytic surface.
    Implicit(Implicit),
    /// A canal surface of a rational spine.
    Canal {
        /// The spine, the round's centre line.
        spine: Box<BSplineCurve>,
        /// How the net's parameter runs along the spine.
        map: LeaderMap,
        /// The faces' offsets by the ball's radius, which the spine lies on.
        offsets: [QuadricEquation; 2],
        /// The size of the terms each offset's linear part `b` and constant `c` were computed
        /// from, `[b, c]` ([`QuadricSizes`]): a cylinder's `b = -A p` and `c = p.A.p - R^2`
        /// cancel to far below their rounding where its axis point `p` lies far along the axis
        /// from the round (#23148).
        sizes: Box<[QuadricSizes; 2]>,
        /// The ball's radius.
        radius: f64,
    },
}

/// What an exact net is checked against (#2485): the class its definition names, the
/// class its supports give when classified again, and the surface that class lies on,
/// derived from the supports alone (`None`: none could be).
#[derive(Debug, Clone)]
pub struct ExactNetCheck {
    /// The class the definition names.
    pub class: &'static str,
    /// The class of the supports classified again (`None`: no class kept as a definition).
    pub reclassified: Option<&'static str>,
    /// The class's surface.
    pub surface: Option<ClassSurface>,
}

/// Whether a net is its definition (#2485), the counterpart for a blend of an exact class
/// of the fork's `SmBallPatch::IsOnSphere` and of [`AnalyticSupport::build`]'s check: the
/// supports classified again give the class the definition names, and the net's NURBS form
/// lies on that class's surface ([`lies_on`], each coefficient within the rounding of
/// computing it, no tolerance of its own). Open to more classes: a class adds its label and
/// its implicit surface.
///
/// # Errors
///
/// `InvalidInput` naming the mismatch: the supports of another class (or of none), no
/// surface of the class from them, a net without a NURBS form, or a net off the surface;
/// those of making the net's NURBS form and of [`lies_on`].
pub fn check_exact_net(k: &Kernel, net: &Surface, check: &ExactNetCheck) -> Result<()> {
    if check.reclassified != Some(check.class) {
        return Err(SolidError::invalid_input(
            OP_EXACT,
            "the supports classified again are not of the class the definition names",
        ));
    }
    let Some(surface) = &check.surface else {
        return Err(SolidError::invalid_input(
            OP_EXACT,
            "the supports give the class no surface",
        ));
    };
    let Some(form) = crate::blend::fillet_section::station::as_b_spline(k, net)? else {
        return Err(SolidError::invalid_input(
            OP_EXACT,
            "the net has no NURBS form to check",
        ));
    };
    let on = match surface {
        ClassSurface::Implicit(a) => lies_on(&form, a)?,
        ClassSurface::Canal {
            spine,
            map,
            offsets,
            sizes,
            radius,
        } => {
            if !spine_on_offsets(spine, offsets, **sizes)? {
                return Err(SolidError::invalid_input(
                    OP_EXACT,
                    "the spine is off the faces' offsets",
                ));
            }
            lies_on_canal(&form, spine, map, *radius)?
        }
    };
    if !on {
        return Err(SolidError::invalid_input(
            OP_EXACT,
            "the net is off the surface of its class",
        ));
    }
    Ok(())
}

/// A Bezier segment of a rational curve, Bernstein polynomials of degree `(p, 0)`: the
/// homogeneous `(Y - O V)` components and the weight `V`.
type CurveSegment = ([BPoly; 3], BPoly);

/// A rational curve's Bezier segments ([`CurveSegment`]), `O` the curve's first point.
fn curve_segments(curve: &BSplineCurve) -> Result<(Vec<CurveSegment>, Vec3)> {
    let nurb = curve
        .nurb
        .as_ref()
        .ok_or_else(|| SolidError::surface(OP_EXACT, SurfaceFailure::CurveWithoutNurb))?;
    let w_of = |w: f64| if w == NOW { 1.0 } else { w };
    let origin = nurb
        .cpts()
        .first()
        .map(|c| Vec3::new(c.x, c.y, c.z) * (1.0 / w_of(c.w)))
        .ok_or_else(|| SolidError::surface(OP_EXACT, SurfaceFailure::CurveWithoutControlPoints))?;
    let mut out = Vec::new();
    for seg in nurb.decompose_bez()? {
        let p = seg.degree();
        let mut y = [Vec::new(), Vec::new(), Vec::new()];
        let mut v = Vec::new();
        for c in seg.cpts() {
            let wi = w_of(c.w);
            let yw = Vec3::new(c.x, c.y, c.z) - origin * wi;
            y[0].push(yw.x);
            y[1].push(yw.y);
            y[2].push(yw.z);
            v.push(wi);
        }
        let poly = |c: Vec<f64>| BPoly { p, q: 0, c };
        let [y0, y1, y2] = y;
        out.push(([poly(y0), poly(y1), poly(y2)], poly(v)));
    }
    Ok((out, origin))
}

/// Whether the rational curve `spine` lies on both quadrics `offsets`: on every Bezier
/// segment, every Bernstein coefficient of `Y.A.Y + 2 (b + A O).Y V + q(O) V^2` (the
/// quadric about the spine's first point `O`, homogeneous `(Y, V)`) is within the
/// rounding of computing it, `gamma_K` times the size of its terms in the spine's
/// absolute points (the move to `O` is exact algebra; its rounding is theirs), as
/// [`lies_on`]. Each quadric's linear part and constant count at the larger of their own
/// size and `sizes`, the size of the terms they were computed from.
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of the Bezier decomposition.
fn spine_on_offsets(
    spine: &BSplineCurve,
    offsets: &[QuadricEquation; 2],
    sizes: [QuadricSizes; 2],
) -> Result<bool> {
    let (segs, o) = curve_segments(spine)?;
    let oa = [o.x, o.y, o.z];
    let dot3 = |x: &[f64; 3], y: &[f64; 3]| x.iter().zip(y).map(|(p, q)| p * q).sum::<f64>();
    for (&(a, b, c), [b_terms, c_terms]) in offsets.iter().zip(sizes) {
        // the quadric about O: A, b' = b + A O, c' = O.A.O + 2 b.O + c
        let ao = a.map(|row| dot3(&row, &oa));
        let b1 = [b[0] + ao[0], b[1] + ao[1], b[2] + ao[2]];
        let c1 = c + dot3(&oa, &ao) + 2.0 * dot3(&b, &oa);
        let amax = a.iter().flatten().fold(0.0_f64, |m, x| m.max(x.abs()));
        let bmax = b.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        let omax = oa.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        for (y, v) in &segs {
            let p = v.p;
            let vv = v.mul(v);
            let mut f = vv.combine(c1, &vv, 0.0);
            for (yi, (bi, arow)) in y.iter().zip(b1.iter().zip(a.iter())) {
                f = f.combine(1.0, &yi.mul(v), 2.0 * bi);
                for (yj, aij) in y.iter().zip(arow) {
                    f = f.combine(1.0, &yi.mul(yj), *aij);
                }
            }
            let ys = y.iter().map(BPoly::max_abs).fold(0.0_f64, f64::max);
            let vs = v.max_abs();
            // the terms of the quadric in the spine's own (absolute) homogeneous points: the
            // move to O is exact algebra, its rounding that of these terms
            let ya = ys + omax * vs;
            // b and c are rounded at the size of the terms they were computed from, not at
            // their own size
            let scale =
                amax * ya * ya + 2.0 * bmax.max(b_terms) * ya * vs + c.abs().max(c_terms) * vs * vs;
            let tol = gamma(8 * (p + 1) + 16) * scale;
            if !f.c.iter().all(|x| x.abs() <= tol) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// For tests (#28718): [`spine_on_offsets`]'s answer and how much of its rounding the spine
/// uses, the largest residual coefficient over its tolerance (> 1 fails). The share repeats
/// the check's arithmetic line for line; the answer is the check's own, and the copy's
/// pass/fail is asserted equal to it on every spine it measures.
#[cfg(test)]
pub(crate) fn spine_offsets_rounding(
    spine: &BSplineCurve,
    offsets: &[QuadricEquation; 2],
    sizes: [QuadricSizes; 2],
) -> Result<(bool, f64)> {
    let on = spine_on_offsets(spine, offsets, sizes)?;
    let mut within = true;
    let mut used = 0.0_f64;
    let (segs, o) = curve_segments(spine)?;
    let oa = [o.x, o.y, o.z];
    let dot3 = |x: &[f64; 3], y: &[f64; 3]| x.iter().zip(y).map(|(p, q)| p * q).sum::<f64>();
    for (&(a, b, c), [b_terms, c_terms]) in offsets.iter().zip(sizes) {
        let ao = a.map(|row| dot3(&row, &oa));
        let b1 = [b[0] + ao[0], b[1] + ao[1], b[2] + ao[2]];
        let c1 = c + dot3(&oa, &ao) + 2.0 * dot3(&b, &oa);
        let amax = a.iter().flatten().fold(0.0_f64, |m, x| m.max(x.abs()));
        let bmax = b.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        let omax = oa.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        for (y, v) in &segs {
            let p = v.p;
            let vv = v.mul(v);
            let mut f = vv.combine(c1, &vv, 0.0);
            for (yi, (bi, arow)) in y.iter().zip(b1.iter().zip(a.iter())) {
                f = f.combine(1.0, &yi.mul(v), 2.0 * bi);
                for (yj, aij) in y.iter().zip(arow) {
                    f = f.combine(1.0, &yi.mul(yj), *aij);
                }
            }
            let ys = y.iter().map(BPoly::max_abs).fold(0.0_f64, f64::max);
            let vs = v.max_abs();
            let ya = ys + omax * vs;
            let scale =
                amax * ya * ya + 2.0 * bmax.max(b_terms) * ya * vs + c.abs().max(c_terms) * vs * vs;
            let tol = gamma(8 * (p + 1) + 16) * scale;
            within &= f.c.iter().all(|x| x.abs() <= tol);
            for x in &f.c {
                used = used.max(x.abs() / tol);
            }
        }
    }
    assert_eq!(
        within, on,
        "the measuring copy disagrees with spine_on_offsets"
    );
    Ok((on, used))
}

/// Whether the rational curve `curve` lies on both quadrics `q` (each `X.A.X + 2 b.X + c = 0`),
/// to the rounding of checking it: an exact class's proof for a conic, on its plane and its
/// sphere or elliptic cylinder ([`crate::curve::from_parameters`]).
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of the Bezier decomposition.
pub fn curve_on_quadrics(curve: &BSplineCurve, q: &[QuadricEquation; 2]) -> Result<bool> {
    spine_on_offsets(curve, q, [[0.0; 2]; 2])
}

/// As [`curve_on_quadrics`], with each quadric's constant `c` rounded at the size `constants`
/// of the terms it was computed from: a sphere's `c = |centre|^2 - r^2` cancels to far below
/// its rounding when the world origin is near the circle (#3384).
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of the Bezier decomposition.
pub fn curve_on_quadrics_with_constants(
    curve: &BSplineCurve,
    q: &[QuadricEquation; 2],
    constants: [f64; 2],
) -> Result<bool> {
    spine_on_offsets(curve, q, constants.map(|c| [0.0, c]))
}

/// How many halvings [`conic_turn`] makes of one Bézier segment before it gives up: a
/// segment whose angular speed it cannot prove positive after this many is refused.
const TURN_DEPTH: usize = 24;

/// The angle, degrees, that the rational curve `curve` turns about the conic of centre `o`,
/// unit axes `x`, `y` and radii `rx`, `ry` (its angle `atan2((P - o).y / ry, (P - o).x / rx)`),
/// certified anticlockwise, or `None` where it cannot be: for a curve proved on the conic
/// ([`curve_on_quadrics`]), the sweep of its parameter over the conic.
///
/// On each Bézier segment, homogeneous `(Xh, Yh, W)` in the conic's scaled frame, the sign
/// of the angular speed is that of `N = Xh Yh' - Yh Xh'` (the weight's terms cancel:
/// `dθ/dt = N / (Xh² + Yh²)`), a polynomial in Bernstein form whose coefficients are
/// computed with their rounding bound (`gamma_K` times their absolute terms). The segment
/// turns strictly anticlockwise when every coefficient is above its bound (the first and
/// last may be zero to rounding: a speed vanishing at a segment's end). Where the
/// coefficients do not decide, the segment is halved (de Casteljau), at most
/// [`TURN_DEPTH`] times; one coefficient below minus its bound everywhere is a turn back,
/// refused at once. A segment so proved and whose control points (all weights positive)
/// lie in the open half plane its chord's bisector faces turns less than half a turn, so
/// its angle is exactly that between its end points, and the total is the sum of these.
/// Nothing is sampled.
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of the Bézier decomposition.
pub fn conic_turn(
    curve: &BSplineCurve,
    o: Vec3,
    x: Vec3,
    y: Vec3,
    rx: f64,
    ry: f64,
) -> Result<Option<f64>> {
    let (segs, first) = curve_segments(curve)?;
    // the move from the curve's first point to the conic's centre, and its size
    let shift = first - o;
    let mut total = 0.0_f64;
    for seg in segs {
        let mut todo = vec![(seg, 0_usize)];
        while let Some((piece, depth)) = todo.pop() {
            match piece_turn(&piece, shift, x, y, rx, ry) {
                Turn::Anticlockwise(deg) => total += deg,
                Turn::Back => return Ok(None),
                Turn::Undecided => {
                    if depth >= TURN_DEPTH {
                        return Ok(None);
                    }
                    todo.push((sub_segment(&piece, 0.0, 0.5), depth + 1));
                    todo.push((sub_segment(&piece, 0.5, 1.0), depth + 1));
                }
            }
        }
    }
    Ok(Some(total))
}

/// What [`piece_turn`] proves of one Bézier piece.
enum Turn {
    /// It turns anticlockwise by this many degrees, less than half a turn.
    Anticlockwise(f64),
    /// It turns back somewhere, or a weight is not positive.
    Back,
    /// Its coefficients do not decide.
    Undecided,
}

/// The derivative of a Bernstein polynomial of degree `p >= 1` in one variable, degree
/// `p - 1`, and of its absolute terms `a` (`p (|c_{i+1}| + |c_i|)`).
fn derivative(c: &[f64], a: &[f64]) -> (BPoly, BPoly) {
    let p = c.len().saturating_sub(1);
    #[allow(clippy::cast_precision_loss)]
    let pf = p as f64;
    let step = |v: &[f64], absolute: bool| -> Vec<f64> {
        v.iter()
            .zip(v.iter().skip(1))
            .map(|(l, r)| {
                if absolute {
                    pf * (l.abs() + r.abs())
                } else {
                    pf * (r - l)
                }
            })
            .collect()
    };
    let q = p.saturating_sub(1);
    (
        BPoly {
            p: q,
            q: 0,
            c: step(c, false),
        },
        BPoly {
            p: q,
            q: 0,
            c: step(a, true),
        },
    )
}

/// [`conic_turn`] on one Bézier piece `(Y, W)` (about the curve's first point, `shift` from
/// it to the conic's centre).
fn piece_turn(piece: &CurveSegment, shift: Vec3, x: Vec3, y: Vec3, rx: f64, ry: f64) -> Turn {
    let (ys, w) = piece;
    if w.p == 0 || !w.c.iter().all(|wi| *wi > 0.0) {
        return Turn::Back;
    }
    // Xh = (Y + shift W) . x / rx, Yh likewise, and their absolute terms
    let n = w.c.len();
    let at = |axis: Vec3, r: f64, absolute: bool| -> Vec<f64> {
        (0..n)
            .map(|i| {
                let yi = Vec3::new(
                    ys[0].c.get(i).copied().unwrap_or(0.0),
                    ys[1].c.get(i).copied().unwrap_or(0.0),
                    ys[2].c.get(i).copied().unwrap_or(0.0),
                );
                let wi = w.c.get(i).copied().unwrap_or(0.0);
                if absolute {
                    let a = Vec3::new(axis.x.abs(), axis.y.abs(), axis.z.abs());
                    let ya = Vec3::new(yi.x.abs(), yi.y.abs(), yi.z.abs());
                    let sa = Vec3::new(shift.x.abs(), shift.y.abs(), shift.z.abs());
                    (ya + sa * wi).dot(a) / r
                } else {
                    (yi + shift * wi).dot(axis) / r
                }
            })
            .collect()
    };
    let (xh, yh) = (at(x, rx, false), at(y, ry, false));
    let (xa, ya) = (at(x, rx, true), at(y, ry, true));
    let p = w.p;
    let poly = |c: Vec<f64>| BPoly { p, q: 0, c };
    let (dx, dxa) = derivative(&xh, &xa);
    let (dy, dya) = derivative(&yh, &ya);
    let num = poly(xh.clone())
        .mul(&dy)
        .combine(1.0, &poly(yh.clone()).mul(&dx), -1.0);
    let size = poly(xa.clone())
        .mul(&dya)
        .combine(1.0, &poly(ya.clone()).mul(&dxa), 1.0);
    let k = 16 * (2 * p + 2) + 32;
    let bound = |i: usize| gamma(k) * size.c.get(i).copied().unwrap_or(0.0);
    let last = num.c.len().saturating_sub(1);
    let mut decided = true;
    for (i, c) in num.c.iter().enumerate() {
        let b = bound(i);
        let end = i == 0 || i == last;
        let positive = if end { *c >= -b } else { *c > b };
        if !positive {
            decided = false;
        }
    }
    if num.c.iter().enumerate().all(|(i, c)| *c < -bound(i)) {
        return Turn::Back;
    }
    if !decided {
        return Turn::Undecided;
    }
    // the half plane the chord's bisector m faces: every control point, (Xh, Yh) / W with
    // W > 0, strictly in it, so the piece turns less than half a turn
    let (Some(&w0), Some(&w1)) = (w.c.first(), w.c.last()) else {
        return Turn::Undecided;
    };
    let (Some(&x0), Some(&y0), Some(&x1), Some(&y1)) =
        (xh.first(), yh.first(), xh.last(), yh.last())
    else {
        return Turn::Undecided;
    };
    let (sx, sy, ex, ey) = (x0 / w0, y0 / w0, x1 / w1, y1 / w1);
    let (mx, my) = (sx + ex, sy + ey);
    let inside = xh
        .iter()
        .zip(&yh)
        .zip(xa.iter().zip(&ya))
        .all(|((cx, cy), (ax, ay))| mx * cx + my * cy > gamma(k) * (mx.abs() * ax + my.abs() * ay));
    if !inside {
        return Turn::Undecided;
    }
    Turn::Anticlockwise(det::atan2(sx * ey - sy * ex, sx * ex + sy * ey).to_degrees())
}

/// How a net's parameter runs along its spine (#2485): the spine's parameter is
/// `a + b w`, `w` the net's u, or its v when `along_v`. Built as the identity in u; the
/// net's reversals, reparametrisations and swaps move it as they move the net.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeaderMap {
    /// The offset a.
    pub a: f64,
    /// The scale b.
    pub b: f64,
    /// Whether the spine runs along the net's v.
    pub along_v: bool,
}

impl Default for LeaderMap {
    fn default() -> Self {
        Self {
            a: 0.0,
            b: 1.0,
            along_v: false,
        }
    }
}

impl LeaderMap {
    /// The net's parameter in `u` (or v) became `w'` with `w = alpha + beta w'`.
    pub fn reparametrize(&mut self, u: bool, alpha: f64, beta: f64) {
        if u != self.along_v {
            self.a += self.b * alpha;
            self.b *= beta;
        }
    }

    /// The net's u and v swapped.
    pub fn swap(&mut self) {
        self.along_v = !self.along_v;
    }
}

/// A homogeneous Bernstein curve `(Y, V)` cut to `[lo, hi]` of its `[0, 1]` (de
/// Casteljau at `hi`, then the left part at `lo / hi`), reversed when `lo > hi`.
fn sub_segment(seg: &CurveSegment, lo: f64, hi: f64) -> CurveSegment {
    let (y, v) = seg;
    let rows: Vec<Vec<f64>> = y
        .iter()
        .map(|c| c.c.clone())
        .chain(core::iter::once(v.c.clone()))
        .collect();
    let split = |rows: &[Vec<f64>], tau: f64, left: bool| -> Vec<Vec<f64>> {
        rows.iter()
            .map(|c| {
                let mut level = c.clone();
                let mut l = Vec::new();
                let mut r = Vec::new();
                while let (Some(&f), Some(&e)) = (level.first(), level.last()) {
                    l.push(f);
                    r.push(e);
                    level = level
                        .windows(2)
                        .map(|w| match w {
                            [x, y] => x * (1.0 - tau) + y * tau,
                            _ => 0.0,
                        })
                        .collect();
                }
                r.reverse();
                if left {
                    l
                } else {
                    r
                }
            })
            .collect()
    };
    let (from, to, reversed) = if lo <= hi {
        (lo, hi, false)
    } else {
        (hi, lo, true)
    };
    let mut cut = if to < 1.0 {
        split(&rows, to, true)
    } else {
        rows
    };
    if from > 0.0 && to > 0.0 {
        cut = split(&cut, from / to, false);
    }
    if reversed {
        for c in &mut cut {
            c.reverse();
        }
    }
    let p = v.p;
    let poly = |c: Vec<f64>| BPoly { p, q: 0, c };
    let mut it = cut.into_iter();
    let mut next = || poly(it.next().unwrap_or_default());
    let ys = [next(), next(), next()];
    (ys, next())
}

/// The breakpoints of a knot vector.
fn breaks(knots: &[f64]) -> Vec<f64> {
    let mut b: Vec<f64> = Vec::new();
    for &x in knots {
        if b.last().is_none_or(|l| *l < x) {
            b.push(x);
        }
    }
    b
}

/// The spine's piece over the net's span `[w0, w1]` (through `map`), cut from the one of the
/// spine's segments `segs` (between its breakpoints `spine_breaks`) that holds it and oriented
/// as the net runs. `None` for a span that runs over a joint of the spine's segments, or off
/// the spine.
fn spine_piece(
    segs: &[CurveSegment],
    spine_breaks: &[f64],
    map: &LeaderMap,
    w0: f64,
    w1: f64,
) -> Option<CurveSegment> {
    // the rounding of placing a span on the spine: of a + b w and of the spine's knots
    let span_tol = |s: f64| 8.0 * f64::EPSILON * (map.a.abs() + (map.b * s).abs() + s.abs());
    let (s0, s1) = (map.a + map.b * w0, map.a + map.b * w1);
    let mid = 0.5 * (s0 + s1);
    let m = spine_breaks.windows(2).position(|w| match w {
        [ka, kb] => *ka <= mid && mid <= *kb,
        _ => false,
    })?;
    let (&ka, &kb, seg) = (spine_breaks.get(m)?, spine_breaks.get(m + 1)?, segs.get(m)?);
    let local = |s: f64| -> Option<f64> {
        let t = (s - ka) / (kb - ka);
        let slack = span_tol(s) / (kb - ka);
        (t >= -slack && t <= 1.0 + slack).then(|| t.clamp(0.0, 1.0))
    };
    let (t0, t1) = (local(s0)?, local(s1)?);
    Some(if t0 == 0.0 && t1 == 1.0 {
        seg.clone()
    } else {
        sub_segment(seg, t0, t1)
    })
}

/// Whether `form` lies on the canal surface of `spine` of radius `radius`: on each of the
/// net's Bezier patches, the spine's piece over the patch's span (through `map`, within one
/// of the spine's segments, cut from it and oriented as the net runs) gives `(Y, V)`, and
/// every Bernstein coefficient of `|X V - W Y|^2 - r^2 W^2 V^2` (homogeneous `(X, W)` of
/// the net, both about the spine's first point) is within the rounding of computing it,
/// `gamma_K` times the size of its terms in the absolute points, as [`lies_on`]. A patch
/// whose span runs over a joint of the spine's segments, or off the spine, is not on it.
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of the Bezier decompositions.
fn lies_on_canal(
    form: &BSplineSurface,
    spine: &BSplineCurve,
    map: &LeaderMap,
    radius: f64,
) -> Result<bool> {
    let nurb = form.gw_nurb().ok_or_else(|| {
        Failure::new(OP_EXACT, SurfaceFailure::NoNurb)
            .with_status(SM_ERR)
            .into_error()
    })?;
    let (segs, o) = curve_segments(spine)?;
    // `curve_segments` above has returned `CurveWithoutNurb` for a spine without its NURB
    let spine_breaks = spine
        .nurb
        .as_ref()
        .map_or_else(Vec::new, |n| breaks(n.knots()));
    let (ub, vb) = (breaks(nurb.u_knots()), breaks(nurb.v_knots()));
    let along = if map.along_v { &vb } else { &ub };
    let patches = decompose_to_bez(nurb)?;
    for (i, row) in patches.iter().enumerate() {
        for (j, patch) in row.iter().enumerate() {
            let k_at = if map.along_v { j } else { i };
            let (Some(&w0), Some(&w1)) = (along.get(k_at), along.get(k_at + 1)) else {
                return Ok(false);
            };
            let Some(piece) = spine_piece(&segs, &spine_breaks, map, w0, w1) else {
                return Ok(false);
            };
            let (y, v) = if map.along_v {
                let turn = |c: &BPoly| BPoly {
                    p: 0,
                    q: c.p,
                    c: c.c.clone(),
                };
                let (ys, vs) = &piece;
                ([turn(&ys[0]), turn(&ys[1]), turn(&ys[2])], turn(vs))
            } else {
                piece
            };
            let (p, q) = patch.degrees();
            let mut x = [Vec::new(), Vec::new(), Vec::new()];
            let mut w = Vec::new();
            for prow in patch.rows() {
                for c in prow {
                    let wi = if c.w == NOW { 1.0 } else { c.w };
                    let xw = Vec3::new(c.x, c.y, c.z) - o * wi;
                    x[0].push(xw.x);
                    x[1].push(xw.y);
                    x[2].push(xw.z);
                    w.push(wi);
                }
            }
            let poly = |c: Vec<f64>| BPoly { p, q, c };
            let [x0, x1, x2] = x;
            let (xs, ws) = ([poly(x0), poly(x1), poly(x2)], poly(w));
            let mut f: Option<BPoly> = None;
            for (xi, yi) in xs.iter().zip(&y) {
                let d = xi.mul(&v).combine(1.0, &ws.mul(yi), -1.0);
                let d2 = d.mul(&d);
                f = Some(match f {
                    None => d2,
                    Some(g) => g.combine(1.0, &d2, 1.0),
                });
            }
            let wv = ws.mul(&v);
            let Some(f) = f else {
                return Ok(false);
            };
            let f = f.combine(1.0, &wv.mul(&wv), -radius * radius);
            // the terms in the absolute homogeneous points (the move to O is exact algebra,
            // its rounding that of these terms)
            let om = o.x.abs().max(o.y.abs()).max(o.z.abs());
            let (wm, vm) = (ws.max_abs(), v.max_abs());
            let xa = xs.iter().map(BPoly::max_abs).fold(0.0_f64, f64::max) + om * wm;
            let ya = y.iter().map(BPoly::max_abs).fold(0.0_f64, f64::max) + om * vm;
            let size = xa * vm + wm * ya + radius * wm * vm;
            let spine_degree = v.p.max(v.q);
            let tol = gamma(8 * (p + spine_degree + 1) * (q + spine_degree + 1) + 16) * size * size;
            if !f.c.iter().all(|c| c.abs() <= tol) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The canal surface of radius `moved` about `spine`, as a net in the parameters of `form`, a
/// net on the canal surface of radius `radius` about it ([`lies_on_canal`]): each point of the
/// net moved along its own radius, `c + (moved / radius) (S - c)`, `c` the spine's point at
/// the net's parameter (through `map`). A canal surface's normal lies along that radius, so
/// this is the net's offset by `moved - radius` away from the spine, exactly, at every
/// parameter. With the net's homogeneous `(X, W)` and the spine's `(Y, V)` over one span
/// (both about the spine's first point) it is `(lambda X V + (1 - lambda) W Y, W V)`,
/// `lambda = moved / radius`: products of Bernstein polynomials and no division, of the
/// net's degree plus the spine's along the spine and the net's own across it. The result
/// keeps the net's breakpoints along the spine (each interior one at the raised degree's
/// multiplicity: the net's lines and the spine's pieces join there) and its knots across.
///
/// `None` where the net is not paired with the spine span by span (a span that runs over a
/// joint of the spine's segments, or off the spine: [`lies_on_canal`] is false there too), or
/// where the raised degree passes [`MAX_DEGREE`].
///
/// # Errors
///
/// `SM_ERR` without NURB data; those of the Bezier decompositions and of the net's
/// construction.
pub fn canal_of_radius(
    form: &BSplineSurface,
    spine: &BSplineCurve,
    map: &LeaderMap,
    radius: f64,
    moved: f64,
) -> Result<Option<crate::nurbs::srf_basic::Surface>> {
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::CPoint;
    let nurb = form.gw_nurb().ok_or_else(|| {
        Failure::new(OP_EXACT, SurfaceFailure::NoNurb)
            .with_status(SM_ERR)
            .into_error()
    })?;
    let (segs, o) = curve_segments(spine)?;
    // `curve_segments` above has returned `CurveWithoutNurb` for a spine without its NURB
    let spine_breaks = spine
        .nurb
        .as_ref()
        .map_or_else(Vec::new, |n| breaks(n.knots()));
    let (p, q) = nurb.degrees();
    // along the spine: the net's v (its rows are the lines) or its u (its columns are)
    let (degree, knots, lines, points) = if map.along_v {
        (q, nurb.v_knots(), nurb.n() + 1, nurb.m() + 1)
    } else {
        (p, nurb.u_knots(), nurb.m() + 1, nurb.n() + 1)
    };
    let along = breaks(knots);
    // the spine's piece over each of the net's spans
    let mut pieces: Vec<CurveSegment> = Vec::new();
    for span in along.windows(2) {
        let [w0, w1] = span else {
            return Ok(None);
        };
        let Some(piece) = spine_piece(&segs, &spine_breaks, map, *w0, *w1) else {
            return Ok(None);
        };
        pieces.push(piece);
    }
    let Some(spine_degree) = pieces.first().map(|(_, v)| v.p) else {
        return Ok(None);
    };
    let raised = degree + spine_degree;
    if raised > MAX_DEGREE || pieces.iter().any(|(_, v)| v.p != spine_degree) {
        return Ok(None);
    }
    let lambda = moved / radius;
    let w_of = |w: f64| if w == NOW { 1.0 } else { w };
    let poly = |c: Vec<f64>| BPoly { p: degree, q: 0, c };
    let mut moved_lines: Vec<Vec<CPoint>> = Vec::new();
    for line in 0..lines {
        let mut cpts = Vec::new();
        for at in 0..points {
            cpts.push(if map.along_v {
                nurb.cpt(line, at)?
            } else {
                nurb.cpt(at, line)?
            });
        }
        let beziers = NurbCurve::new(cpts, degree, knots.to_vec())?.decompose_bez()?;
        if beziers.len() != pieces.len() {
            return Ok(None);
        }
        let mut moved_line: Vec<CPoint> = Vec::new();
        for (bezier, (y, v)) in beziers.iter().zip(&pieces) {
            let mut x = [Vec::new(), Vec::new(), Vec::new()];
            let mut w = Vec::new();
            for c in bezier.cpts() {
                let wi = w_of(c.w);
                let xw = Vec3::new(c.x, c.y, c.z) - o * wi;
                x[0].push(xw.x);
                x[1].push(xw.y);
                x[2].push(xw.z);
                w.push(wi);
            }
            let ws = poly(w);
            let wv = ws.mul(v);
            let [x0, x1, x2] = x.map(poly);
            let [y0, y1, y2] = y;
            let along_radius =
                |xi: &BPoly, yi: &BPoly| xi.mul(v).combine(lambda, &ws.mul(yi), 1.0 - lambda);
            let xs = [
                along_radius(&x0, y0),
                along_radius(&x1, y1),
                along_radius(&x2, y2),
            ];
            // a segment's first point is the last of the segment before it
            let first = usize::from(!moved_line.is_empty());
            for i in first..=raised {
                let wi = wv.at(i, 0);
                moved_line.push(CPoint::new(
                    xs[0].at(i, 0) + o.x * wi,
                    xs[1].at(i, 0) + o.y * wi,
                    xs[2].at(i, 0) + o.z * wi,
                    wi,
                ));
            }
        }
        moved_lines.push(moved_line);
    }
    let mut raised_knots: Vec<f64> = Vec::new();
    for (i, &b) in along.iter().enumerate() {
        let ends = i == 0 || i + 1 == along.len();
        raised_knots.extend(core::iter::repeat_n(b, raised + usize::from(ends)));
    }
    if map.along_v {
        return Ok(Some(crate::nurbs::srf_basic::Surface::new(
            moved_lines,
            p,
            raised,
            nurb.u_knots().to_vec(),
            raised_knots,
        )?));
    }
    // the lines are the net's columns: its rows are their points in turn
    let rows = moved_lines.first().map_or(0, Vec::len);
    let mut net: Vec<Vec<CPoint>> = Vec::new();
    for i in 0..rows {
        let mut row = Vec::new();
        for line in &moved_lines {
            let Some(&c) = line.get(i) else {
                return Ok(None);
            };
            row.push(c);
        }
        net.push(row);
    }
    Ok(Some(crate::nurbs::srf_basic::Surface::new(
        net,
        raised,
        q,
        raised_knots,
        nurb.v_knots().to_vec(),
    )?))
}

const OP_BUILD: &str = "surface::implicit::AnalyticSupport::build";
const OP_CHECK: &str = "surface::implicit::AnalyticSupport::check";

/// A support's analytic kind and parameters, beside its NURBS form (#2388): what a
/// record keeps of a plane, cylinder, cone, sphere or torus support.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AnalyticSupport {
    /// A plane `O + u su X + v sv Y` over its domain.
    Plane {
        /// Its placement.
        placement: Axis2Placement,
        /// `(su, sv)`.
        uv_scale: Vec2,
        /// The domain.
        domain: Extent2d,
    },
    /// A cylinder about the placement's z axis.
    Cylinder {
        /// Its placement.
        placement: Axis2Placement,
        /// The radius.
        radius: f64,
    },
    /// A cone about the placement's z axis.
    Cone {
        /// Its placement.
        placement: Axis2Placement,
        /// The radius at the origin.
        base_radius: f64,
        /// The semi-angle, degrees.
        semi_angle_deg: f64,
    },
    /// A sphere about the placement's origin.
    Sphere {
        /// Its placement.
        placement: Axis2Placement,
        /// The radius.
        radius: f64,
    },
    /// A torus about the placement's z axis.
    Torus {
        /// Its placement.
        placement: Axis2Placement,
        /// The major radius.
        major_radius: f64,
        /// The minor radius.
        minor_radius: f64,
    },
}

impl AnalyticSupport {
    /// The analytic kind of a surface, if it is a plane, cylinder, cone, sphere or torus.
    #[must_use]
    pub fn of(s: &Surface) -> Option<Self> {
        Some(match s.kind() {
            SurfaceKind::Plane(p) => Self::Plane {
                placement: *p.position(),
                uv_scale: p.uv_scale(),
                domain: p.step_uv_domain(),
            },
            SurfaceKind::Cone(c) if c.cylinder => Self::Cylinder {
                placement: c.rev.position,
                radius: c.base_radius,
            },
            SurfaceKind::Cone(c) => Self::Cone {
                placement: c.rev.position,
                base_radius: c.base_radius,
                semi_angle_deg: c.semi_angle_deg,
            },
            SurfaceKind::Sphere(sp) => Self::Sphere {
                placement: sp.base.position,
                radius: sp.radius,
            },
            SurfaceKind::Torus(t) => Self::Torus {
                placement: t.base.position,
                major_radius: t.major_radius,
                minor_radius: t.minor_radius,
            },
            _ => return None,
        })
    }

    /// The analytic kind of the surface `s` that a curve of two faces lies on, for the edges of
    /// the other face ([`crate::curve::contact::spline_outside_surface`]): [`Self::of`], and where
    /// edges beside a cylinder are read apart also the cylinder that a spline surface is (or one
    /// read as a cone of an angle of rounding), if its form is proved on it. The surface itself
    /// stays as it is.
    ///
    /// # Errors
    /// Cancellation or an unported construction; other failed proofs supply no new evidence.
    pub(crate) fn for_boundary_classification(k: &Kernel, s: &Surface) -> Result<Option<Self>> {
        let usual = Self::of(s);
        if !matches!(usual, None | Some(Self::Cone { .. })) || s.procedural_definition().is_some() {
            return Ok(usual);
        }
        let boundaries = k.contact_readings().cylinder_boundaries();
        if !boundaries.are_apart() {
            boundaries.note_met();
            return Ok(usual);
        }
        let proved = || -> Result<Option<Self>> {
            let Some(form) = crate::blend::fillet_section::station::as_b_spline(k, s)? else {
                return Ok(None);
            };
            let cylinder = Self::derive(k, SupportKind::Cylinder, &form)?;
            Ok(lies_on(&form, &cylinder.implicit())?.then_some(cylinder))
        };
        match proved() {
            Ok(cylinder) => Ok(cylinder.or(usual)),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(usual),
        }
    }

    /// Its implicit equation's data.
    #[must_use]
    pub fn implicit(&self) -> Implicit {
        let axis = |p: &Axis2Placement| p.x_axis().cross(p.y_axis());
        match self {
            Self::Plane { placement, .. } => Implicit::Plane {
                origin: placement.origin(),
                normal: axis(placement),
            },
            Self::Cylinder { placement, radius } => Implicit::Cone {
                origin: placement.origin(),
                axis: axis(placement),
                radius: *radius,
                tan_angle: 0.0,
            },
            Self::Cone {
                placement,
                base_radius,
                semi_angle_deg,
            } => Implicit::Cone {
                origin: placement.origin(),
                axis: axis(placement),
                radius: *base_radius,
                tan_angle: det::tan(semi_angle_deg * PI / 180.0),
            },
            Self::Sphere { placement, radius } => Implicit::Sphere {
                centre: placement.origin(),
                radius: *radius,
            },
            Self::Torus {
                placement,
                major_radius,
                minor_radius,
            } => Implicit::Torus {
                centre: placement.origin(),
                axis: axis(placement),
                major: *major_radius,
                minor: *minor_radius,
            },
        }
    }

    /// An exact class at bound 0 (owner rule 13564): `s`'s analytic kind (its label) with
    /// its NURBS form proved on that kind's implicit surface by [`lies_on`], to the rounding
    /// of checking it. Returns the kind, so a caller can compare it with another surface's
    /// (two kinds equal past the plane's domain are one implicit surface).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a surface of no analytic kind, without a NURBS form, or whose
    /// form is off its kind; those of making the form and of [`lies_on`].
    pub fn check(k: &Kernel, s: &Surface) -> Result<Self> {
        let a = Self::of(s).ok_or_else(|| {
            SolidError::invalid_input(OP_CHECK, "the surface has no analytic kind")
        })?;
        let form = crate::blend::fillet_section::station::as_b_spline(k, s)?
            .ok_or_else(|| SolidError::invalid_input(OP_CHECK, "the surface has no NURBS form"))?;
        if !lies_on_once(k, &form, &a.implicit())? {
            return Err(SolidError::invalid_input(
                OP_CHECK,
                "the surface's NURBS form is off its analytic kind",
            ));
        }
        Ok(a)
    }

    /// Whether `s`'s form proves its analytic label ([`Self::check`]'s test): true where it
    /// has no label or no form, so nothing to prove.
    ///
    /// # Errors
    ///
    /// Those of making the form and of [`lies_on`].
    pub fn label_stands(k: &Kernel, s: &Surface) -> Result<bool> {
        let Some(a) = Self::of(s) else {
            return Ok(true);
        };
        match crate::blend::fillet_section::station::as_b_spline(k, s)? {
            Some(form) => lies_on_once(k, &form, &a.implicit()),
            None => Ok(true),
        }
    }

    /// Whether `form` proves the analytic surface `s` as it stands: `form` lies on `s`'s
    /// implicit surface ([`lies_on`]) and `s` evaluates as `form` at the form's own parameters
    /// ([`evaluates_as`]). The two halves of [`Self::build`]'s proof, of a surface already made.
    /// False for a surface of no analytic kind.
    ///
    /// # Errors
    ///
    /// Those of [`lies_on`] and [`evaluates_as`].
    pub fn proved_on(k: &Kernel, s: &Surface, form: &BSplineSurface) -> Result<bool> {
        let Some(a) = Self::of(s) else {
            return Ok(false);
        };
        Ok(lies_on_once(k, form, &a.implicit())? && evaluates_as(k, s, form)?)
    }

    /// The analytic surface on the NURB `form`: refused unless `form` lies on it
    /// ([`lies_on`]) and its placement's axes are orthonormal. A plane keeps its placement
    /// as given; a cylinder, cone or sphere is parametrised as the kernel recognises it in
    /// `form` ([`recognise`]: the sweep angles, generator range, swap and inside-out are the
    /// form's) and must be of this support's kind; a torus is parametrised as `form` is
    /// about this support's own axis ([`Torus::of_support`], which fits nothing, so a tube
    /// that shows a short arc is carried as any other). Each carries this support's own
    /// placement, radii and semi-angle on that parametrisation, so that
    /// [`AnalyticSupport::of`] reads the support back unchanged. It must evaluate as `form`
    /// at the form's own parameters ([`evaluates_as`]), which together with [`lies_on`] is
    /// what proves the support and the form agree: [`lies_on`] proves the point set, and
    /// the evaluation proves the parametrisation, including the frame the placement imposes
    /// about the axis and, for a sphere, the whole orientation, none of which the implicit
    /// equation constrains (#2588). The surface takes `form` as its NURB. A short arc fails
    /// the evaluation: a centre rebuilt from it is good only to about the radius over the
    /// square of the sweep. [`Self::place_on`] carries a cone or cylinder whose own axis the
    /// form lies on.
    ///
    /// # Errors
    ///
    /// `InvalidInput` where `form` is off the analytic surface or is not its
    /// parametrisation; those of the recognisers, the evaluations and [`lies_on`].
    pub fn build(&self, k: &Kernel, form: BSplineSurface) -> Result<Surface> {
        if !self.placement_is_square() {
            return Err(SolidError::invalid_input(
                OP_BUILD,
                "a support's placement is not orthonormal",
            ));
        }
        let implicit_ok = lies_on_once(k, &form, &self.implicit())?;
        if let Self::Plane {
            placement,
            uv_scale,
            domain,
        } = *self
        {
            if !implicit_ok {
                return Err(SolidError::invalid_input(
                    OP_BUILD,
                    "a support's analytic kind disagrees with its NURBS form",
                ));
            }
            return Ok(Surface::from(Plane::from_stored(
                placement, uv_scale, domain, form,
            )));
        }
        // a surface of revolution: the one the kernel recognises in the form (a torus: the one
        // the form is about the support's axis), which must be this one, take the form as its
        // NURB and evaluate as the form at the form's own parameters
        let surface = self.on_form(k, &form, Reading::Recognised);
        match &surface {
            Ok(surface) if implicit_ok && evaluates_as(k, surface, &form)? => {
                return Ok(surface.clone());
            }
            Ok(surface) if implicit_ok => {
                if let Some(reknotted) = proved_with_form_knots(k, surface.clone(), &form)? {
                    return Ok(reknotted);
                }
            }
            Err(e) if e.is_unported_or_cancelled() => return surface,
            _ => {}
        }
        // a cylinder, cone or sphere the recognised parametrisation does not prove, read again off
        // the form about the support's own axis (#3383, #3381)
        if implicit_ok {
            if let Some(about) = self.proved_about_axis(k, &form)? {
                return Ok(about);
            }
        }
        surface?;
        if !implicit_ok {
            return Err(SolidError::invalid_input(
                OP_BUILD,
                "a support's analytic kind disagrees with its NURBS form",
            ));
        }
        Err(not_form())
    }

    /// This cone, cylinder or plane on `form`: a cone or cylinder keeps the form's sweep and
    /// generator and this support's axis, radius and semi-angle, proved to evaluate as `form`
    /// ([`evaluates_as`]); a plane keeps this support's placement and parameter scales when the
    /// form's control points lie on that plane and match its affine parametrisation. A short
    /// sweep or a wide planar patch keeps the exact analytic numbers it was built with.
    ///
    /// # Errors
    ///
    /// `InvalidInput` where the placement is not orthonormal, `form` is off this support,
    /// its parametrisation disagrees with `form`, or the kernel recognises no cone in `form`;
    /// those of the recogniser, [`lies_on`] and [`evaluates_as`].
    pub(crate) fn place_on(&self, k: &Kernel, form: &BSplineSurface) -> Result<Surface> {
        if !matches!(
            self,
            Self::Plane { .. } | Self::Cylinder { .. } | Self::Cone { .. }
        ) {
            return Err(not_form());
        }
        if !self.placement_is_square() {
            return Err(SolidError::invalid_input(
                OP_BUILD,
                "a support's placement is not orthonormal",
            ));
        }
        if !lies_on_once(k, form, &self.implicit())? {
            return Err(SolidError::invalid_input(
                OP_BUILD,
                "a support's analytic kind disagrees with its NURBS form",
            ));
        }
        if let Self::Plane {
            placement,
            uv_scale,
            domain,
        } = *self
        {
            if !(uv_scale.x.is_finite()
                && uv_scale.y.is_finite()
                && uv_scale.x != 0.0
                && uv_scale.y != 0.0)
            {
                return Err(not_form());
            }
            let (net, p, q) = euclidean_net(form)?;
            if !plane_matches_form(form, &net, p, q, &placement, uv_scale)? {
                return Err(not_form());
            }
            return Ok(Surface::from(Plane::from_stored(
                placement,
                uv_scale,
                domain,
                form.copy(),
            )));
        }
        // Check that the recognised parametrisation actually evaluates as `form`; if recognition
        // chose a different x-axis or sweep convention than `self`'s placement (or failed on a
        // short arc), rebuild the conventions and polar converter directly about `self`'s own
        // axis (as `build` does).
        let surface = self.on_form(k, form, Reading::Recognised);
        match &surface {
            Ok(surface) if evaluates_as(k, surface, form)? => return Ok(surface.clone()),
            Ok(surface) => {
                if let Some(reknotted) = proved_with_form_knots(k, surface.clone(), form)? {
                    return Ok(reknotted);
                }
            }
            Err(e) if e.is_unported_or_cancelled() => return surface,
            _ => {}
        }
        if let Some(about) = self.proved_about_axis(k, form)? {
            return Ok(about);
        }
        surface?;
        Err(not_form())
    }

    /// A cylinder, cone or sphere read off `form` about this support's own axis
    /// ([`Reading::AboutAxis`]), returning `Ok(None)` when this support is not one of these,
    /// or the reading does not prove [`evaluates_as`].
    fn proved_about_axis(&self, k: &Kernel, form: &BSplineSurface) -> Result<Option<Surface>> {
        if !self.reads_about_axis() {
            return Ok(None);
        }
        match self.on_form(k, form, Reading::AboutAxis) {
            Ok(about) if evaluates_as(k, &about, form)? => Ok(Some(about)),
            Ok(about) => proved_with_form_knots(k, about, form),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    }

    /// Whether [`Self::build`] and [`Self::place_on`] read this support's parametrisation off its
    /// form about its own axis where the recognised one does not prove it: a cylinder, a cone or
    /// a sphere.
    const fn reads_about_axis(&self) -> bool {
        matches!(
            self,
            Self::Cylinder { .. } | Self::Cone { .. } | Self::Sphere { .. }
        )
    }

    /// The placement's axes as stored: unit and square to rounding (8 ulps).
    fn placement_is_square(&self) -> bool {
        let p = match self {
            Self::Plane { placement, .. }
            | Self::Cylinder { placement, .. }
            | Self::Cone { placement, .. }
            | Self::Sphere { placement, .. }
            | Self::Torus { placement, .. } => placement,
        };
        axes_are_orthonormal(p.x_axis(), p.y_axis())
    }

    /// This support, a label's own numbers, on the face's NURBS form `form`, for a reader that
    /// works a surface back out of the form (as SMLib's flat arrays are read) and has `found` that
    /// one, where such a reader needs the label: `found` is missing, or the form does not prove it
    /// ([`Self::proved_on`]: the form lies on it and it evaluates as the form).
    ///
    /// A surface worked back out of its form is good only to the form's rounding over the square
    /// of the arc it shows. A 1.2 degree arc of a tube of radius 13.7 comes back 3e-10 to 5e-10
    /// off the form it was found in, which a body's own check then refuses, and under about 0.3
    /// degrees none is found; a patch of 1.1 by 1.6 degrees of a sphere of radius 35.6 came back
    /// up to 8e-11 off (#31382). The label's numbers are the ones the surface was made with. They
    /// are taken as the record's reader takes a label ([`crate::surface::face_surface`], owner
    /// 22254): where the kernel proves the form on them ([`Self::build`]).
    ///
    /// A sphere's or torus's form can start at another meridian than the label's frame (a face cut
    /// to a part of the sweep keeps the whole surface's frame): where the label does not prove as
    /// it stands, it is tried with its frame turned about its own axis onto the form's first
    /// meridian, where the surface found has its frame too.
    ///
    /// A form can lie on the label and still miss its parametrisation by a little more than
    /// rounding: one cut out of a surface carried far past its source has the source's rounding,
    /// grown, in its weights (a patch of 0.35 degrees, 1.5e-12 off at its middle, where the
    /// sphere found was 2.4e-10 off). Where it proves neither, the label's surface is taken if the
    /// form lies on it and it evaluates nearer the form than `found`.
    ///
    /// `None` where the form proves `found` (the reader keeps `found`, to the last bit) and
    /// where the label gives the reader no surface by the above.
    ///
    /// # Errors
    ///
    /// Those of [`Self::proved_on`]. From the proof of the label only an unported path or a
    /// cancellation ([`SolidError::is_unported_or_cancelled`]): a label its form does not prove
    /// is no surface, as it is none for the record's reader.
    pub fn build_unless_found_stands(
        &self,
        k: &Kernel,
        form: &BSplineSurface,
        found: Option<&Surface>,
    ) -> Result<Option<Surface>> {
        if let Some(found) = found {
            if Self::proved_on(k, found, form)? {
                return Ok(None);
            }
        }
        match self.build(k, form.copy()) {
            Ok(own) => return Ok(Some(own)),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => {}
        }
        let turned = match self.turned_onto(k, form) {
            Ok(Some(turned)) => turned,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(None) | Err(_) => return Ok(None),
        };
        match turned.build(k, form.copy()) {
            Ok(own) => return Ok(Some(own)),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => {}
        }
        // the form proves neither, but lies on the label: the nearer of the two
        let Some(found) = found else {
            return Ok(None);
        };
        if !lies_on_once(k, form, &turned.implicit())? {
            return Ok(None);
        }
        let own = match turned.on_form(k, form, Reading::AboutAxis) {
            Ok(own) => own,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        match (
            evaluation_margin(k, &own, form)?,
            evaluation_margin(k, found, form)?,
        ) {
            (Some(label), Some(fitted)) if label < fitted => Ok(Some(own)),
            _ => Ok(None),
        }
    }

    /// This sphere or torus with its frame turned about its own axis so that x points at
    /// `form`'s first meridian ([`Torus::conventions_on`]); `None` for another kind, or where
    /// the form gives no reading.
    fn turned_onto(&self, k: &Kernel, form: &BSplineSurface) -> Result<Option<Self>> {
        let (placement, major, minor) = match *self {
            Self::Sphere { placement, radius } => (placement, 0.0, radius),
            Self::Torus {
                placement,
                major_radius,
                minor_radius,
            } => (placement, major_radius, minor_radius),
            _ => return Ok(None),
        };
        let Some(read) = Torus::conventions_on(k, &placement, major, minor, form)? else {
            return Ok(None);
        };
        let mut turned = *self;
        if let Self::Sphere { placement: p, .. } | Self::Torus { placement: p, .. } = &mut turned {
            *p = Axis2Placement::new(placement.origin(), read.x, read.y);
        }
        Ok(Some(turned))
    }

    /// The largest ratio, over the form's Greville points, of this support's analytic
    /// surface's distance from `form` to the rounding [`evaluates_as`] derives there (#3185):
    /// at most 1 where [`Self::build`]'s parametrisation test passes. The surface is the one
    /// `build` makes (`form`'s parametrisation, carrying this support's numbers; for a cylinder
    /// or cone the smaller margin of the recognised parametrisation and the one read about the
    /// support's axis, as `build` takes either);
    /// `lies_on` and the placement's axes are not checked here. `None` for a plane, or a
    /// surface the bound does not cover.
    ///
    /// # Errors
    ///
    /// `InvalidInput` where the kernel recognises no surface of this kind in `form`, or
    /// `form` gives a torus no reading about this support's axis; those of the recognisers,
    /// the conversions and the evaluations.
    pub fn parametrisation_margin(&self, k: &Kernel, form: &BSplineSurface) -> Result<Option<f64>> {
        if matches!(self, Self::Plane { .. }) {
            return Ok(None);
        }
        let recognised = self
            .on_form(k, form, Reading::Recognised)
            .and_then(|surface| evaluation_margin(k, &surface, form));
        if !self.reads_about_axis() || matches!(recognised, Ok(Some(m)) if m <= 1.0) {
            return recognised;
        }
        let about = match self.on_form(k, form, Reading::AboutAxis) {
            Ok(surface) => evaluation_margin(k, &surface, form),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return recognised,
        };
        match (recognised, about) {
            (Ok(Some(r)), Ok(Some(a))) => Ok(Some(r.min(a))),
            (Err(_) | Ok(None), Ok(Some(a))) => Ok(Some(a)),
            (recognised, _) => recognised,
        }
    }

    /// The surface of revolution of this support's kind on `form`'s parametrisation, carrying
    /// this support's own numbers and `form` as its NURB ([`Self::build`] after its checks of
    /// the point set, before the parametrisation's). A cylinder, cone or sphere takes the
    /// parametrisation the kernel recognises in `form`; a torus's is read off `form` about
    /// this support's own axis ([`Torus::of_support`]). With [`Reading::AboutAxis`] a sphere is
    /// read about its own centre the same way ([`Sphere::of_support`]), and a cylinder or cone is read off `form` about the support's own axis too ([`cone_conventions_on`],
    /// [`sweep_about`]), with the sweep converter on the support's own circle
    /// ([`own_converter`]).
    fn on_form(&self, k: &Kernel, form: &BSplineSurface, reading: Reading) -> Result<Surface> {
        let form = form.copy();
        // a torus's support says where its axis and its tube are, so its conventions are read
        // off the form about that axis and nothing is fitted. Recognition fits a circle to
        // each meridian, which a tube that shows a short arc does not fix: it finds no torus
        // there, and would leave a support that is right to the last bit nothing to stand on.
        if let Self::Torus {
            placement,
            major_radius,
            minor_radius,
        } = *self
        {
            return Torus::of_support(k, placement, major_radius, minor_radius, &form)?
                .map(Surface::from)
                .ok_or_else(not_form);
        }
        // a sphere's support says where its centre is: read about it, nothing is fitted either
        // (a patch that shows a degree or two does not fix its circles, #31382)
        if let (Reading::AboutAxis, Self::Sphere { placement, radius }) = (reading, *self) {
            return Sphere::of_support(k, placement, radius, &form)?
                .map(Surface::from)
                .ok_or_else(not_form);
        }
        let about = match (reading, *self) {
            (
                Reading::AboutAxis,
                Self::Cylinder { placement, .. } | Self::Cone { placement, .. },
            ) => Some(placement),
            _ => None,
        };
        let mut surface = match about {
            Some(placement) => cone_conventions_on(k, &placement, &form)?.ok_or_else(not_form)?,
            None => recognise(k, self.kind(), &form)?.ok_or_else(not_form)?,
        };
        // Recover the generator's height interval from its actual endpoints. The
        // recogniser supplies the swap and inside-out conventions, but its fitted
        // height datum and span can retain amplified circle-centre rounding.
        let axial_anchors = match (self, surface.kind()) {
            (Self::Cylinder { .. } | Self::Cone { .. }, SurfaceKind::Cone(c)) => {
                let d = form.natural_uv_domain();
                let end = if c.rev.swap_uv {
                    Vec2::new(d.u_max(), d.v_min())
                } else {
                    Vec2::new(d.u_min(), d.v_max())
                };
                let anchor = |uv| -> Result<(Vec3, f64)> {
                    Ok((
                        form.evaluate_point(uv)?,
                        surface.convert_uv_from_nurbs_to_step(k, uv)?.y,
                    ))
                };
                Some([anchor(d.min())?, anchor(end)?])
            }
            _ => None,
        };
        // the recognised surface gives its conventions only (its frame turn, sweep, generator
        // direction and swap), as in `derive`: the kind and the numbers are this support's. The
        // numbers recognition recomputed are not compared with the support's, because it
        // recomputes them from the control points and so reproduces a support's own numbers
        // only to rounding (#2554), and far from the world origin it reads a cylinder as a cone
        // of an angle of rounding -- `lies_on` above and `evaluates_as` below are what prove
        // the two agree. A cylinder or cone takes a recognised cone's, a sphere a sphere's (a
        // torus returned above).
        // this support's own numbers on the recognised parametrisation, which the generator
        // and the sweep converter carry, so that `of` reads the support back unchanged
        // the generator's speed is the semi-angle's, 1/cos (1 for a cylinder; the cone's
        // own check, "Bad Cone GenCurve LineScale"; `Cone::transform_using` keeps it so,
        // #3386). `on_axis_from` takes it from the ratio of the form's heights to the
        // recognised ones, which on a short band far from the origin rounds past 2*EFF_ZERO
        // (#29944, solidcraft#32347); the line keeps its point at the middle of the heights,
        // and `evaluates_as` proves the result.
        let set_gen_line_scale = |c: &mut Cone, speed: f64| {
            if let Some(crate::curve::curve::CurveKind::Line(line)) = c
                .rev
                .gen_curve
                .as_mut()
                .map(crate::curve::curve::Curve::kind_mut)
            {
                let tol = crate::math::EFF_ZERO * (1.0 + line.line_scale());
                if !crate::geom::tol::are_same_to_tol(line.line_scale(), speed, tol) {
                    line.set_line_scale_about_middle(speed);
                }
            }
        };
        match (surface.kind_mut(), *self) {
            (SurfaceKind::Cone(c), Self::Cylinder { placement, radius }) => {
                on_axis_from(
                    k,
                    &mut c.rev,
                    placement,
                    about.is_some().then_some(&form),
                    axial_anchors.ok_or_else(not_form)?,
                )?;
                c.base_radius = radius;
                c.semi_angle_deg = 0.0;
                c.cylinder = true;
                set_gen_line_scale(c, 1.0);
                if about.is_some() {
                    own_converter(k, c, &form)?;
                } else {
                    align_recognised_cylinder_generator(c, &form)?;
                    c.rev.base = form.copy();
                    exact_form_converter(c, &form, false)?;
                }
            }
            (
                SurfaceKind::Cone(c),
                Self::Cone {
                    placement,
                    base_radius,
                    semi_angle_deg,
                },
            ) => {
                on_axis_from(
                    k,
                    &mut c.rev,
                    placement,
                    about.is_some().then_some(&form),
                    axial_anchors.ok_or_else(not_form)?,
                )?;
                c.base_radius = base_radius;
                c.semi_angle_deg = semi_angle_deg;
                set_gen_line_scale(c, 1.0 / det::cos(semi_angle_deg * PI / 180.0));
                if about.is_some() {
                    own_converter(k, c, &form)?;
                } else {
                    c.rev.base = form.copy();
                    exact_form_converter(c, &form, false)?;
                }
            }
            (SurfaceKind::Sphere(sp), Self::Sphere { placement, radius }) => {
                sp.base.position = placement;
                sp.radius = radius;
                sp.base.base = form.copy();
            }
            _ => return Err(not_form()),
        }
        Ok(surface)
    }
}

/// Which parametrisation [`AnalyticSupport::on_form`] carries a support's numbers on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// The one the kernel recognises in the form ([`recognise`]), a torus's read about its
    /// axis.
    Recognised,
    /// For a cylinder, cone or sphere, the one read off the form about the support's own axis.
    AboutAxis,
}

/// [`AnalyticSupport::build`]'s refusal of a surface that is not its form's parametrisation.
fn not_form() -> SolidError {
    SolidError::invalid_input(
        OP_BUILD,
        "a support's analytic surface is not its NURBS form's parametrisation",
    )
}

/// Carry the recognised generator's conventions onto the support's own axis. Its
/// endpoint heights are projected from the form, avoiding a fitted circle centre's
/// axial rounding in either the height datum or span. The original converted heights
/// determine their order for inside-out surfaces. The generator line is reparameterised
/// with the same affine map, keeping its NURBS points and matching the surface interval.
/// With `about_axis` (the form) the sweep's angles are read off the form's end meridians
/// about the same axis ([`sweep_about`]) instead of kept from the recognised circle, and the
/// generator is turned back by the whole quarters of the frame's grid the sweep starts at: it
/// lies at the angle 0 of its frame ([`Cone::new_bounded`]), and [`Cone::make_nurb`] turns it
/// from there to the sweep's start, so a generator left at the first meridian while the sweep
/// starts at that meridian's angle in the support's frame was turned twice (solidcore#3512: a
/// label whose face starts at 180 degrees of its frame got a converter that read the form 180
/// degrees off). A label's own form starts on its frame's quarter grid ([`crate::eval::form`]);
/// a form that does not (the label turned about its axis against it, #2588) keeps the rest of
/// the turn, and `evaluates_as` refuses it, as it refuses a placement off the axis.
fn on_axis_from(
    k: &Kernel,
    rev: &mut crate::surface::surf_of_revolution::SurfOfRevolution,
    placement: Axis2Placement,
    about_axis: Option<&BSplineSurface>,
    anchors: [(Vec3, f64); 2],
) -> Result<()> {
    use crate::curve::curve::CurveKind;
    use crate::geom::extent1d::Extent1d;
    let [(p0, h0), (p1, h1)] = anchors;
    let project = |p: Vec3| (p - placement.origin()).dot(placement.z_axis());
    let (lo, hi) = if h0 < h1 {
        (project(p0), project(p1))
    } else {
        (project(p1), project(p0))
    };
    let d = rev.anal_uv_domain;
    let old_length = d.v_max() - d.v_min();
    let new_length = hi - lo;
    if old_length <= 0.0 || new_length <= 0.0 {
        return Err(not_form());
    }
    let scale = new_length / old_length;
    if !scale.is_finite() || scale <= 0.0 {
        return Err(not_form());
    }
    let offset = lo - scale * d.v_min();
    if !offset.is_finite() {
        return Err(not_form());
    }
    let (u0, u1) = match about_axis {
        Some(form) => sweep_about(&placement, rev.swap_uv, form)?.ok_or_else(not_form)?,
        None => (d.u_min(), d.u_max()),
    };
    // A sweep measured about the stored axis can cross +360 degrees. Use
    // the equivalent interval one turn earlier, preserving its span and
    // meridians. Keep u0 for the generator's quarter-turn correction below.
    let (sweep_lo, sweep_hi) = if about_axis.is_some() && u1 > 360.0 {
        (u0 - 360.0, u1 - 360.0)
    } else {
        (u0, u1)
    };
    rev.anal_uv_domain = Extent2d::from_bounds(sweep_lo, lo, sweep_hi, hi);
    rev.position = placement;
    // the generator stood on the first meridian: `cone_conventions_on` reads its cone with x
    // there and the sweep from `d.u_min()` = 0. That meridian stands at `u0` in the support's
    // frame; the label's own form starts on the frame's quarter grid, so the generator goes
    // back by the whole quarters of `u0` (none for a sweep starting within half a quarter of
    // the x axis), and stands at the support's angle 0 exactly where the form is the label's
    if about_axis.is_some() {
        let quarters = ((u0 - d.u_min()) / 90.0).round();
        rev.gen_curve = Some(rev.create_generator_from_angle(k, -90.0 * quarters)?);
    }
    match rev
        .gen_curve
        .as_mut()
        .map(crate::curve::curve::Curve::kind_mut)
    {
        Some(CurveKind::Line(line)) => {
            let line_scale = line.line_scale() / scale;
            if !line_scale.is_finite() || line_scale == 0.0 {
                return Err(not_form());
            }
            line.set_line_scale(line_scale);
            line.shift_step_parameter(offset);
            line.set_analytic_domain(Extent1d::from_min_max(lo, hi));
            Ok(())
        }
        _ => Err(SolidError::invalid_input(
            OP_BUILD,
            "a recognised cylinder or cone has no generator line",
        )),
    }
}

/// A labelled cylinder carries its form's axial heights, but the recognised generator may
/// still be parallel to a fitted (slightly tilted) cylinder axis. Keeping its midpoint when
/// resetting its speed then retains a translation along the exact axis (SolidCraft #40739).
/// Repair the recognised generator when its STEP or stored NURB endpoints disagree
/// beyond coordinate roundoff. The about-axis reading must retain its residual meridian
/// turn so that a turned label is refused (#2588). This does not change the form or
/// the model's tolerance.
fn align_recognised_cylinder_generator(c: &mut Cone, form: &BSplineSurface) -> Result<()> {
    use crate::curve::curve::CurveKind;
    use crate::curve::line::{BoundedLineOptions, Line};
    let frame = c.rev.position;
    let axis = frame.z_axis();
    let point = frame.origin() + c.base_radius * frame.x_axis();
    let heights = c.rev.anal_uv_domain.v_interval();
    let domain = form.natural_uv_domain();
    let nurb = if c.rev.swap_uv {
        domain.u_interval()
    } else {
        domain.v_interval()
    };
    let Some(CurveKind::Line(line)) = c
        .rev
        .gen_curve
        .as_mut()
        .map(crate::curve::curve::Curve::kind_mut)
    else {
        return Err(not_form());
    };
    let stored = line.canonical();
    let outside = line.base().is_out_of_bounds_enabled();
    // Include the large terms before cancellation in the reconstructed meridian.
    let coordinate_scale = frame.origin().max_dimension() + c.base_radius.abs();
    let mut shifted = false;
    for h in [heights.min(), heights.max()] {
        let actual = stored.point + h * stored.vector;
        let expected = point + h * axis;
        let t = line.convert_t_from_step_to_nurbs(h);
        let rounding = 32.0
            * f64::EPSILON
            * (1.0
                + coordinate_scale
                + actual.max_dimension()
                + expected.max_dimension()
                + h.abs());
        // set_line_scale_about_middle changes the canonical line, not its NURB.
        // Check both, including when a symmetric interval has hidden a datum shift.
        shifted |= (actual - expected).length() > rounding
            || line.base().gw_nurb().is_none()
            || (line.base().evaluate_point(t)? - expected).length() > rounding;
    }
    if shifted {
        let mut aligned = Line::bounded(
            point,
            axis,
            &heights,
            &BoundedLineOptions {
                inside_out: c.inside_out,
                ..BoundedLineOptions::default()
            },
        );
        // The new line has exactly four clamped degree-one knots. The general
        // edit_parameterization deliberately treats nearly equal large parameters
        // as unchanged; here even that shift changes the axial point drop.
        // Install the form interval exactly, without moving the control points.
        if !nurb.min().is_finite() || !nurb.max().is_finite() || nurb.min() >= nurb.max() {
            return Err(not_form());
        }
        let [k0, k1, k2, k3] = aligned.base_mut().get_or_create_gw_nurb()?.knots_mut() else {
            return Err(not_form());
        };
        *k0 = nurb.min();
        *k1 = nurb.min();
        *k2 = nurb.max();
        *k3 = nurb.max();
        aligned.base_mut().set_out_of_bounds_enabled(outside);
        *line = aligned;
    }
    Ok(())
}

/// Not upstream (#3383): install `form` as the NURB of the cone `c`, which already carries a
/// support's numbers on its axis ([`on_axis_from`]), with the sweep converter of the
/// support's own circle. The converter's circle and its NURB are those `c`'s numbers make
/// ([`Cone::make_nurb`]), mapped onto the form's domain ([`Cone::reparameterize`], as the
/// recogniser maps its cone), so it is centred on the support's axis and keeps the circle's
/// own parametrisation; the generator is left as `on_axis_from` set it. Recognition's converter was its fitted circle, off the axis on a
/// short arc; a converter on the form's own rows would take any parametrisation of the
/// sweep as the circle's (a form reparametrised by a Moebius map would prove).
///
/// # Errors
///
/// Those of making and reparameterising the NURB.
fn own_converter(k: &Kernel, c: &mut Cone, form: &BSplineSurface) -> Result<()> {
    // on a copy: reparameterising remaps the generator, which `on_axis_from` has already
    // put on the form's heights
    let mut own = c.clone();
    own.make_nurb(k)?;
    own.reparameterize(k, &form.natural_uv_domain())?;
    c.rev.polar = own.rev.polar;
    c.rev.polar_curve = own.rev.polar_curve;
    c.rev.base = form.copy();
    exact_form_converter(c, form, false)?;
    Ok(())
}

/// Not upstream (#25712, solidcraft#32347 follow-up): `surface`, a reading of a cylinder or
/// cone off `form` whose canonical polar knots do not prove the form ([`evaluates_as`]), with
/// the form's own sweep knots instead, when those prove it. `exact_form_converter` keeps
/// knots that are the canonical ones to `are_same`; a form whose knots lie between that and
/// what [`evaluates_as`] allows (a B-spline cylinder written to 12 digits) is proved here by
/// its own knots, as every reading took them before. `None` for another kind of surface, or
/// when the form's knots do not prove it either.
///
/// # Errors
///
/// Those of [`exact_form_converter`] and [`evaluates_as`].
fn proved_with_form_knots(
    k: &Kernel,
    mut surface: Surface,
    form: &BSplineSurface,
) -> Result<Option<Surface>> {
    let SurfaceKind::Cone(c) = surface.kind_mut() else {
        return Ok(None);
    };
    match exact_form_converter(c, form, true) {
        Ok(true) if evaluates_as(k, &surface, form)? => Ok(Some(surface)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        _ => Ok(None),
    }
}

/// Whether every span of the cone `c`'s sweep converter is the circular arc of the angle the
/// converter measured for it, as [`exact_form_converter`] needs before it changes only the
/// polar circle's knots: a span the table set-up flags exact, or one whose end weights agree
/// (`are_same`) and whose middle weight over them is the cosine of an angle that is half the
/// measured span to the rounding of the circle's points ([`same_point_angles`]).
///
/// Not upstream. The set-up flags a span exact where the middle weight is the cosine of half
/// the span to `are_same` (`set_up_polar_conversion`), but it measures the span from two of the
/// circle's points, each off by the rounding of its coordinates over the radius: a cylinder of
/// radius 0.1 about 1e4 from the origin, written to STEP and read back, has spans of
/// 90 +- 1.2e-9 degrees under weights of exactly cos 45 degrees, a cosine off by up to 8e-12
/// where `are_same` allows 1.7e-12. Its rebuilt polar knots, arc lengths measured from the
/// same points, then kept a drift of up to 7e-12 that the form's knots do not have, past
/// `Surface::assert_valid` Test #7's tolerance, in 4 of 20 placements. The half span is
/// compared because the weight is the cosine of half the span, and each end of the span is
/// one point to that rounding, so half their difference is within one point's.
///
/// # Errors
///
/// Those of reading the polar circle's control polygon.
fn spans_are_arcs(c: &Cone) -> Result<bool> {
    use crate::curve::ellipse::p2::same_point_angles;
    use crate::geom::tol::are_same;
    let polar = &c.rev.polar;
    let exact = &polar.exact_conversion;
    if exact.is_empty() {
        return Ok(false);
    }
    if exact.iter().all(|&e| e) {
        return Ok(true);
    }
    let Some(circle) = c.rev.polar_curve() else {
        return Ok(false);
    };
    let (_, weights) = circle.base.control_polygon()?;
    if polar.angles.len() != exact.len() + 1 || weights.len() != 2 * exact.len() + 1 {
        return Ok(false);
    }
    let scale = circle.position().origin().max_dimension() + circle.radius().abs();
    let span_weights = weights.windows(3).step_by(2);
    let span_angles = polar.angles.windows(2);
    for ((&flagged, w), a) in exact.iter().zip(span_weights).zip(span_angles) {
        if flagged {
            continue;
        }
        let ([w_a, w_b, w_c], [a_0, a_1]) = (w, a) else {
            return Ok(false);
        };
        let cos_half = w_b / w_c;
        if !(are_same(*w_a, *w_c) && cos_half > 0.0 && cos_half <= 1.0) {
            return Ok(false);
        }
        let half_deg = det::acos(cos_half) * 180.0 / PI;
        let measured_half_deg = (a_1 - a_0) / 2.0;
        if !same_point_angles(circle, measured_half_deg, half_deg, scale) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Keep a cylinder or cone's exact canonical polar circle (its control points, weights, frame,
/// angles and exact-conversion flags), updating only its knot vector (the polar circle's NURB,
/// its own polar converter and `c.rev.polar.natural_knots`) to the retained form's clamped
/// double-knot sweep vector when the form has the same span structure with different interior
/// knots (for instance, unequal spacing from `reparam_mult_knots` before draft, #25712, or
/// arc-length rounding drift on a small-radius surface far from the origin, #32347, where the
/// rebuilt polar knots would otherwise drift past `Surface::assert_valid` Test #7's tolerance).
///
/// Because every control point, weight and span angle stays canonical, both a turned support
/// frame (#2588) and a Moebius reparametrisation of a span are still refused by
/// [`evaluates_as`].
///
/// # Errors
///
/// Those of reading the form's sweep knots or constructing the reknotted polar curve.
fn exact_form_converter(c: &mut Cone, form: &BSplineSurface, rounding_too: bool) -> Result<bool> {
    use crate::curve::curve::CurveKind;
    use crate::nurbs::b_spline_surface::SurfParamType;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    if !c.rev.polar.is_polar_conversion_possible() || !spans_are_arcs(c)? {
        return Ok(false);
    }
    let sweep_param = if c.rev.swap_uv {
        SurfParamType::V
    } else {
        SurfParamType::U
    };
    let (knots, mults) = form.knots(sweep_param, None)?;
    // Not upstream (solidcraft#32347 follow-up): unless `rounding_too`, knots that are the
    // canonical ones to `are_same`, the tolerance the polar converter's own check holds them
    // to (`PolarConversion::is_current`), are left canonical. Taking the form's here moved
    // them by a unit in the last place on every cylinder a screw sweep makes (knots of arc
    // length 400 to 2200 apart by 1e-13 to 9e-13), which changed where a later boolean split
    // its proto edges: a box screwed inside a rod a hundred times larger was refused.
    // `proved_with_form_knots` passes `rounding_too` when the canonical knots do not prove the
    // form (#25712), for both readings.
    if knots.len() != c.rev.polar.natural_knots.len()
        || knots == c.rev.polar.natural_knots
        || (!rounding_too
            && knots
                .iter()
                .zip(&c.rev.polar.natural_knots)
                .all(|(&a, &b)| crate::geom::tol::are_same(a, b)))
        || mults.first().copied() != Some(3)
        || mults.last().copied() != Some(3)
        || !mults
            .iter()
            .take(mults.len().saturating_sub(1))
            .skip(1)
            .all(|&m| m == 2)
    {
        return Ok(false);
    }
    let Some(form_nurb) = form.gw_nurb() else {
        return Ok(false);
    };
    let form_full_knots = if c.rev.swap_uv {
        form_nurb.v_knots()
    } else {
        form_nurb.u_knots()
    };
    let Some(CurveKind::Ellipse(circle)) = c
        .rev
        .polar_curve
        .as_mut()
        .map(crate::curve::curve::Curve::kind_mut)
    else {
        return Ok(false);
    };
    let Some(polar_nurb) = circle.base.nurb.as_ref() else {
        return Ok(false);
    };
    if polar_nurb.degree() != 2 || polar_nurb.knots().len() != form_full_knots.len() {
        return Ok(false);
    }
    let reknotted = NurbCurve::new(polar_nurb.cpts().to_vec(), 2, form_full_knots.to_vec())?;
    circle.base.nurb = Some(reknotted);
    if circle.polar.is_polar_conversion_possible()
        && circle.polar.natural_knots.len() == knots.len()
    {
        circle.polar.natural_knots.clone_from(&knots);
    }
    c.rev.polar.natural_knots = knots;
    Ok(true)
}

/// Not upstream (#3383): the sweep interval, in degrees, that a cone or cylinder's `form`
/// spans about `placement`'s axis, measured from `placement`'s x axis towards its y axis
/// (its STEP z: the sweep's NURBS parameter turns counter-clockwise about it, as the
/// recogniser and [`cone_conventions_on`] read a cone). Recognition fits the circle of the
/// form's first sweep row through three of its points, and on a short arc that circle's
/// centre is off the axis by the points' rounding over the square of the arc (2.3e-7 on a 0.1
/// degree arc of radius 1000); the angles it gives the sweep's ends are read about that
/// centre, and the end of that arc came out 2.3e-11 degrees short, 4e-10 along the surface, 30
/// times the rounding the label's proof allows.
///
/// A meridian lies in a half-plane through the axis, so each of its control points has the
/// meridian's angle about it; each end's angle is read at its control point farthest from
/// the axis (`atan2` in the placement's frame). The sweep starts at the form's first
/// meridian, in `(-180, 180]` degrees, and ends its counter-clockwise turn to the last
/// later, at 360 past the start where the two meet (within `SM_EFF_ZERO_SQRT` degrees, as
/// the recogniser closes a sweep). `None` where the form has no net or a meridian lies on the
/// axis.
///
/// # Errors
///
/// Those of the form's control net.
fn sweep_about(
    placement: &Axis2Placement,
    swap_uv: bool,
    form: &BSplineSurface,
) -> Result<Option<(f64, f64)>> {
    use crate::math::EFF_ZERO_SQRT;
    if form.gw_nurb().is_none() {
        return Ok(None);
    }
    let (net, _, _) = euclidean_net(form)?;
    let (origin, x, y, z) = (
        placement.origin(),
        placement.x_axis(),
        placement.y_axis(),
        placement.z_axis(),
    );
    // a meridian's angle about the axis, at its control point farthest from it, in degrees
    let angle = |column: &mut dyn Iterator<Item = Vec3>| -> Option<f64> {
        let r = column
            .map(|p| {
                let s = p - origin;
                s - z * s.dot(z)
            })
            .max_by(|a, b| a.length().total_cmp(&b.length()))?;
        (r.length() > 0.0).then(|| det::atan2(r.dot(y), r.dot(x)) * 180.0 / PI)
    };
    let meridian = |end: bool| -> Option<f64> {
        if swap_uv {
            angle(&mut net.iter().filter_map(|row| {
                if end {
                    row.last().copied()
                } else {
                    row.first().copied()
                }
            }))
        } else {
            let column = if end { net.last() } else { net.first() }?;
            angle(&mut column.iter().copied())
        }
    };
    let (Some(start), Some(end)) = (meridian(false), meridian(true)) else {
        return Ok(None);
    };
    let mut sweep = end - start;
    if sweep.abs() < EFF_ZERO_SQRT {
        sweep = 360.0;
    } else if sweep < 0.0 {
        sweep += 360.0;
    }
    Ok(Some((start, start + sweep)))
}

/// Not upstream (#3381, #3383): the cone with the conventions `form` has about `placement`'s
/// axis, for [`AnalyticSupport::on_form`] to carry a cylinder or cone support's numbers on
/// where the parametrisation the recogniser ([`Cone::is_nurb_surface_cone`]) gives does not
/// prove them, or it finds none. The
/// recogniser fits a circle through three points of each end row and refuses where the fits
/// disagree past its tolerances; on a short arc the fitted centres are off by the points'
/// rounding over the square of the arc, and on a plane off the coordinate axes that is
/// enough for it to find no cone in the wall of an extruded arc. The support's axis needs no
/// fit. The conventions are the recogniser's, read off the control net:
///
/// - **Swap:** the sweep runs along v where the form is of degree 1 in u.
/// - **Inside out:** the end rows (iso curves at the ends of the linear direction) are
///   circles about the axis; the NURBS's linear direction runs from the first to the last
///   along the axis or against it, and its sweep turns about the axis one way or the other
///   (read at the first two control points of the end row farther from the axis, which a
///   rational quadratic arc's span of under 180 degrees keeps on its own side; a cone's apex
///   row, on the axis, shows no turn). The cone is inside out where the two
///   disagree, and its STEP z is then against the linear direction, so that the sweep always
///   turns counter-clockwise about it.
/// - **Frame and sweep:** x is the first meridian's direction from the axis (each meridian's
///   control points share its angle about the axis; it is read at the farthest), y is z
///   cross x, and the sweep runs from 0 to the last meridian's angle about z (360 where the
///   two meridians meet). The origin is the first end circle's centre in the STEP sense (the
///   last row's for an inside-out cone), the radii and the height the end rows' distances
///   from and along the axis.
///
/// Nothing is proved here: the caller proves the support's numbers on the result
/// ([`AnalyticSupport::build`]). `None` where the form is not rational of degree 1 by 2, both
/// end rows lie on the axis, or the rows do not stand apart along the axis.
///
/// # Errors
///
/// Those of the form's control net; from reparameterising the cone onto the form's domain
/// only an unported path or a cancellation (any other failure is `None`).
fn cone_conventions_on(
    k: &Kernel,
    placement: &Axis2Placement,
    form: &BSplineSurface,
) -> Result<Option<Surface>> {
    use crate::math::EFF_ZERO_SQRT;
    let (deg_u, deg_v) = (
        form.degree(crate::nurbs::b_spline_surface::SurfParamType::U),
        form.degree(crate::nurbs::b_spline_surface::SurfParamType::V),
    );
    if deg_u + deg_v != 3 || deg_u.min(deg_v) != 1 || !form.is_rational() {
        return Ok(None);
    }
    let swap_uv = deg_u == 1;
    let (net, _, _) = euclidean_net(form)?;
    // the net as rows along the sweep, from the first end of the linear direction to its last
    let rows: Vec<Vec<Vec3>> = if swap_uv {
        net
    } else {
        let width = net.first().map_or(0, Vec::len);
        (0..width)
            .map(|j| {
                net.iter()
                    .filter_map(|column| column.get(j).copied())
                    .collect()
            })
            .collect()
    };
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return Ok(None);
    };
    let (o, z) = (placement.origin(), placement.z_axis());
    let height_of = |p: Vec3| (p - o).dot(z);
    let radial = |p: Vec3| {
        let s = p - o;
        s - z * s.dot(z)
    };
    let (Some(&f0), Some(&f1), Some(&l0), Some(&l1)) =
        (first.first(), first.get(1), last.first(), last.get(1))
    else {
        return Ok(None);
    };
    let (h_first, h_last) = (height_of(f0), height_of(l0));
    let height = (h_last - h_first).abs();
    if height.is_nan() || height < EFF_ZERO_SQRT {
        return Ok(None);
    }
    let along = if h_last > h_first { 1.0 } else { -1.0 };
    // on the end row farther from the axis: a cone's apex row lies on it (a drill point)
    let turn = if radial(f0).length() >= radial(l0).length() {
        radial(f0).cross(radial(f1)).dot(z)
    } else {
        radial(l0).cross(radial(l1)).dot(z)
    };
    if turn == 0.0 || !turn.is_finite() {
        return Ok(None);
    }
    let turns = if turn > 0.0 { 1.0 } else { -1.0 };
    let inside_out = along * turns < 0.0;
    // the STEP z: the way the sweep turns counter-clockwise
    let step_z = z * turns;
    // a meridian's direction from the axis, at its control point farthest from it
    let meridian = |end: bool| -> Option<Vec3> {
        rows.iter()
            .filter_map(|row| if end { row.last() } else { row.first() })
            .map(|&p| radial(p))
            .max_by(|a, b| a.length().total_cmp(&b.length()))
            .and_then(|r| r.unitize().ok())
    };
    let (Some(x), Some(end)) = (meridian(false), meridian(true)) else {
        return Ok(None);
    };
    let y = step_z.cross(x);
    let mut sweep = det::atan2(end.dot(y), end.dot(x)) * 180.0 / PI;
    if sweep.abs() < EFF_ZERO_SQRT {
        sweep = 360.0;
    } else if sweep < 0.0 {
        sweep += 360.0;
    }
    let centre = |h: f64| o + z * h;
    let (r_first, r_last) = (radial(f0).length(), radial(l0).length());
    let (origin, bot, top) = if inside_out {
        (centre(h_last), r_last, r_first)
    } else {
        (centre(h_first), r_first, r_last)
    };
    let mut cone = Cone::new_bounded(
        origin, x, y, bot, top, 0.0, sweep, height, swap_uv, inside_out, false,
    );
    match cone.reparameterize(k, &form.natural_uv_domain()) {
        Ok(()) => Ok(Some(Surface::from(cone))),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The cylinder, cone, sphere or torus of kind `kind` the kernel recognises in `form`
/// (`Cone::IsNurbSurfaceCone`, `SmSphere::IsNurbSurfaceSphere`,
/// `SmTorus::IsNurbSurfaceTorus`, as `CopyAndAddAnalytics` and the blends' quadrics read
/// them): on the form's frame, sweep and generator ranges and swap. A cone of no angle is
/// a cylinder for the cylinder kind. `None` for none (the recognisers' statuses that find
/// none included).
///
/// # Errors
///
/// [`SolidError::Unported`] and cancellation from the recognisers.
fn recognise(k: &Kernel, kind: SupportKind, form: &BSplineSurface) -> Result<Option<Surface>> {
    let none_on_status = |r: Result<Option<Surface>>| match r {
        Err(
            e @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }),
        ) => Err(e),
        Err(_) => Ok(None),
        Ok(s) => Ok(s),
    };
    match kind {
        SupportKind::Plane => Ok(None),
        SupportKind::Cylinder | SupportKind::Cone => {
            none_on_status(Cone::is_nurb_surface_cone(k, form, 1.0).map(|c| {
                c.map(|mut c| {
                    if kind == SupportKind::Cylinder && c.semi_angle_deg == 0.0 {
                        c.cylinder = true;
                    }
                    Surface::from(c)
                })
            }))
        }
        SupportKind::Sphere => none_on_status(
            Sphere::is_nurb_surface_sphere(k, form, 1.0).map(|s| s.map(Surface::from)),
        ),
        SupportKind::Torus => {
            none_on_status(Torus::is_nurb_surface_torus(k, form, 1.0).map(|t| t.map(Surface::from)))
        }
    }
}

/// Whether `surface` evaluates as `form` at the form's Greville parameters (each control
/// point's): at each, the analytic surface's point and the form's agree within the bound
/// [`Rounding::at`] derives for that point, term by term below. The analytic side is the
/// **STEP** evaluation of the converted parameters ([`Surface::convert_uv_from_nurbs_to_step`]
/// and [`Surface::evaluate_step_point`]), which a cone, sphere, torus and surface of
/// revolution compute from their placement, radii, semi-angle and generator.
/// [`Surface::evaluate_point`] would not do: a sphere, a torus and a surface of revolution
/// take it from their NURBS base, and that base is the `form` the caller has just installed,
/// so it would compare the form with itself and read nothing of what the caller imposed
/// (#2588).
///
/// What the bound forgives and what it tests (#3185): it forgives the rounding of both
/// evaluations and of the two parameter conversions, nothing else. It does not forgive the
/// label's frame turned about the axis against the converter's, its axis, origin or radii,
/// a form whose parameter is not the analytic surface's (a reparametrised arc), nor the
/// form's distance from the analytic surface: those are what the comparison proves.
///
/// `u` is the unit roundoff, `gamma_n = n u / (1 - n u)`. Stated assumption: the libm
/// `sin`, `cos`, `tan` and `atan2` are within one ulp (relative `2 u`).
///
/// 1. **The form** (`Surface::eval`, Cox-de Boor then two blends): each basis value is a
///    nonnegative combination over `p` levels of at most 6 operations (two knot differences,
///    a sum, a division, a product and a sum), so relative `gamma_6p`; the blends sum
///    `q + 1` then `p + 1` products. With positive weights the homogeneous point's error is
///    at most `gamma_(7 (p + q) + 4) W size` and the weight's `gamma_(7 (p + q) + 4) W`, so
///    the Euclidean point's, after the division, `E_form = (2 gamma_(7 (p + q) + 4) + u)
///    size` (`gamma_(7 (p + q) + 4) size` when polynomial), `size` the net's largest point.
/// 2. **The STEP point**, `O + m (cos u X + sin u Y) + h Z`, `m` and `h` the generator's
///    radial and axial parts (the torus `R + r cos v`, `r sin v`; the sphere `r cos v`,
///    `r sin v`; the cone `r0 + v tan a`, `v`). An angle `x` in degrees goes to radians in
///    two operations of the rounded `PI`: `gamma_3 |x|`; with one ulp of the cosine and sine,
///    each is off by `dc(x) = 2 u + gamma_3 |x|`. Per coordinate (unit axes) the error is at
///    most `gamma_3 (|O| + M + H) + M (gamma_2 + 2 dc(u)) + dm + dh`, `M`, `H` the sizes of
///    `m`, `h` and `dm`, `dh` their errors: the torus `gamma_3 (R + r) + 2 r dc(v)`, the
///    sphere `gamma_1 r + 2 r dc(v)`, the cone `gamma_2 (|r0| + |v t|) + |v| dt` (`dt =
///    (1 + t^2) gamma_3 |a| + 2 u |t|` for the tangent of the half angle `a`); a general
///    surface of revolution rotates its generator's point `G` (a B-spline: item 1's bound of
///    its own net, `E_gen`) about the axis, `gamma_8 (|O| + 3 D) + 2 D dc(u) + E_gen`, `D`
///    the net's reach from `O`. `E_step` is `sqrt 3` times the coordinate bound.
/// 3. **The generator's parameter**: a circle (torus, sphere) inverts its NURBS point by
///    `atan2` about its centre `c`: at its radius `r` the error is that point's (`E_form`)
///    plus `gamma_4 (size + |c|)` and `gamma_4 r |v|` of the angle's own rounding; a line
///    (cone) maps it affinely in 6 operations, `gamma_6 2 (|v0| + |v1|)` along the axis and
///    its slope, times `1 + |t|`; a B-spline generator's parameter is its NURBS's (none).
/// 4. **The sweep's parameter**: the polar converter evaluates its circle's NURBS at the
///    parameter (item 1's bound of that NURBS's own net, `E_polar`) and inverts the point by
///    `atan2` about the circle's centre `c` in its frame: at the circle's radius `rc` the
///    angle is off by `(E_polar + gamma_4 (rc + 2 |c|)) / rc`, plus `gamma_4 |s|` of the
///    angle's own rounding and the degrees' period (`gamma_1 2 pi`), times the STEP point's
///    distance from that axis (the lever). The converter's ends are its domain's, which
///    recognition takes from the form's own end meridians (#3199), so they are the inverted
///    ends to the same rounding.
///
/// A surface of another kind, or a general surface of revolution whose generator is not a
/// B-spline, has no bound here and is not proved.
///
/// # Errors
///
/// Those of the parameter conversion and the evaluations and of the form's knots.
fn evaluates_as(k: &Kernel, surface: &Surface, form: &BSplineSurface) -> Result<bool> {
    Ok(evaluation_margin(k, surface, form)?.is_some_and(|m| m <= 1.0))
}

/// Not upstream (#22596 follow-up): the cone `found` that a reader recognised in `form`, with
/// its own placement, radius, semi-angle, sweep and generator heights, carrying `form` itself
/// as its NURB, where it evaluates as `form` at the form's own parameters ([`evaluates_as`]).
/// `None` for a surface that is not a cone, or that does not so evaluate.
///
/// [`AnalyticSupport::build`] on the same form keeps those numbers too, but reads the
/// generator's heights again off the form's ends, which gives them back only to rounding
/// (`1.0` for a recognised `1.0000000000000018`, `-2.8e-45` for `0`, #20931). A reader that
/// keeps the recognised cone where the two differ in nothing else then wrote the cone's own
/// NURB, made again from its numbers, and read a cone a few units in the last place away the
/// next time: a body that went through the record after every feature met all its cones as
/// new ones and checked them again (each chamfer of a circular pattern re-checked every
/// earlier copy's cones). Carried on the written form, the cone writes that form again, so
/// the next read recognises the same cone.
///
/// # Errors
///
/// Those of the form's knots and of [`evaluates_as`].
pub fn found_cone_on_form(
    k: &Kernel,
    found: &Surface,
    form: &BSplineSurface,
) -> Result<Option<Surface>> {
    let mut kept = found.clone();
    let SurfaceKind::Cone(c) = kept.kind_mut() else {
        return Ok(None);
    };
    c.rev.base = form.copy();
    exact_form_converter(c, form, false)?;
    Ok(evaluates_as(k, &kept, form)?.then_some(kept))
}

/// [`evaluates_as`]'s ratio of distance to bound between the analytic surface's STEP point
/// at `step_uv` and the point `f` a caller says the form `form` has there (infinite for a
/// distance that is not a number): at most 1 where the two agree within the rounding
/// [`evaluates_as`] derives at that STEP parameter. `None` for a surface the bound does not
/// cover. A certificate of one parameter pair, for checking an evaluation or a conversion
/// a caller made (`f` the form's point at the NURB parameter the conversion pairs with
/// `step_uv`).
///
/// # Errors
///
/// Those of the STEP evaluation and of the form's net.
pub fn evaluation_ratio_of(
    k: &Kernel,
    surface: &Surface,
    form: &BSplineSurface,
    step_uv: Vec2,
    f: Vec3,
) -> Result<Option<f64>> {
    let (net, p, q) = euclidean_net(form)?;
    let size = net.iter().flatten().fold(0.0_f64, |a, x| a.max(x.length()));
    let Some(r) = Rounding::of(surface, form.is_rational(), p, q, size, &net)? else {
        return Ok(None);
    };
    let s = surface.evaluate_step_point(k, step_uv)?;
    let ratio = (s - f).length() / r.at(step_uv, s, f);
    Ok(Some(if ratio.is_nan() { f64::INFINITY } else { ratio }))
}

/// [`evaluates_as`]'s largest ratio of distance to bound over the Greville points (infinite
/// for a distance that is not a number); `None` for a surface the bound does not cover.
fn evaluation_margin(k: &Kernel, surface: &Surface, form: &BSplineSurface) -> Result<Option<f64>> {
    let (net, p, q) = euclidean_net(form)?;
    let size = net.iter().flatten().fold(0.0_f64, |a, x| a.max(x.length()));
    let Some(r) = Rounding::of(surface, form.is_rational(), p, q, size, &net)? else {
        return Ok(None);
    };
    let mut worst = 0.0_f64;
    for u in greville(form, true)? {
        for v in greville(form, false)? {
            let uv = Vec2::new(u, v);
            let step_uv = surface.convert_uv_from_nurbs_to_step(k, uv)?;
            let s = surface.evaluate_step_point(k, step_uv)?;
            let f = form.evaluate_point(uv)?;
            let ratio = (s - f).length() / r.at(step_uv, s, f);
            worst = if ratio.is_nan() {
                f64::INFINITY
            } else {
                worst.max(ratio)
            };
        }
    }
    Ok(Some(worst))
}

/// A surface of revolution's generator, for [`Rounding`]'s item 2 and 3.
#[derive(Debug, Clone, Copy)]
enum Generator {
    /// `R + r cos v`, `r sin v` about the circle of centre `c`.
    Torus { major: f64, minor: f64, c: f64 },
    /// `r cos v`, `r sin v` about the circle of centre `c`.
    Sphere { radius: f64, c: f64 },
    /// `r0 + v t`, `v` (the half angle `a` in radians), its STEP `v` over `[v0, v1]`.
    Cone {
        r0: f64,
        t: f64,
        a: f64,
        v0: f64,
        v1: f64,
    },
    /// A B-spline generator, its own evaluation's bound.
    Spline { e_gen: f64 },
}

/// The pieces of [`evaluates_as`]'s bound that do not depend on the point.
#[derive(Debug, Clone, Copy)]
struct Rounding {
    e_form: f64,
    origin: Vec3,
    /// The net's reach from the origin.
    reach: f64,
    generator: Generator,
    /// The sweep converter's circle: centre, axes.
    polar: (Vec3, Vec3, Vec3, f64, f64),
}

/// `|v|`'s largest coordinate.
fn max_coord(v: Vec3) -> f64 {
    v.x.abs().max(v.y.abs()).max(v.z.abs())
}

/// A rational (or polynomial) evaluation's bound of degrees summing to `n` over points of
/// size `size` ([`evaluates_as`] item 1).
fn eval_bound(rational: bool, n: usize, size: f64) -> f64 {
    let g = gamma(7 * n + 4);
    if rational {
        (2.0 * g + crate::nurbs::math::UNIT) * size
    } else {
        g * size
    }
}

impl Rounding {
    /// The bound's data for `surface` (a cone, sphere, torus or surface of revolution with a
    /// B-spline generator) on its form of degrees `(p, q)`, net `net`; `None` for any other.
    fn of(
        surface: &Surface,
        rational: bool,
        p: usize,
        q: usize,
        size: f64,
        net: &[Vec<Vec3>],
    ) -> Result<Option<Self>> {
        use crate::curve::curve::CurveKind;
        let e_form = eval_bound(rational, p + q, size);
        let circle_centre = |rev: &crate::surface::surf_of_revolution::SurfOfRevolution| match rev
            .gen_curve
            .as_ref()
            .map(crate::curve::curve::Curve::kind)
        {
            Some(CurveKind::Ellipse(e)) => Some(e.position.origin().length()),
            _ => None,
        };
        let (rev, generator) = match surface.kind() {
            SurfaceKind::Torus(t) => {
                let Some(c) = circle_centre(&t.base) else {
                    return Ok(None);
                };
                (
                    &t.base,
                    Generator::Torus {
                        major: t.major_radius,
                        minor: t.minor_radius,
                        c,
                    },
                )
            }
            SurfaceKind::Sphere(sp) => {
                let Some(c) = circle_centre(&sp.base) else {
                    return Ok(None);
                };
                (
                    &sp.base,
                    Generator::Sphere {
                        radius: sp.radius,
                        c,
                    },
                )
            }
            SurfaceKind::Cone(c) => {
                let a = c.semi_angle_deg * PI / 180.0;
                let d = c.rev.anal_uv_domain;
                (
                    &c.rev,
                    Generator::Cone {
                        r0: c.base_radius,
                        t: c.tan_semi_angle(),
                        a,
                        v0: d.v_min(),
                        v1: d.v_max(),
                    },
                )
            }
            SurfaceKind::SurfOfRevolution(rev) => {
                let Some(CurveKind::BSpline(g)) =
                    rev.gen_curve.as_ref().map(crate::curve::curve::Curve::kind)
                else {
                    return Ok(None);
                };
                let pts = g.control_points()?;
                let gsize = pts.iter().fold(0.0_f64, |m, c| {
                    let w = if c.w == NOW { 1.0 } else { c.w };
                    m.max((Vec3::new(c.x, c.y, c.z) * (1.0 / w)).length())
                });
                let rational = pts.iter().any(|c| c.w != NOW);
                (
                    &**rev,
                    Generator::Spline {
                        e_gen: eval_bound(rational, g.degree()?, gsize),
                    },
                )
            }
            _ => return Ok(None),
        };
        let Some(pc) = rev.polar_curve() else {
            return Ok(None);
        };
        let e_polar = {
            let pts = pc.base().control_points()?;
            let psize = pts.iter().fold(0.0_f64, |m, c| {
                let w = if c.w == NOW { 1.0 } else { c.w };
                m.max((Vec3::new(c.x, c.y, c.z) * (1.0 / w)).length())
            });
            eval_bound(pts.iter().any(|c| c.w != NOW), pc.base().degree()?, psize)
        };
        let origin = rev.position.origin();
        let reach = net
            .iter()
            .flatten()
            .fold(0.0_f64, |m, x| m.max((*x - origin).length()));
        Ok(Some(Self {
            e_form,
            origin,
            reach,
            generator,
            polar: (
                pc.position.origin(),
                pc.position.x_axis(),
                pc.position.y_axis(),
                pc.radius_x,
                e_polar,
            ),
        }))
    }

    /// The bound at the STEP parameters `step` (degrees, and the generator's), the STEP
    /// point `s` and the form's point `f` ([`evaluates_as`] items 1 to 4).
    fn at(&self, step: Vec2, s: Vec3, f: Vec3) -> f64 {
        let u = crate::nurbs::math::UNIT;
        let rad = |deg: f64| deg * PI / 180.0;
        let dc = |deg: f64| 2.0 * u + gamma(3) * rad(deg).abs();
        let o = max_coord(self.origin);
        let size_f = f.length();
        // item 2 (per coordinate) and item 3 (as a length)
        let (coord, generator) = match self.generator {
            Generator::Torus { major, minor, c } => {
                let (m, h) = (major + minor, minor);
                let dm = gamma(3) * (major + minor) + 2.0 * minor * dc(step.y);
                let dh = gamma(1) * minor + 2.0 * minor * dc(step.y);
                (
                    gamma(3) * (o + m + h) + m * (gamma(2) + 2.0 * dc(step.x)) + dm + dh,
                    self.e_form + gamma(4) * (size_f + c) + gamma(4) * minor * rad(step.y).abs(),
                )
            }
            Generator::Sphere { radius, c } => {
                let dm = gamma(1) * radius + 2.0 * radius * dc(step.y);
                (
                    gamma(3) * (o + 2.0 * radius)
                        + radius * (gamma(2) + 2.0 * dc(step.x))
                        + 2.0 * dm,
                    self.e_form + gamma(4) * (size_f + c) + gamma(4) * radius * rad(step.y).abs(),
                )
            }
            Generator::Cone { r0, t, a, v0, v1 } => {
                let v = step.y;
                let m = r0.abs() + (v * t).abs();
                let dt = (1.0 + t * t) * gamma(3) * a.abs() + 2.0 * u * t.abs();
                let dm = gamma(2) * m + v.abs() * dt;
                (
                    gamma(3) * (o + m + v.abs()) + m * (gamma(2) + 2.0 * dc(step.x)) + dm,
                    gamma(6) * 2.0 * (v0.abs() + v1.abs()) * (1.0 + t.abs()),
                )
            }
            Generator::Spline { e_gen } => (
                gamma(8) * (o + 3.0 * self.reach) + 2.0 * self.reach * dc(step.x) + e_gen,
                0.0,
            ),
        };
        let e_step = 3.0_f64.sqrt() * coord;
        // item 4: the polar converter's inversion of its own circle's point
        let (c, x, y, rc, e_polar) = self.polar;
        let z = x.cross(y);
        let along = |v: Vec3| v - z * v.dot(z);
        let lever = along(s - c).length();
        let sweep = if rc > 0.0 {
            lever
                * ((e_polar + gamma(4) * (rc + 2.0 * c.length())) / rc
                    + gamma(4) * rad(step.x).abs()
                    + gamma(1) * 2.0 * PI)
        } else {
            // a circle of no radius has no angle: any, at the STEP point's lever
            lever * PI
        };
        self.e_form + e_step + generator + sweep
    }
}

const OP_DERIVE: &str = "surface::implicit::AnalyticSupport::derive";

/// The analytic kind of a support, without its parameters (#2388: a record's label beside
/// the support's NURBS form, which is the support's one geometric truth).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportKind {
    /// A plane.
    Plane,
    /// A cylinder.
    Cylinder,
    /// A cone.
    Cone,
    /// A sphere.
    Sphere,
    /// A torus.
    Torus,
}

/// A NURBS surface's control points, Euclidean, `[i along u][j along v]`, with its
/// degrees.
fn euclidean_net(form: &BSplineSurface) -> Result<(Vec<Vec<Vec3>>, usize, usize)> {
    use crate::nurbs::b_spline_surface::SurfParamType;
    let (nu, nv, cps) = form.control_points()?;
    let mut net = vec![Vec::new(); nu];
    for (i, row) in net.iter_mut().enumerate() {
        for j in 0..nv {
            let c = cps.get(i * nv + j).ok_or_else(|| {
                SolidError::surface(
                    OP_DERIVE,
                    SurfaceFailure::Defect {
                        why: "the net has no control point (i, j) with i < nu and j < nv, though `control_points` returns the (n + 1)(m + 1) points of the net's rows, each of which holds m + 1 points by `srf_basic::Surface`'s invariant",
                    },
                )
            })?;
            let w = if c.w == NOW { 1.0 } else { c.w };
            // a net in the XY plane stores no Z: it is 0, as the residual reads it (#30695 review)
            let z = if c.z == NOZ { 0.0 } else { c.z };
            row.push(Vec3::new(c.x, c.y, z) * (1.0 / w));
        }
    }
    Ok((
        net,
        form.degree(SurfParamType::U),
        form.degree(SurfParamType::V),
    ))
}

/// `form` with its straight direction at degree 1, where it is written at a higher one: a single
/// span whose homogeneous control points stand evenly between their row's ends, to the rounding of
/// raising the degree (The NURBS Book, section 5.5), beside a direction of degree 2. The points and
/// their parameters are the same. `None` where no direction is so written.
fn with_straight_rulings(form: &BSplineSurface) -> Option<BSplineSurface> {
    use crate::nurbs::b_spline_surface::SurfParamType::{U, V};
    use crate::nurbs::math::CPoint;
    let (nu, nv, cps) = form.control_points().ok()?;
    let at = |i: usize, j: usize| cps.get(i.checked_mul(nv)?.checked_add(j)?).copied();
    let plain = |c: CPoint| {
        let z = if c.z == NOZ { 0.0 } else { c.z };
        [c.x, c.y, z, if c.w == NOW { 1.0 } else { c.w }]
    };
    // the points `first` to `last` over a span of degree `degree`: is `point(i)` at i / degree?
    let even = |degree: usize, point: &dyn Fn(usize) -> Option<CPoint>| -> Option<bool> {
        let (first, last) = (plain(point(0)?), plain(point(degree)?));
        for i in 1..degree {
            let t = i as f64 / degree as f64;
            for ((p, a), b) in plain(point(i)?).into_iter().zip(first).zip(last) {
                let off = (p - (a * (1.0 - t) + b * t)).abs();
                if off.is_nan() || off > gamma(8) * (a.abs() + b.abs()) {
                    return Some(false);
                }
            }
        }
        Some(true)
    };
    let every = |rows: usize, degree: usize, point: &dyn Fn(usize, usize) -> Option<CPoint>| {
        (0..rows).all(|r| even(degree, &|i| point(r, i)) == Some(true))
    };
    let (p, q) = (form.degree(U), form.degree(V));
    let full = |param| -> Option<Vec<f64>> {
        let (knots, times) = form.knots(param, None).ok()?;
        let repeated = knots.iter().zip(times);
        Some(
            repeated
                .flat_map(|(t, n)| std::iter::repeat_n(*t, n))
                .collect(),
        )
    };
    let ends = |knots: &[f64]| {
        Some([
            *knots.first()?,
            *knots.first()?,
            *knots.last()?,
            *knots.last()?,
        ])
    };
    let (u, v) = (full(U)?, full(V)?);
    if q > 1 && nv == q + 1 && p == 2 && every(nu, q, &at) {
        let net: Vec<Vec<CPoint>> = (0..nu)
            .map(|i| Some(vec![at(i, 0)?, at(i, q)?]))
            .collect::<Option<_>>()?;
        let (n, r) = (nu.checked_sub(1)?, u.len().checked_sub(1)?);
        return BSplineSurface::from_data(n, 1, p, 1, r, 3, &net, &u, &ends(&v)?).ok();
    }
    if p > 1 && nu == p + 1 && q == 2 && every(nv, p, &|j, i| at(i, j)) {
        let row = |i: usize| (0..nv).map(|j| at(i, j)).collect::<Option<Vec<_>>>();
        let net = [row(0)?, row(p)?];
        let (m, s) = (nv.checked_sub(1)?, v.len().checked_sub(1)?);
        return BSplineSurface::from_data(1, m, 1, q, 3, s, &net, &ends(&u)?, &v).ok();
    }
    None
}

/// The circle of a rational quadratic arc from its control triangle `p0`, `p1`, `p2` (its
/// ends and its tangents' intersection): its centre and radius together from the endpoint
/// tangent and the chord, its plane's normal, and the triangle's doubled area, which says how
/// well the triangle fixes that plane (The NURBS Book, section 7.3). `None` for a degenerate
/// triangle.
fn control_circle(p0: Vec3, p1: Vec3, p2: Vec3) -> Option<(Vec3, f64, Vec3, f64)> {
    let leg = p1 - p0;
    let chord = p2 - p0;
    let tangent = leg.unitize().ok()?;
    let across = chord.unitize().ok()?;
    let normal = leg.cross(chord).unitize().ok()?;
    let radius = leg.length() * tangent.dot(across) / tangent.cross(across).length();
    let centre = p0 + normal.cross(tangent) * radius;
    (radius.is_finite() && radius > 0.0).then_some((
        centre,
        radius,
        normal,
        leg.cross(chord).length(),
    ))
}

/// The centre, CCW sweep axis and doubled control-triangle area of a rational quadratic
/// Bezier arc `(p0, w0), (p1, w1), (p2, w2)` (Euclidean points and weights). Wide spans
/// (`sin α >= 0.25`, about 15° and above) read the centre from the endpoint tangent and
/// project it onto the chord's perpendicular bisector; shallow spans read it from the chord
/// and the projective invariant `cos α = w1 / √(w0 w2)` (The NURBS Book, §7.3 and §7.5),
/// which stays exact under arbitrary knot insertion or weight scaling. The axis follows the
/// arc's traversal from `p0` to `p2` (reversing `leg × chord` when `w1` opposes `w0`, a
/// complementary span past 180°). `None` for a degenerate triangle or non-finite numbers.
fn bezier_arc_circle(
    (p0, w0): (Vec3, f64),
    (p1, w1): (Vec3, f64),
    (p2, w2): (Vec3, f64),
) -> Option<(Vec3, Vec3, f64)> {
    if !(w0 * w2 > 0.0 && w1.is_finite() && w1 != 0.0) {
        return None;
    }
    let leg = p1 - p0;
    let chord = p2 - p0;
    let cross = leg.cross(chord);
    let area = cross.length();
    let tangent = leg.unitize().ok()?;
    let across = chord.unitize().ok()?;
    let normal = cross.unitize().ok()?;
    let sine = tangent.cross(across).length();
    let mid = (p0 + p2) * 0.5;
    let bisector = normal.cross(across);
    let (centre, radius) = if sine >= 0.25 {
        let radius = leg.length() * tangent.dot(across) / sine;
        let raw = p0 + normal.cross(tangent) * radius;
        let centre = mid + bisector * (raw - mid).dot(bisector);
        (centre, radius)
    } else {
        let cos_half = w1 / (w0 * w2).sqrt();
        let sin_half = ((1.0 - cos_half) * (1.0 + cos_half)).sqrt();
        if !(sin_half.is_finite() && sin_half > 0.0) {
            return None;
        }
        let radius = chord.length() / (2.0 * sin_half);
        let centre = mid + bisector * (radius * cos_half.abs());
        (centre, radius)
    };
    let finite = [centre, normal]
        .iter()
        .all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite());
    if !finite || !radius.is_finite() || radius <= 0.0 || !area.is_finite() || area <= 0.0 {
        return None;
    }
    let axis = if w1 * w0 < 0.0 { -normal } else { normal };
    Some((centre, axis, area))
}

/// The Greville abscissae of a NURBS surface along u (`along_u`) or v: each control
/// point's average of its `degree` inner knots.
fn greville(form: &BSplineSurface, along_u: bool) -> Result<Vec<f64>> {
    use crate::nurbs::b_spline_surface::SurfParamType;
    let dir = if along_u {
        SurfParamType::U
    } else {
        SurfParamType::V
    };
    let p = form.degree(dir);
    let (knots, mults) = form.knots(dir, None)?;
    let mut full = Vec::new();
    for (&k, &m) in knots.iter().zip(&mults) {
        full.extend(std::iter::repeat_n(k, m));
    }
    let n = full.len().saturating_sub(p + 1);
    #[allow(clippy::cast_precision_loss)]
    let pf = p as f64;
    Ok((0..n)
        .map(|i| full.iter().skip(i + 1).take(p).sum::<f64>() / pf)
        .collect())
}

/// Whether `form` reproduces the affine plane parametrisation `(placement, uv_scale)`:
/// equal weights (or none), and each control point matching `origin + x * (u * su) + y * (v * sv)`
/// at its Greville parameters within rounding at the net's coordinate scale.
fn plane_matches_form(
    form: &BSplineSurface,
    net: &[Vec<Vec3>],
    p: usize,
    q: usize,
    placement: &Axis2Placement,
    uv_scale: Vec2,
) -> Result<bool> {
    let (_, _, cps) = form.control_points()?;
    let w0 = cps.first().map_or(NOW, |c| c.w);
    if cps.iter().any(|c| c.w != w0) {
        return Ok(false);
    }
    let (gu, gv) = (greville(form, true)?, greville(form, false)?);
    let (origin, x, y) = (placement.origin(), placement.x_axis(), placement.y_axis());
    let (su, sv) = (uv_scale.x, uv_scale.y);
    let size = net
        .iter()
        .flatten()
        .fold(0.0_f64, |a, pt| a.max(pt.length()))
        .max(origin.length());
    let tol = gamma(8 + p + q) * size;
    if !tol.is_finite() {
        return Ok(false);
    }
    for (i, row) in net.iter().enumerate() {
        for (j, pt) in row.iter().enumerate() {
            let (Some(&u), Some(&v)) = (gu.get(i), gv.get(j)) else {
                return Ok(false);
            };
            let affine = origin + x * (u * su) + y * (v * sv);
            let err = (*pt - affine).length();
            if !err.is_finite() || err > tol {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

impl AnalyticSupport {
    /// The analytic surface of kind `kind` a NURBS form is, derived from the form: a
    /// plane from its corners (its scales and domain from the knots); a cylinder, cone,
    /// sphere or torus as the kernel recognises it in the form ([`recognise`]: the
    /// recognisers `CopyAndAddAnalytics` runs), on the form's own frame, sweep, generator
    /// range and swap, so that it is the form's parametrisation, not only its point set.
    /// Cylinders, cones and tori take their numbers from the form's control circles;
    /// recognition supplies their conventions. A rational NURBS represents these surfaces
    /// exactly. [`AnalyticSupport::build`] checks the form against the derived surface.
    ///
    /// # Errors
    ///
    /// `InvalidInput` where the form is not of that kind (a degenerate corner, no surface
    /// of the kind recognised in it); those of the control net and the recognisers.
    pub fn derive(k: &Kernel, kind: SupportKind, form: &BSplineSurface) -> Result<Self> {
        let not_kind =
            || SolidError::invalid_input(OP_DERIVE, "a support's NURBS form is not of its kind");
        let (net, p, q) = euclidean_net(form)?;
        let (nu, nv) = (net.len(), net.first().map_or(0, Vec::len));
        let corner = |i: usize, j: usize| net.get(i).and_then(|r| r.get(j)).copied();
        if kind == SupportKind::Plane {
            let (Some(p00), Some(pu), Some(pv), Some(puv)) = (
                corner(0, 0),
                corner(nu.saturating_sub(1), 0),
                corner(0, nv.saturating_sub(1)),
                corner(nu.saturating_sub(1), nv.saturating_sub(1)),
            ) else {
                return Err(not_kind());
            };
            let d = form.natural_uv_domain();
            let (du, dv) = (d.max().x - d.min().x, d.max().y - d.min().y);
            let eu = ((pu - p00) + (puv - pv)) * 0.5;
            let ev = ((pv - p00) + (puv - pu)) * 0.5;
            let x = eu * (1.0 / eu.length());
            let ey = ev - x * ev.dot(x);
            let y = ey * (1.0 / ey.length());
            let (su, sv) = (eu.length() / du, ev.dot(y) / dv);
            let p_mid = (p00 + pu + pv + puv) * 0.25;
            let u_mid = 0.5 * (d.min().x + d.max().x);
            let v_mid = 0.5 * (d.min().y + d.max().y);
            let origin = p_mid - x * (u_mid * su) - y * (v_mid * sv);
            let ok = [x, y, origin]
                .iter()
                .all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
                && su.is_finite()
                && sv.is_finite();
            if !ok {
                return Err(not_kind());
            }
            let placement = Axis2Placement::from_stored(origin, x, y);
            let uv_scale = Vec2::new(su, sv);
            if !plane_matches_form(form, &net, p, q, &placement, uv_scale)? {
                return Err(not_kind());
            }
            return Ok(Self::Plane {
                placement,
                uv_scale,
                domain: d,
            });
        }
        // a surface of revolution: the analytic surface the kernel recognises in the form
        // (on the form's own frame, sweep and generator ranges and swap), of the label's
        // kind; `build` checks it evaluates as the form
        let recognised = recognise(k, kind, form)?
            .as_ref()
            .and_then(Self::of)
            .ok_or_else(not_kind)?;
        match (kind, recognised) {
            // a cylinder's or cone's numbers read off the form's control structure, on the
            // recogniser's conventions; a cylinder the recogniser reads as a cone of an angle
            // of rounding (1e-10 degrees far from the origin) is the cylinder its rows are
            (SupportKind::Cylinder, Self::Cylinder { .. } | Self::Cone { .. }) => {
                Self::revolved_from_rows(recognised, true, &net, form).ok_or_else(not_kind)
            }
            (SupportKind::Cone, Self::Cone { .. }) => {
                Self::revolved_from_rows(recognised, false, &net, form).ok_or_else(not_kind)
            }
            (SupportKind::Torus, Self::Torus { placement, .. }) => {
                // Use a Bezier patch: after knot insertion the first three controls of
                // the whole net need not be an arc's endpoints and tangent intersection.
                let patches = decompose_to_bez(form.gw_nurb().ok_or_else(not_kind)?)?;
                let patch = patches
                    .first()
                    .and_then(|row| row.first())
                    .ok_or_else(not_kind)?;
                let net: Vec<Vec<Vec3>> = patch
                    .rows()
                    .map(|row| {
                        row.iter()
                            .map(|c| {
                                let w = if c.w == NOW { 1.0 } else { c.w };
                                Vec3::new(c.x, c.y, c.z) * (1.0 / w)
                            })
                            .collect()
                    })
                    .collect();
                Self::torus_from_net(placement, &net).ok_or_else(not_kind)
            }
            (kind, other) if other.kind() == kind => Ok(other),
            _ => Err(not_kind()),
        }
    }

    /// A torus's circles from its quadratic boundary control triangles, rather than a fit
    /// through evaluated points. The sweep circle fixes the axis; the meridian circle
    /// fixes the tube centre and radius together (The NURBS Book, sections 7.3 and 7.5).
    fn torus_from_net(placement: Axis2Placement, net: &[Vec<Vec3>]) -> Option<Self> {
        let at = |i: usize, j: usize| net.get(i).and_then(|r| r.get(j)).copied();
        let circle = control_circle;
        let boundary = |along_u: bool, fixed: usize| {
            if along_u {
                circle(at(0, fixed)?, at(1, fixed)?, at(2, fixed)?)
            } else {
                circle(at(fixed, 0)?, at(fixed, 1)?, at(fixed, 2)?)
            }
        };
        // Either boundary sweep can collapse on the axis. Use the boundary with
        // the larger control triangle to recover each direction's plane robustly.
        let strongest = |along_u| {
            [0, 2]
                .into_iter()
                .filter_map(|fixed| boundary(along_u, fixed))
                .max_by(|a, b| a.3.total_cmp(&b.3))
        };
        let a = strongest(true)?;
        let b = strongest(false)?;
        let sweep_along_u = a.2.dot(placement.z_axis()).abs() >= b.2.dot(placement.z_axis()).abs();
        let sweep = if sweep_along_u { a } else { b };
        // Keep the meridian at the start of the sweep: its centre defines the
        // support's radial direction, including when its first point is on-axis.
        let tube = boundary(!sweep_along_u, 0)?;
        let mut axis = sweep.2;
        if axis.dot(placement.z_axis()) < 0.0 {
            axis = -axis;
        }
        let origin = sweep.0 + axis * (tube.0 - sweep.0).dot(axis);
        let radial = tube.0 - origin;
        let major_radius = radial.length();
        let x = radial.unitize().ok()?;
        Some(Self::Torus {
            placement: Axis2Placement::from_stored(origin, x, axis.cross(x)),
            major_radius,
            minor_radius: tube.1,
        })
    }

    /// The cylinder a NURBS form is, read off its control rows alone
    /// ([`Self::revolved_from_rows`]), its x axis at the form's first corner. The recognisers
    /// [`Self::derive`] asks first fit circles, which an arc of a few degrees does not fix: a
    /// wall swept along 3 degrees of a circle of radius 40 is a cylinder to the last bit, and
    /// they find none there (tangency-labs/solidcraft#38595). `None` where the form has no such
    /// rows, or does not prove to be that cylinder ([`Self::build`], on the form
    /// [`with_straight_rulings`] writes: a sweep's walls come at a raised degree).
    ///
    /// # Errors
    ///
    /// Only an unported path or a stop asked for, from [`Self::build`].
    pub fn short_arc_cylinder(k: &Kernel, form: &BSplineSurface) -> Result<Option<Surface>> {
        let straight = with_straight_rulings(form);
        let form = straight.as_ref().unwrap_or(form);
        match Self::cylinder_from_rows(form).map(|a| a.build(k, form.copy())) {
            Some(Ok(cylinder)) => Ok(Some(cylinder)),
            Some(Err(e)) if e.is_unported_or_cancelled() => Err(e),
            _ => Ok(None),
        }
    }

    /// [`Self::short_arc_cylinder`]'s numbers, not proved. A cylinder's sweep turns
    /// counter-clockwise about its axis, so the axis runs that way about the arc's first leg, which
    /// can be against the generators.
    fn cylinder_from_rows(form: &BSplineSurface) -> Option<Self> {
        let (net, _, _) = euclidean_net(form).ok()?;
        let first = *net.first()?.first()?;
        let along_u = *net.last()?.first()? - first;
        let along_v = *net.first()?.last()? - first;
        // the generators run one way or the other; read across them no row is an arc
        let leg_v = *net.first()?.get(1)? - first;
        let leg_u = *net.get(1)?.first()? - first;
        [(along_u, along_v, leg_v), (along_v, along_u, leg_u)]
            .into_iter()
            .find_map(|(generator, across, leg)| {
                let axis = generator.unitize().ok()?;
                let x = (across - axis * across.dot(axis)).unitize().ok()?;
                let nominal = Self::Cylinder {
                    placement: Axis2Placement::from_stored(first, x, axis.cross(x)),
                    radius: 1.0,
                };
                let read = Self::revolved_from_rows(nominal, true, &net, form)?;
                let Self::Cylinder { placement, radius } = read else {
                    return None;
                };
                let (origin, axis) = (placement.origin(), placement.z_axis());
                let radial = first - origin;
                let x = (radial - axis * radial.dot(axis)).unitize().ok()?;
                let y = axis.cross(x);
                let y = if leg.dot(y) < 0.0 { -y } else { y };
                Some(Self::Cylinder {
                    placement: Axis2Placement::from_stored(origin, x, y),
                    radius,
                })
            })
    }

    /// A cylinder's or cone's numbers read straight off its NURBS form's control structure
    /// (#15010): the form's circles are its rows across the generator, each a rational arc
    /// whose chord and middle weight recover its centre and radius together (The NURBS Book,
    /// §7.3 and §7.5: the weight is the cosine of the half sweep). A cylinder
    /// keeps that pair from the first row; averaging independently recovered radii breaks
    /// their correlated rounding on shallow arcs. The axis is a cylinder's columns' direction
    /// (its generators) through the first row's centre, or a cone's circular-row normal. The
    /// origin is the point of the axis nearest the recogniser's, the x axis the recogniser's
    /// made square to it, and the cone's angle the radii's change along it. No fitting and
    /// no long chains: the numbers are the stored control points' to their rounding. The
    /// recognisers' chained computations tilt the axis by about 1e-13 (an ulp of the origin's
    /// size), which a form
    /// far from the world origin turns into a parametrisation `build` refuses. The
    /// recogniser's frame turn, sweep, generator direction and swap are kept: they are
    /// conventions, not numbers. A row collapsed to one point (a cone's apex) is the axis's
    /// point of radius 0. `None` where the form gives no such rows (fewer than two circles,
    /// or a degenerate tangent and chord).
    fn revolved_from_rows(
        recognised: Self,
        cylinder: bool,
        net: &[Vec<Vec3>],
        form: &BSplineSurface,
    ) -> Option<Self> {
        let (placement_r, semi_r) = match recognised {
            Self::Cylinder { placement, .. } => (placement, 0.0),
            Self::Cone {
                placement,
                semi_angle_deg,
                ..
            } => (placement, semi_angle_deg),
            _ => return None,
        };
        let axis_r = placement_r.z_axis();
        let (nu, nv) = (net.len(), net.first().map_or(0, Vec::len));
        let at = |i: usize, j: usize| net.get(i).and_then(|r| r.get(j)).copied();
        // the circles run along the direction whose rows stay square to the axis
        let spread = |along_v: bool| {
            let (rows, len) = if along_v { (nu, nv) } else { (nv, nu) };
            let mut worst = 0.0_f64;
            for r in 0..rows {
                let first = if along_v { at(r, 0) } else { at(0, r) };
                for c in 0..len {
                    let p = if along_v { at(r, c) } else { at(c, r) };
                    if let (Some(p), Some(f)) = (p, first) {
                        worst = worst.max((p - f).dot(axis_r).abs());
                    }
                }
            }
            worst
        };
        let along_v = spread(true) <= spread(false);
        let (rows, len) = if along_v { (nu, nv) } else { (nv, nu) };
        // Each row's circle from its first rational quadratic arc, control points p0, p1,
        // p2 (The NURBS Book, sections 7.3 and 7.5). The angle α between the tangent leg
        // and the chord is the half sweep. A wide span recovers the centre from that leg,
        // which is exact for a circle of an exactly representable radius (a line at radius
        // 5 revolved about the axis). A short span's leg is nearly parallel to the chord,
        // and the centre built from the leg sits off the axis: 6.8×10⁻¹³ mm on the 12° rib,
        // 1.06 times the rounding `build` allows. There the middle weight w1/√(w0 w2) is
        // cos α, the radius is the chord over 2 sin α, and the centre lies r |cos α| from
        // the chord's midpoint. That puts the 12° rib 2.7×10⁻¹⁴ mm off.
        let degree = form.degree(if along_v {
            crate::nurbs::b_spline_surface::SurfParamType::V
        } else {
            crate::nurbs::b_spline_surface::SurfParamType::U
        });
        if degree != 2 || len < 3 {
            return None;
        }
        let (_, nv_cp, cps) = form.control_points().ok()?;
        let circle = |r: usize| -> Option<(Vec3, f64, Vec3)> {
            let point = |c: usize| if along_v { at(r, c) } else { at(c, r) };
            let (p0, p1, p2) = (point(0)?, point(1)?, point(2)?);
            // a row collapsed to one point is a cone's apex: a point of the axis, of radius
            // 0. Its control points are one stored point, apart only by the rounding of
            // dividing each homogeneous point by its weight (`euclidean_net`: within
            // `gamma_4` of its size)
            let size = (0..len)
                .filter_map(point)
                .fold(0.0_f64, |a, q| a.max(q.length()));
            let collapsed = (0..len)
                .filter_map(point)
                .all(|q| (q - p0).length() <= gamma(4) * size);
            if collapsed {
                return Some((p0, 0.0, Vec3::ZERO));
            }
            let leg = p1 - p0;
            let chord = p2 - p0;
            let normal = leg.cross(chord);
            let unit = |v: Vec3| {
                let length = v.length();
                (length > 0.0 && length.is_finite()).then(|| v * (1.0 / length))
            };
            let tangent = unit(leg)?;
            let across = unit(chord)?;
            // sin α. At about 15° and above the leg is a stable reading of the circle.
            // Below that the chord and the weight are.
            let sine = tangent.cross(across).length();
            let (centre, radius) = if sine >= 0.25 {
                let inward = unit(normal)?.cross(tangent);
                let radius = leg.length() * tangent.dot(across) / sine;
                (p0 + inward * radius, radius)
            } else {
                let plane = unit(normal)?;
                let at_cp = |c: usize| {
                    let (i, j) = if along_v { (r, c) } else { (c, r) };
                    let index = i.checked_mul(nv_cp)?.checked_add(j)?;
                    cps.get(index)
                };
                let weight_of = |c: &crate::nurbs::math::CPoint| if c.w == NOW { 1.0 } else { c.w };
                let (w0, w1, w2) = (
                    weight_of(at_cp(0)?),
                    weight_of(at_cp(1)?),
                    weight_of(at_cp(2)?),
                );
                // The end weights share a sign and the middle one is not zero. cos α is
                // w1/√(w0 w2), negative for a span past 180° and for a row whose weights
                // are all negated. Both are the same circle. The control triangle's normal
                // turns over with that row, and the centre offset uses |cos α|.
                if !(w0 * w2 > 0.0 && w1.is_finite() && w1 != 0.0) {
                    return None;
                }
                let cos_half = w1 / (w0 * w2).sqrt();
                let sin_half = ((1.0 - cos_half) * (1.0 + cos_half)).sqrt();
                if !(sin_half.is_finite() && sin_half > 0.0) {
                    return None;
                }
                let radius = chord.length() / (2.0 * sin_half);
                let centre = p0 + chord * 0.5 + plane.cross(across) * (radius * cos_half.abs());
                (centre, radius)
            };
            (centre.x.is_finite() && centre.y.is_finite() && centre.z.is_finite() && radius > 0.0)
                .then_some((centre, radius, normal))
        };
        let circles: Vec<(Vec3, f64, Vec3)> = (0..rows).filter_map(circle).collect();
        if circles.len() < 2 {
            return None;
        }
        let (&(c0, r0, _), &(c1, r1, _)) = (circles.first()?, circles.last()?);
        let along = c1 - c0;
        // a cylinder's axis runs along its generators, which are the form's columns: each
        // column's first and last control points differ by the stored extrusion, exactly for
        // an extruded circle. Deriving an axis from the circle centres can amplify their
        // rounding: on a 20 mm arc of radius 77.6 mm the old centres' line tilted by
        // 1.3e-14, which `build` refused. A cone's
        // axis is normal to its circular rows. Use the largest control-polygon normal
        // to avoid amplifying the centres' rounding by the rows' short separation.
        let axis_vector = if cylinder {
            let point = |r: usize, c: usize| if along_v { at(r, c) } else { at(c, r) };
            let last = rows.checked_sub(1)?;
            (0..len).try_fold(Vec3::new(0.0, 0.0, 0.0), |g, c| {
                Some(g + (point(last, c)? - point(0, c)?))
            })?
        } else {
            circles
                .iter()
                .map(|&(_, _, normal)| normal)
                .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))?
        };
        let length = axis_vector.length();
        if length.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return None;
        }
        let mut axis = axis_vector * (1.0 / length);
        if axis.dot(axis_r) < 0.0 {
            axis *= -1.0;
        }
        let origin = c0 + axis * (placement_r.origin() - c0).dot(axis);
        let xr = placement_r.x_axis();
        let x = xr - axis * xr.dot(axis);
        let x = x * (1.0 / x.length());
        let y = axis.cross(x);
        let placement = Axis2Placement::from_stored(origin, x, y);
        let finite = [origin, x, y]
            .iter()
            .all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite());
        if !finite {
            return None;
        }
        if cylinder {
            // Keep the first row's centre and radius together. On a shallow arc their
            // rounding is correlated: averaging radii from other rows while retaining c0
            // moves the cylinder off its own endpoints, even with joint circle recovery.
            return Some(Self::Cylinder {
                placement,
                radius: r0,
            });
        }
        // the radius changes by tan(angle) per unit along the axis
        let tan = (r1 - r0) / along.dot(axis);
        let semi_angle_deg = det::atan(tan).to_degrees();
        if semi_r != 0.0 && (semi_angle_deg > 0.0) != (semi_r > 0.0) {
            return None;
        }
        let base_radius = r0 + tan * (origin - c0).dot(axis);
        Some(Self::Cone {
            placement,
            base_radius,
            semi_angle_deg,
        })
    }

    /// Not a support's kind (#2485): the surface of revolution a NURBS form is, its numbers
    /// and conventions read directly off the form's Bezier control structure
    /// ([`Self::revolution_from_rows`]): each degree-2 direction of a rational form is tried
    /// (`u`, then `v`), taking `form` as its NURB before rebuilding the polar converter so
    /// non-canonical sweep knots keep their parametrisation, and certified to evaluate as the
    /// form at the form's own Greville parameters ([`evaluates_as`]), as
    /// [`AnalyticSupport::build`] requires of a support.
    ///
    /// # Errors
    ///
    /// `InvalidInput` where the form is no surface of revolution, has no circular control
    /// row, or is not the derived one's parametrisation; those of the derivation and the
    /// evaluations.
    pub fn derive_revolution(k: &Kernel, form: &BSplineSurface) -> Result<Surface> {
        Self::derive_revolution_measuring(k, form, &[false])
    }

    /// The surface of revolution a NURBS form labelled as one is: [`Self::derive_revolution`],
    /// or, where that finds none, with its angles measured on the form's widest circle
    /// (solidcraft#39126, [`Self::revolution_from_rows`]). For a reader of a form that was
    /// written as a surface of revolution, which has no other surface to take for it.
    ///
    /// # Errors
    ///
    /// Those of [`Self::derive_revolution`].
    pub fn derive_labelled_revolution(k: &Kernel, form: &BSplineSurface) -> Result<Surface> {
        Self::derive_revolution_measuring(k, form, &[false, true])
    }

    /// [`Self::derive_revolution`] with each of `measured` in turn, on each direction:
    /// [`Self::revolution_from_rows`]'s `widest`.
    fn derive_revolution_measuring(
        k: &Kernel,
        form: &BSplineSurface,
        measured: &[bool],
    ) -> Result<Surface> {
        use crate::nurbs::b_spline_surface::SurfParamType;
        let not_kind = || {
            SolidError::invalid_input(
                OP_DERIVE,
                "an exact net's NURBS form is not a surface of revolution's parametrisation",
            )
        };
        if !form.is_rational() {
            return Err(not_kind());
        }
        let candidates = [
            (form.degree(SurfParamType::U) == 2).then_some(true),
            (form.degree(SurfParamType::V) == 2).then_some(false),
        ];
        let tries = measured
            .iter()
            .flat_map(|&widest| candidates.into_iter().flatten().map(move |u| (u, widest)));
        for (sweep_along_u, widest) in tries {
            let candidate = match Self::revolution_from_rows(k, form, sweep_along_u, widest) {
                Ok(Some(surface)) => surface,
                Err(
                    e @ (SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }),
                ) => return Err(e),
                Ok(None) | Err(_) => continue,
            };
            match evaluates_as(k, &candidate, form) {
                Ok(true) => return Ok(candidate),
                Err(
                    e @ (SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }),
                ) => return Err(e),
                Ok(false) | Err(_) => {}
            }
        }
        Err(not_kind())
    }

    /// The surface of revolution `form` is with its sweep running along `u` (`sweep_along_u`)
    /// or `v`, its numbers and conventions read off the form's Bezier control structure rather
    /// than a 3-point `is_arc` fit, as a cylinder's, cone's and torus's are
    /// ([`Self::revolved_from_rows`], [`Self::torus_from_net`], `Torus::of_support`).
    ///
    /// Every control row across the sweep is a circular arc, a generator control point turned
    /// about the axis. Across all sweep spans and generator spans of the form's Bezier
    /// patches, the row with the largest control triangle gives the axis and centre
    /// ([`bezier_arc_circle`]: wide spans project the tangent-leg centre onto the chord's
    /// perpendicular bisector; shallow spans use the chord and middle weight). The x axis
    /// points to the start of the sweep circle on which the surface's polar converter measures
    /// the NURB's angles (`RebuildPolarConverter`: the sweep iso at the generator's start, at
    /// 0.45 of its range where that one lies on the axis, or at its end where the start's is
    /// too narrow for its angles to hold there), and the sweep ends at the angle
    /// of that circle's end (disambiguated past half a turn from the sum of its half-span
    /// turns). The generator is the iso curve at the start of the sweep. `form` is installed
    /// as `rev.base` before rebuilding the polar converter so trimmed or non-uniform sweep
    /// knots keep their exact parametrisation. `None` where no row has a triangle, both sweep
    /// isos lie on the axis, or the generator is degenerate.
    ///
    /// With `widest`, the angles are measured instead on the widest of the sweep isos at the
    /// generator's start, middle and end; `None` where that is the start's. A direction read off
    /// a circle carries its points' rounding over its radius. The corner piece of a round 5e-5
    /// smaller than the round it runs into starts 5e-5 from its axis, so 700 mm from the origin
    /// its start circle turned the whole piece by 2e-9, past what [`evaluates_as`] allows.
    ///
    /// # Errors
    ///
    /// Those of the form's control net and Bezier decomposition, its sweep and generator iso
    /// curves and their evaluations,
    /// [`SurfOfRevolution::new`](crate::surface::surf_of_revolution::SurfOfRevolution::new),
    /// and rebuilding the polar converter.
    fn revolution_from_rows(
        k: &Kernel,
        form: &BSplineSurface,
        sweep_along_u: bool,
        widest: bool,
    ) -> Result<Option<Surface>> {
        use crate::curve::curve::Curve;
        use crate::math::EFF_ZERO;
        use crate::nurbs::b_spline_surface::{IsoCurveOptions, SurfParamType};
        use crate::surface::surf_of_revolution::p1::start_direction_may_be_lost;
        use crate::surface::surf_of_revolution::SurfOfRevolution;
        type WeightedPatch = Vec<Vec<(Vec3, f64)>>;
        let Some(nurb) = form.gw_nurb() else {
            return Ok(None);
        };
        let point_weight = |c: &crate::nurbs::math::CPoint| {
            let w = if c.w == NOW { 1.0 } else { c.w };
            (Vec3::new(c.x, c.y, c.z) * (1.0 / w), w)
        };
        let patches: Vec<Vec<WeightedPatch>> = decompose_to_bez(nurb)?
            .iter()
            .map(|row| {
                row.iter()
                    .map(|patch| {
                        patch
                            .rows()
                            .map(|r| r.iter().map(point_weight).collect())
                            .collect()
                    })
                    .collect()
            })
            .collect();
        let sweep_spans = if sweep_along_u {
            patches.len()
        } else {
            patches.first().map_or(0, Vec::len)
        };
        let generator_spans = if sweep_along_u {
            patches.first().map_or(0, Vec::len)
        } else {
            patches.len()
        };
        let patch = |s: usize, g: usize| -> Option<&Vec<Vec<(Vec3, f64)>>> {
            if sweep_along_u {
                patches.get(s)?.get(g)
            } else {
                patches.get(g)?.get(s)
            }
        };
        // a patch's control point `j` along the sweep of its generator row `r`
        let at = |net: &Vec<Vec<(Vec3, f64)>>, r: usize, j: usize| -> Option<(Vec3, f64)> {
            if sweep_along_u {
                net.get(j)?.get(r).copied()
            } else {
                net.get(r)?.get(j).copied()
            }
        };
        let mut best: Option<(f64, Vec3, Vec3)> = None;
        for s in 0..sweep_spans {
            for g in 0..generator_spans {
                let Some(net) = patch(s, g) else {
                    return Ok(None);
                };
                let rows = if sweep_along_u {
                    net.first().map_or(0, Vec::len)
                } else {
                    net.len()
                };
                for r in 0..rows {
                    let (Some(c0), Some(c1), Some(c2)) =
                        (at(net, r, 0), at(net, r, 1), at(net, r, 2))
                    else {
                        return Ok(None);
                    };
                    let Some((centre, axis, area)) = bezier_arc_circle(c0, c1, c2) else {
                        continue;
                    };
                    if best.as_ref().is_none_or(|b| area > b.0) {
                        best = Some((area, centre, axis));
                    }
                }
            }
        }
        let Some((_, centre, axis)) = best else {
            return Ok(None);
        };
        // the sweep circle the polar converter measures the NURB's angles on
        // (`RebuildPolarConverter`): the sweep iso at the generator's start, at 0.45 of its
        // range where that one lies on the axis, or at its end where that one is too narrow
        let uv = form.natural_uv_domain();
        let sweep_iso = |fraction: f64| -> Result<BSplineCurve> {
            let at = uv.evaluate(fraction, fraction);
            let (param, value) = if sweep_along_u {
                (SurfParamType::V, at.y)
            } else {
                (SurfParamType::U, at.x)
            };
            Ok(form
                .create_iso_parametric_curve(k, param, value, IsoCurveOptions::default())?
                .curve)
        };
        let radial = |p: Vec3| {
            let d = p - centre;
            d - axis * d.dot(axis)
        };
        let mut circle = sweep_iso(0.0)?;
        let mut measured_at = None;
        if widest {
            let reach = |c: &BSplineCurve| -> Result<f64> {
                Ok(radial(c.evaluate_point(c.natural_interval().min())?).length())
            };
            let mut most = reach(&circle)?;
            for fraction in [0.5, 1.0] {
                let other = sweep_iso(fraction)?;
                let radius = reach(&other)?;
                if radius > most {
                    let at = uv.evaluate(fraction, fraction);
                    measured_at = Some(if sweep_along_u { at.y } else { at.x });
                    (circle, most) = (other, radius);
                }
            }
            if measured_at.is_none() {
                return Ok(None);
            }
        }
        if circle.is_degenerate(k, EFF_ZERO, None)? {
            circle = sweep_iso(0.45)?;
            if circle.is_degenerate(k, EFF_ZERO, None)? {
                return Ok(None);
            }
        } else {
            // the generator's end where its start is so near the axis that a coordinate's
            // rounding there turns the angles read past the analytic check's tolerance at the
            // end (#32353), as the polar converter takes it
            let end = sweep_iso(1.0)?;
            let start_of = |c: &BSplineCurve| c.evaluate_point(c.natural_interval().min());
            let (p, q) = (start_of(&circle)?, start_of(&end)?);
            let off = |p: Vec3| {
                let d = p - centre;
                (d - axis * d.dot(axis)).length()
            };
            let coordinate = centre
                .max_dimension()
                .max(p.max_dimension())
                .max(q.max_dimension());
            if start_direction_may_be_lost(off(p), off(q), coordinate) {
                circle = end;
            }
        }
        let ends = circle.natural_interval();
        let (start, stop) = (
            circle.evaluate_point(ends.min())?,
            circle.evaluate_point(ends.max())?,
        );
        let Ok(x) = radial(start).unitize() else {
            return Ok(None);
        };
        let y = axis.cross(x);
        // Sum each span's two half-turns (each below 180 degrees) so the endpoint angle
        // below selects the right multiple of 360 degrees for sweeps past half a turn.
        let (knots, _) = circle.knots(None)?;
        let mut approx_sweep = 0.0_f64;
        for pair in knots.windows(2) {
            let &[t0, t1] = pair else {
                continue;
            };
            if t1.partial_cmp(&t0) != Some(core::cmp::Ordering::Greater) {
                continue;
            }
            let Ok(a) = radial(circle.evaluate_point(t0)?).unitize() else {
                return Ok(None);
            };
            let Ok(b) = radial(circle.evaluate_point(0.5 * (t0 + t1))?).unitize() else {
                return Ok(None);
            };
            let Ok(c) = radial(circle.evaluate_point(t1)?).unitize() else {
                return Ok(None);
            };
            let turn = |u: Vec3, v: Vec3| {
                det::atan2(v.dot(axis.cross(u)), v.dot(u))
                    .to_degrees()
                    .max(0.0)
            };
            approx_sweep += turn(a, b) + turn(b, c);
        }
        let end = radial(stop);
        let mut sweep = det::atan2(end.dot(y), end.dot(x)).to_degrees();
        sweep += 360.0 * ((approx_sweep - sweep) / 360.0).round();
        if (approx_sweep - 360.0).abs() < 1e-6 && sweep > 360.0 && sweep <= 360.0 + 1e-9 {
            sweep = 360.0;
        }
        let finite = [centre, x, y]
            .iter()
            .all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite());
        if !finite || !sweep.is_finite() || sweep <= 0.0 {
            return Ok(None);
        }
        let (gen_dir, gen_param) = if sweep_along_u {
            (SurfParamType::U, uv.min().x)
        } else {
            (SurfParamType::V, uv.min().y)
        };
        let generator = form
            .create_iso_parametric_curve(k, gen_dir, gen_param, IsoCurveOptions::default())?
            .curve;
        if generator.is_degenerate(k, EFF_ZERO, None)? {
            return Ok(None);
        }
        let gen_ivl = generator.natural_interval();
        let mut rev = SurfOfRevolution::new(
            k,
            Curve::from(generator),
            centre,
            x,
            y,
            Extent2d::from_bounds(0.0, gen_ivl.min(), sweep, gen_ivl.max()),
            !sweep_along_u,
        )?;
        // Install `form` before rebuilding the polar converter so trimmed or non-uniform
        // sweep knots keep `form`'s own parametrisation (as `Torus::on_support` does).
        rev.base = form.copy();
        crate::error::ignore_status(match measured_at {
            None => rev.rebuild_polar_converter(k, &SurfOfRevolution::own_sweep_iso),
            Some(t) => {
                rev.rebuild_polar_converter(k, &|rev, k, param, _| rev.own_sweep_iso(k, param, t))
            }
        })?;
        Ok(Some(Surface::from(rev)))
    }

    /// Its kind, without its parameters.
    #[must_use]
    pub const fn kind(&self) -> SupportKind {
        match self {
            Self::Plane { .. } => SupportKind::Plane,
            Self::Cylinder { .. } => SupportKind::Cylinder,
            Self::Cone { .. } => SupportKind::Cone,
            Self::Sphere { .. } => SupportKind::Sphere,
            Self::Torus { .. } => SupportKind::Torus,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;
    use crate::nurbs::b_spline_curve::KnotType;
    use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
    use crate::primitive::api_primitives as ap;

    /// The NURBS form of an analytic surface, and its implicit equation.
    fn form_and_equation(k: &Kernel, s: &Surface) -> (BSplineSurface, Implicit) {
        let form = crate::blend::fillet_section::station::as_b_spline(k, s)
            .unwrap()
            .unwrap();
        (
            form.into_owned(),
            AnalyticSupport::of(s).unwrap().implicit(),
        )
    }

    /// The recognised repair must restore both representations even with symmetric
    /// heights, where setting the line speed about the middle leaves its canonical
    /// points correct while the stored NURB endpoints are still displaced.
    #[test]
    fn recognised_cylinder_repair_keeps_symmetric_swapped_generator_conventions() {
        use crate::curve::curve::{Curve, CurveKind};
        use crate::curve::line::{BoundedLineOptions, Line};
        use crate::geom::extent1d::Extent1d;
        let k = Kernel::default();
        let axis = Vec3::new(0.0, 0.6, 0.8);
        let x = Vec3::X;
        let y = axis.cross(x);
        let origin = Point3::new(100_000.0, -200_000.0, 50_000.0);
        let radius = 2_000_000.0;
        let heights = Extent1d::from_min_max(-10.0, 10.0);
        for swap in [false, true] {
            for inside_out in [false, true] {
                let mut c = Cone::new_cylinder_bounded(
                    origin - 10.0 * axis,
                    x,
                    y,
                    radius,
                    0.0,
                    0.001,
                    20.0,
                    swap,
                    inside_out,
                    false,
                );
                c.make_nurb(&k).unwrap();
                let form = c.rev.base().copy();
                let d = c.rev.anal_uv_domain;
                c.rev.anal_uv_domain = Extent2d::from_bounds(d.u_min(), -10.0, d.u_max(), 10.0);
                c.rev.position = Axis2Placement::new(origin, x, y);
                let canonical_point = origin + radius * x;
                let mut line = Line::bounded(
                    canonical_point,
                    axis,
                    &heights,
                    &BoundedLineOptions {
                        scale: 1.000_01,
                        inside_out,
                        ..Default::default()
                    },
                );
                // Canonical endpoints now perfect, stored spline endpoints off by 1e-4.
                line.set_line_scale_about_middle(1.0);
                let d = form.natural_uv_domain();
                let interval = if swap { d.u_interval() } else { d.v_interval() };
                line.edit_parameterization(&interval).unwrap();
                line.base_mut().set_out_of_bounds_enabled(true);
                let endpoint = line.convert_t_from_step_to_nurbs(10.0);
                assert!(
                    (line.base().evaluate_point(endpoint).unwrap()
                        - (canonical_point + 10.0 * axis))
                        .length()
                        > 9e-5
                );
                c.rev.gen_curve = Some(Curve::from(line));
                align_recognised_cylinder_generator(&mut c, &form).unwrap();
                let Some(CurveKind::Line(line)) = c.rev.gen_curve.as_ref().map(Curve::kind) else {
                    panic!("expected repaired line");
                };
                assert_eq!(line.inside_out(), inside_out);
                assert_eq!(c.rev.swap_uv, swap);
                assert!(line.base().is_out_of_bounds_enabled());
                assert_eq!(line.line_scale(), 1.0);
                let actual = line.natural_interval();
                assert!((actual.min() - interval.min()).abs() < 1e-12);
                assert!((actual.max() - interval.max()).abs() < 1e-12);
                for h in [-10.0, 10.0] {
                    let expected = canonical_point + h * axis;
                    let t = line.convert_t_from_step_to_nurbs(h);
                    assert!((line.evaluate_point(t) - expected).length() < 1e-8);
                    assert!((line.base().evaluate_point(t).unwrap() - expected).length() < 1e-8);
                }
            }
        }
    }

    /// A recognised shallow cylindrical form can have a large axial datum and an
    /// independently shifted NURB interval. The repaired generator must use the
    /// form's exact knots, not an interval that is merely equal within scaled zero.
    #[test]
    fn recognised_cylinder_repair_uses_exact_large_generator_interval() {
        use crate::curve::curve::{Curve, CurveKind};
        use crate::geom::assert_array::{AssertArray, ObjectKey};
        use crate::geom::vector2d::Point2;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as Net;
        use crate::surface::surface::{p4::NoObject, p5::DropPointOptions};

        let k = Kernel::default();
        let width = 40.000000001244516;
        let rows = vec![
            vec![
                CPoint::new(40.00000000002268, 20.0, 10.0, 1.0),
                CPoint::new(40.00000000002268, 0.0, 10.0, 1.0),
            ],
            vec![
                CPoint::new(
                    19.99999999890042,
                    19.999999999,
                    10.000199999490471,
                    0.99999999995,
                ),
                CPoint::new(19.99999999890042, 0.0, 10.000199999490471, 0.99999999995),
            ],
            vec![
                CPoint::new(-2.2183854753166088e-10, 20.0, 9.999999999980973, 1.0),
                CPoint::new(-2.2183854753166088e-10, 0.0, 9.999999999980973, 1.0),
            ],
        ];
        let x = Vec3::new(0.000009999999999738034, 0.0, 0.99999999995);
        let y = Vec3::new(-0.99999999995, 0.0, 0.000009999999999738034);
        let z = x.cross(y);
        let origin = Point3::new(20.0, 20.0, -1999989.9999546614);
        let radius = 2000000.0000546614;
        for h in [1e9_f64, -1e9] {
            for swap in [false, true] {
                let support = AnalyticSupport::Cylinder {
                    placement: Axis2Placement::new(origin - h * z, x, y),
                    radius,
                };
                let start = h + 0.0005;
                let end = start + 20.0;
                let u = vec![0.0, 0.0, 0.0, width, width, width];
                let v = vec![start, start, end, end];
                let net = if swap {
                    let transposed = (0..2)
                        .map(|i| rows.iter().map(|r| r[i]).collect())
                        .collect();
                    Net::new(transposed, 1, 2, v, u).unwrap()
                } else {
                    Net::new(rows.clone(), 2, 1, u, v).unwrap()
                };
                let form = BSplineSurface::from_gw_nurb(&net);
                let mut surface = support.build(&k, form.copy()).unwrap();
                surface.set_owner_zone_tol_3d(Some(2e-5));
                let SurfaceKind::Cone(c) = surface.kind() else {
                    panic!("expected recognised cylinder");
                };
                assert!(c.is_cylinder());
                let Some(CurveKind::Line(line)) = c.rev().gen_curve().map(Curve::kind) else {
                    panic!("expected repaired generator");
                };
                let got = line.natural_interval();
                assert_eq!(got.min().to_bits(), start.to_bits(), "{h}, {swap}");
                assert_eq!(got.max().to_bits(), end.to_bits(), "{h}, {swap}");
                let mut report = AssertArray::new();
                assert!(
                    surface
                        .assert_valid(&k, Some(&mut report), 2, ObjectKey(1))
                        .unwrap(),
                    "{report:?}"
                );
                let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
                for i in 0..=4 {
                    for j in 0..=4 {
                        let u = width * f64::from(i) / 4.0;
                        let v = start + 20.0 * f64::from(j) / 4.0;
                        let uv = if swap {
                            Point2::new(v, u)
                        } else {
                            Point2::new(u, v)
                        };
                        let point = form.evaluate_point(uv).unwrap();
                        assert!(surface.evaluate_point(&k, uv).unwrap().distance(point) < 1e-6);
                        let foot = surface
                            .drop_point::<NoObject>(
                                &k,
                                point,
                                &domain,
                                &DropPointOptions::default(),
                            )
                            .unwrap();
                        // The physical points are on the supplied form. Allow arithmetic
                        // roundoff at 1e9, but not a displaced foot or a tolerance-sized gap.
                        assert!(foot.success && foot.gap < 1e-6, "{h}, {swap}: {foot:?}");
                    }
                }
            }
        }
    }

    /// A cylinder of radius 37 and height 19 over 3 degrees, off the origin, is found whichever
    /// way its arc turns and its generators run, at degree 1 or 3 along them and with u and v
    /// exchanged. Its axis is +Z for a counter-clockwise arc and -Z for a clockwise one either way.
    #[test]
    fn a_short_cylinder_is_found_with_its_generators_against_its_arc() {
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as Net;

        let k = Kernel::default();
        let form = |turn: f64, along: f64, degree: usize, swap: bool, off: f64| {
            let angle = turn * 3.0_f64.to_radians();
            let arc = [
                (37.0, 0.0, 1.0),
                (37.0, 37.0 * det::tan(angle / 2.0), det::cos(angle / 2.0)),
                (37.0 * det::cos(angle), 37.0 * det::sin(angle), 1.0),
            ];
            let rows: Vec<Vec<CPoint>> = (0..=degree)
                .map(|i| {
                    let z = 11.0 + along * 19.0 * i as f64 / degree as f64;
                    arc.iter()
                        .enumerate()
                        .map(|(j, &(x, y, w))| {
                            // the last row's middle point moved alone leaves no cylinder
                            let dx = if i == degree && j == 1 { off } else { 0.0 };
                            CPoint::new((41.0 + x + dx) * w, (-23.0 + y) * w, z * w, w)
                        })
                        .collect()
                })
                .collect();
            let knots = |p: usize| [vec![0.0; p + 1], vec![1.0; p + 1]].concat();
            let net = if swap {
                let across = (0..3)
                    .map(|j| rows.iter().map(|r| r[j]).collect())
                    .collect();
                Net::new(across, 2, degree, knots(2), knots(degree)).unwrap()
            } else {
                Net::new(rows, degree, 2, knots(degree), knots(2)).unwrap()
            };
            BSplineSurface::from_gw_nurb(&net)
        };
        for turn in [-1.0, 1.0] {
            for along in [-1.0, 1.0] {
                for (degree, swap) in [(1, false), (1, true), (3, false), (3, true)] {
                    let case = format!("turn {turn}, along {along}, degree {degree}, swap {swap}");
                    let source = form(turn, along, degree, swap, 0.0);
                    let found = AnalyticSupport::short_arc_cylinder(&k, &source)
                        .unwrap()
                        .unwrap_or_else(|| panic!("{case}: no cylinder"));
                    let Some(AnalyticSupport::Cylinder { placement, radius }) =
                        AnalyticSupport::of(&found)
                    else {
                        panic!("{case}: not a cylinder");
                    };
                    assert!((radius - 37.0).abs() < 1e-8, "{case}: {radius}");
                    assert!(placement.z_axis().dot(Vec3::Z) * turn > 0.0, "{case}");
                    for u in [0.0, 0.37, 1.0] {
                        for v in [0.0, 0.63, 1.0] {
                            let uv = Vec2::new(u, v);
                            let want = source.evaluate_point(uv).unwrap();
                            let step = found.convert_uv_from_nurbs_to_step(&k, uv).unwrap();
                            let is = found.evaluate_step_point(&k, step).unwrap();
                            assert!(is.distance(want) < 1e-9, "{case}: {is:?}, want {want:?}");
                        }
                    }
                    let deformed = form(turn, along, degree, swap, 0.01);
                    let named = AnalyticSupport::short_arc_cylinder(&k, &deformed).unwrap();
                    assert!(named.is_none(), "{case}: deformed");
                }
            }
        }
    }

    /// The verdict on a form is worked out once and then kept, the same as [`lies_on`]'s:
    /// another radius, axis or form is another question, and a kernel that keeps no memo asks
    /// every time (#27356).
    #[test]
    fn a_form_met_again_is_not_checked_again() {
        use crate::geom::certificates::lock;
        let mut k = Kernel::default();
        let s = Surface::from(ap::create_cylinder_surface(&k, Point3::ZERO, 50.0, 100.0).unwrap());
        let (form, own) = form_and_equation(&k, &s);
        let Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } = own
        else {
            unreachable!("a cylinder's equation is a cone's")
        };
        let about = |origin: Vec3, radius: f64| Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        };
        let wider = about(origin, radius + 1e-6);
        let beside = about(origin + Vec3::new(1e-6, 0.0, 0.0), radius);
        let (hits, proofs) = lock(&k).counts();
        for (n, (equation, on)) in [(own, true), (wider, false), (beside, false)]
            .into_iter()
            .enumerate()
        {
            let n = n as u64;
            assert_eq!(lies_on(&form, &equation).unwrap(), on);
            assert_eq!(lies_on_once(&k, &form, &equation).unwrap(), on);
            assert_eq!(lock(&k).counts(), (hits + n, proofs + n + 1));
            assert_eq!(lies_on_once(&k, &form.copy(), &equation).unwrap(), on);
            assert_eq!(lock(&k).counts(), (hits + n + 1, proofs + n + 1));
        }
        let longer =
            Surface::from(ap::create_cylinder_surface(&k, Point3::ZERO, 50.0, 101.0).unwrap());
        let (longer, _) = form_and_equation(&k, &longer);
        assert!(lies_on_once(&k, &longer, &own).unwrap());
        assert_eq!(lock(&k).counts(), (hits + 3, proofs + 4));
        k.memoize_curve_caches = false;
        assert!(lies_on_once(&k, &form, &own).unwrap());
        assert_eq!(lock(&k).counts(), (hits + 3, proofs + 4));
    }

    /// The side bounds' reading and decomposition are bounded before they start. A net of
    /// degree 2 whose patches would hold more than `MAX_SIDE_POINTS` control points (100 ×
    /// 100 spans, 9 points each: 90,000) has no bound and is not decomposed; one well under it
    /// (10 × 10 spans) has a bound entry for each of its 100 patches. So for a net of more
    /// points than that, which would make fewer (degree 1, every inner knot of multiplicity
    /// 3: 302 × 302 = 91,204 points, 101 × 101 spans of 4 points = 40,804 made), and for a
    /// single patch of a degree above `MAX_DEGREE` (19 × 2 points). The points are counted
    /// before any knot is read, and a knot vector longer than the net asks is refused unread.
    #[test]
    fn the_side_bounds_decompose_a_bounded_net_only() {
        use crate::nurbs::math::{CPoint, NOW};
        let grid = |p: usize, q: usize, u: Vec<f64>, v: Vec<f64>| {
            let (n, m) = (u.len() - p - 1, v.len() - q - 1);
            let rows = (0..n)
                .map(|i| {
                    (0..m)
                        .map(|j| CPoint::new(i as f64, j as f64, 0.0, NOW))
                        .collect()
                })
                .collect();
            crate::nurbs::srf_basic::Surface::new(rows, p, q, u, v).unwrap()
        };
        let quadratic = |spans: u32| {
            let knots: Vec<f64> = [0.0, 0.0]
                .into_iter()
                .chain((0..=spans).map(f64::from))
                .chain([f64::from(spans); 2])
                .collect();
            grid(2, 2, knots.clone(), knots)
        };
        let sphere = Revolution::Sphere {
            centre: Vec3::new(0.0, 0.0, 0.0),
            radius: 5.0,
        };
        let small = quadratic(10);
        assert_eq!(bezier_points(&small, &mut 0), Some(900));
        assert_eq!(side_points(&small), Some(900));
        assert_eq!(side_bounds(&small, &sphere, None).unwrap().len(), 100);
        let large = quadratic(100);
        assert_eq!(bezier_points(&large, &mut 0), Some(90_000));
        assert!(side_points(&large).is_some_and(|n| n > MAX_SIDE_POINTS));
        assert!(side_bounds(&large, &sphere, None).unwrap().is_empty());
        // (0, 0, 1, 1, 1, 2, 2, 2, …, 100, 100, 100, 101, 101)
        let tripled: Vec<f64> = [0.0, 0.0]
            .into_iter()
            .chain((1..=100).flat_map(|k| [f64::from(k); 3]))
            .chain([101.0, 101.0])
            .collect();
        let dense = grid(1, 1, tripled.clone(), tripled);
        assert_eq!(bezier_points(&dense, &mut 0), Some(40_804));
        assert_eq!(side_points(&dense), Some(91_204));
        assert!(side_bounds(&dense, &sphere, None).unwrap().is_empty());
        let ends = |d: usize| [vec![0.0; d + 1], vec![1.0; d + 1]].concat();
        let high = grid(MAX_DEGREE + 1, 1, ends(MAX_DEGREE + 1), ends(1));
        assert_eq!(bezier_points(&high, &mut 0), Some(38));
        assert_eq!(side_points(&high), None);
        assert!(side_bounds(&high, &sphere, None).unwrap().is_empty());
        // the preflight counted: the small net's spans read 11 knots each way (its 15 less
        // the degree's 2 at each end); the dense net, past the limit by its points alone,
        // reads none; a knot vector longer than its points and degree ask is refused, with
        // none read
        let mut reads = 0;
        assert_eq!(side_points_reading(&small, &mut reads), Some(900));
        assert_eq!(reads, 22);
        let mut reads = 0;
        assert_eq!(side_points_reading(&dense, &mut reads), Some(91_204));
        assert_eq!(reads, 0);
        let knots: Vec<f64> = [0.0, 0.0]
            .into_iter()
            .chain((0..=10).map(f64::from))
            .chain([10.0; 2])
            .collect();
        let long: Vec<f64> = knots.iter().copied().chain([10.0; 1000]).collect();
        let rows = small.cpts();
        let padded = crate::nurbs::srf_basic::Surface::new(rows, 2, 2, long, knots).unwrap();
        let mut reads = 0;
        assert_eq!(side_points_reading(&padded, &mut reads), None);
        assert_eq!(reads, 0);
        assert!(side_bounds(&padded, &sphere, None).unwrap().is_empty());
    }

    /// The cone about Z through the origin, radius `radius` there.
    fn cone(radius: f64, tan_angle: f64) -> Implicit {
        Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius,
            tan_angle,
        }
    }

    /// The barycentric coordinates' `[a, b, c]` (`t = a x + b y + c`) of the triangle `p0`,
    /// `p1`, `p2` in a plane, derived here on their own from the areas, for the conic tests.
    fn barycentric(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2]) -> [[f64; 3]; 3] {
        let area = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
        };
        let whole = area(p0, p1, p2);
        // t_i is the area of the triangle with p_i replaced by the point, over the whole
        let form = |b: [f64; 2], c: [f64; 2]| {
            [
                (b[1] - c[1]) / whole,
                (c[0] - b[0]) / whole,
                (b[0] * c[1] - c[0] * b[1]) / whole,
            ]
        };
        [form(p1, p2), form(p2, p0), form(p0, p1)]
    }

    /// (#30689) A two-distance fillet's section between two planes, the rational quadratic
    /// from foot (3, 0) to foot 2 (cos 110°, sin 110°) with its middle point at the edge and
    /// middle weight sin(110° / 2), swept 5 along z (also 150 off the origin): it lies on
    /// [`ConicSection::Sweep`] of that triangle and weight, and not on the one of a weight
    /// 1 % larger (a different conic through the same feet with the same tangents) nor of
    /// a foot moved by 1e-6.
    #[test]
    fn a_swept_conic_section_lies_on_its_conic_sweep_only() {
        let wedge = 110.0_f64.to_radians();
        let w = det::sin(0.5 * wedge);
        for shift in [Vec3::ZERO, Vec3::new(150.0, -150.0, 40.0)] {
            let f0 = [3.0, 0.0];
            let f2 = [2.0 * det::cos(wedge), 2.0 * det::sin(wedge)];
            let at = |p: [f64; 2], z: f64| Point3::new(p[0] + shift.x, p[1] + shift.y, z + shift.z);
            let points: Vec<Point3> = [f0, [0.0, 0.0], f2]
                .iter()
                .flat_map(|&p| [at(p, 0.0), at(p, 5.0)])
                .collect();
            let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 2,
                v_degree: 1,
                control_points: &points,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[3, 3],
                v_multiplicities: &[2, 2],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&[1.0, 1.0, w, w, 1.0, 1.0]),
                uv_domain: None,
            })
            .unwrap();
            let sweep = |f0: [f64; 2], weight: f64| {
                let [t0, t1, t2] = barycentric(f0, [0.0, 0.0], f2);
                ConicSection::Sweep {
                    origin: Vec3::new(shift.x, shift.y, shift.z),
                    forms: [t0, t1, t2].map(|[a, b, _]| Vec3::new(a, b, 0.0)),
                    offsets: [t0[2], t1[2], t2[2]],
                    weight,
                }
            };
            assert!(
                lies_on_conic(&net, &sweep(f0, w)).unwrap(),
                "shift {shift:?}"
            );
            assert!(
                !lies_on_conic(&net, &sweep(f0, w * 1.01)).unwrap(),
                "shift {shift:?}: weight 1 % off"
            );
            assert!(
                !lies_on_conic(&net, &sweep([3.0 + 1e-6, 0.0], w)).unwrap(),
                "shift {shift:?}: foot 1e-6 off"
            );
            // #30695 review: the forms do not read Z, but an origin that is not a number
            // refuses before Z is set aside
            let mut nan_origin = sweep(f0, w);
            if let ConicSection::Sweep { origin, .. } = &mut nan_origin {
                origin.z = f64::NAN;
            }
            let e = lies_on_conic(&net, &nan_origin).unwrap_err();
            assert_eq!(
                e.kind(),
                crate::error::ErrorKind::InvalidInput,
                "shift {shift:?}: NaN origin is an invalid input, not a mismatch"
            );
            // a surface with no NURBS data reports that, whatever the section
            let e = lies_on_conic(&BSplineSurface::new(), &nan_origin).unwrap_err();
            assert_eq!(e.surface_failure(), Some(&SurfaceFailure::NoNurb));
            assert_eq!(e.upstream_status(), Some(SM_ERR));
            // #30695 review: the net extruded to the most negative double along Z, which the
            // forms do not read, still lies on the section (+f64::MAX on Z is the 2D marker
            // NOZ, read as 0, so it would not reach the size the old precheck overflowed on).
            let canonical = |points: &[Point3], weights: &[f64]| {
                BSplineSurface::create_canonical(&CanonicalSurfaceData {
                    u_degree: 2,
                    v_degree: 1,
                    control_points: points,
                    form: BSplineSurfaceForm::Unspecified,
                    u_multiplicities: &[3, 3],
                    v_multiplicities: &[2, 2],
                    u_knots: &[0.0, 1.0],
                    v_knots: &[0.0, 1.0],
                    knot_type: KnotType::Unspecified,
                    weights: Some(weights),
                    uv_domain: None,
                })
                .unwrap()
            };
            let long: Vec<Point3> = [f0, [0.0, 0.0], f2]
                .iter()
                .flat_map(|&p| [at(p, 0.0), at(p, -f64::MAX)])
                .collect();
            let long = canonical(&long, &[1.0, 1.0, w, w, 1.0, 1.0]);
            assert!(
                lies_on_conic(&long, &sweep(f0, w)).unwrap(),
                "shift {shift:?}: extruded to f64::MAX"
            );
        }
    }

    /// #30695 review: a section whose `4 w^2` underflows is refused, not certified. The strip
    /// x in [0, 0.5], y = 0, z in [0, 1] against the forms ((1 - x - d y) / 2, d y,
    /// (1 + x - d y) / 2) with weight d = 1e-170 has the exact residual -d^2 (1 - x^2), off the
    /// conic; computed, every coefficient rounds to zero, so without the guard the strip would
    /// be taken to lie on it.
    #[test]
    fn a_conic_whose_weight_squared_underflows_is_refused() {
        let d = 1e-170;
        let points = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(0.5, 0.0, 0.0),
            Point3::new(0.5, 0.0, 1.0),
        ];
        let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0; 4]),
            uv_domain: None,
        })
        .unwrap();
        let section = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(-0.5, -0.5 * d, 0.0),
                Vec3::new(0.0, d, 0.0),
                Vec3::new(0.5, -0.5 * d, 0.0),
            ],
            offsets: [0.5, 0.0, 0.5],
            weight: d,
        };
        assert!(!lies_on_conic(&net, &section).unwrap());
    }

    /// (#30689) A two-distance fillet round a cylinder's foot on a plane, turned a quarter
    /// about the cylinder's axis: in the half-plane of (rho, z) the rational quadratic from
    /// the plane's foot (6, 0) to the cylinder's (4, 1), its middle point the edge (4, 0) and
    /// its middle weight sin(90° / 2), turned by the exact quarter circle (weights 1, √½, 1,
    /// so the net's weights are the products). It lies on [`ConicSection::Turn`] of that
    /// triangle and weight, about an axis through (0, 0, 2) or (150, 150, 2), and not on
    /// the one of a weight 1 % larger.
    #[test]
    fn a_turned_conic_section_lies_on_its_conic_turn_only() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let (feet, corner) = ([[6.0, 0.0], [4.0, 1.0]], [4.0, 0.0]);
        let quarter = [([1.0, 0.0], 1.0), ([1.0, 1.0], w), ([0.0, 1.0], 1.0)];
        for centre in [Vec3::new(0.0, 0.0, 2.0), Vec3::new(150.0, 150.0, 2.0)] {
            let section = [(feet[0], 1.0), (corner, w), (feet[1], 1.0)];
            let mut points = Vec::new();
            let mut weights = Vec::new();
            for &([rho, z], ws) in &section {
                for &([cx, cy], wc) in &quarter {
                    points.push(Point3::new(
                        centre.x + rho * cx,
                        centre.y + rho * cy,
                        centre.z + z,
                    ));
                    weights.push(ws * wc);
                }
            }
            let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 2,
                v_degree: 2,
                control_points: &points,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[3, 3],
                v_multiplicities: &[3, 3],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&weights),
                uv_domain: None,
            })
            .unwrap();
            let turn = |weight: f64| ConicSection::Turn {
                origin: centre,
                axis: Vec3::Z,
                forms: barycentric(feet[0], corner, feet[1]),
                weight,
            };
            assert!(lies_on_conic(&net, &turn(w)).unwrap(), "centre {centre:?}");
            assert!(
                !lies_on_conic(&net, &turn(w * 1.01)).unwrap(),
                "centre {centre:?}: weight 1 % off"
            );
        }
    }

    /// #30689 review: a bilinear patch (weights 1) of four corners, row by row.
    fn bilinear(corners: [[f64; 3]; 4]) -> BSplineSurface {
        let points = corners.map(|[x, y, z]| Point3::new(x, y, z));
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0; 4]),
            uv_domain: None,
        })
        .unwrap()
    }

    /// #30689 review: the unit circle about the Z axis turns into the unit sphere, whose
    /// equation is even in rho (H = 0), so the squared one would be G^2: a patch 1e-7 off the
    /// sphere has G^2 ~ 4e-14, under the quartic's rounding (~3e-12), and passed. It is
    /// refused, while the exact octant of the sphere still lies on it. And a sweep whose
    /// forms are near the largest double (1e154) overflows its rounding to infinity, under
    /// which every coefficient passed: a patch off that section is refused, as it is with
    /// forms of 1e150, whose rounding stays finite.
    #[test]
    fn a_conic_check_holds_to_rounding_on_a_sphere_and_with_huge_forms() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let sphere = ConicSection::Turn {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            forms: [[0.0, -1.0, 1.0], [1.0, 1.0, -1.0], [-1.0, 0.0, 1.0]],
            weight: w,
        };
        let (e, top) = (1e-7, 1.0 + 1e-7);
        let off = bilinear([[0.0, 0.0, top], [e, 0.0, top], [0.0, e, top], [e, e, top]]);
        assert!(
            !lies_on_conic(&off, &sphere).unwrap(),
            "a patch 1e-7 off the sphere"
        );
        let quarter = [([1.0, 0.0], 1.0), ([1.0, 1.0], w), ([0.0, 1.0], 1.0)];
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for &([rho, z], ws) in &quarter {
            for &([cx, cy], wc) in &quarter {
                points.push(Point3::new(rho * cx, rho * cy, z));
                weights.push(ws * wc);
            }
        }
        let octant = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 2,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[3, 3],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&weights),
            uv_domain: None,
        })
        .unwrap();
        assert!(
            lies_on_conic(&octant, &sphere).unwrap(),
            "the sphere's own octant"
        );
        let sweep = |a: f64| ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(a, 0.0, 0.0),
                Vec3::new(-a, -a, 0.0),
                Vec3::new(0.0, a, 0.0),
            ],
            offsets: [0.0, 1.0, 0.0],
            weight: w,
        };
        let strip = bilinear([
            [0.9, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.9, 0.001, 0.0],
            [1.0, 0.001, 0.0],
        ]);
        for a in [1e150, 1e154] {
            assert!(!lies_on_conic(&strip, &sweep(a)).unwrap(), "forms of {a:e}");
        }
    }

    /// #30695 review: a sweep that does not read Z, on a patch 1e200 long in Z. Scaled by the
    /// largest coordinate of all three axes (about 6.5e-201), X, Y and W shrank until the
    /// quadratic's products (about 1e-400) underflowed: every coefficient and radius was 0, so
    /// the patch passed, although the section's equation is -1 at x = 1 for every length. The
    /// scale now comes from the axes the equation reads, and the patch is refused; the same
    /// patch 1 long in Z, which never underflowed, is refused too.
    #[test]
    fn a_sweep_s_check_is_not_shrunk_by_a_long_extent_it_does_not_read() {
        let sweep = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(-1.0, -1.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ],
            offsets: [0.0, 1.0, 0.0],
            weight: std::f64::consts::FRAC_1_SQRT_2,
        };
        for length in [1.0, 1e200] {
            let patch = bilinear([
                [1.0, 1.0, 0.0],
                [2.0, 1.0, 0.0],
                [1.0, 1.0, length],
                [2.0, 1.0, length],
            ]);
            assert!(
                !lies_on_conic(&patch, &sweep).unwrap(),
                "a patch {length:e} long, off the section"
            );
        }
    }

    /// #30689 review: a turn holds the conic and its mirror image across the axis. The circle
    /// of radius 1 about (0.5, 0) in the half-plane, turned about Z, has its mirrored branch at
    /// (-0.5, 0): the point (0.3, 0, 0.6) lies on that branch ((0.3 + 0.5)^2 + 0.6^2 = 1), so its
    /// estimate is 0, where the positive branch alone gave about 0.47. A point on the positive
    /// branch, (1.5, 0, 0), stays at 0, and one 0.1 outside it, (1.6, 0, 0), at about 0.1.
    #[test]
    fn a_turn_s_distance_counts_its_mirrored_branch() {
        let turn = ConicSection::Turn {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            forms: [[0.0, -1.0, 1.0], [1.0, 1.0, -1.5], [-1.0, 0.0, 1.5]],
            weight: std::f64::consts::FRAC_1_SQRT_2,
        };
        let mirrored = turn.distance(Vec3::new(0.3, 0.0, 0.6));
        assert!(mirrored < 1e-12, "on the mirrored branch: {mirrored:e}");
        let on = turn.distance(Vec3::new(1.5, 0.0, 0.0));
        assert!(on < 1e-12, "on the positive branch: {on:e}");
        let off = turn.distance(Vec3::new(1.6, 0.0, 0.0));
        assert!((off - 0.1).abs() < 0.02, "0.1 outside: {off}");
    }

    /// #30689 review: a sweep's distance at forms of 1e70 and 1e80. At (1, 1, 0) the section
    /// `x`, `1 - x - y`, `y` of weight sqrt(1/2) has `F = 2a^2 - 4a + 1` and a gradient of
    /// about `(2a^2, 2a^2, 0)`, so the estimate is about sqrt(1/2) at both; at 1e80 the
    /// gradient's squares overflow, and the unscaled norm made it infinite and the estimate 0.
    #[test]
    fn a_sweep_s_distance_holds_with_huge_forms() {
        for a in [1e70, 1e80] {
            let sweep = ConicSection::Sweep {
                origin: Vec3::ZERO,
                forms: [
                    Vec3::new(a, 0.0, 0.0),
                    Vec3::new(-a, -a, 0.0),
                    Vec3::new(0.0, a, 0.0),
                ],
                offsets: [0.0, 1.0, 0.0],
                weight: std::f64::consts::FRAC_1_SQRT_2,
            };
            let d = sweep.distance(Vec3::new(1.0, 1.0, 0.0));
            assert!(
                (d - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-6,
                "forms of {a:e}: {d}"
            );
        }
    }

    /// #30695 review: the same sweep with forms of 1e154 and 1e200, where `t1 * t1` and
    /// `k t0 t2` both pass `f64::MAX`, so `F` was `inf - inf` and the estimate NaN. Scaled by a
    /// common power of two, the estimate is about sqrt(1/2) again, as at ordinary sizes.
    /// #30695 review: the ordinary-size estimate against its own value. Unit forms at (2, 2, 0):
    /// affine values 2, -3, 2, so `F = 9 - 2 * 4 = 1`, and the gradient
    /// `2 * (-3) * (-1, -1, 0) - 2 * (2, 2, 0) = (2, 2, 0)`, of length 2 sqrt 2: the estimate is
    /// `1 / (2 sqrt 2)`. Not a stationary point, so a wrong gradient or scale changes it.
    #[test]
    fn a_sweep_s_distance_at_an_ordinary_size() {
        let sweep = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(-1.0, -1.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ],
            offsets: [0.0, 1.0, 0.0],
            weight: std::f64::consts::FRAC_1_SQRT_2,
        };
        let d = sweep.distance(Vec3::new(2.0, 2.0, 0.0));
        let want = 1.0 / (2.0 * std::f64::consts::SQRT_2);
        assert!((d - want).abs() < 1e-12, "{d} against {want}");
    }

    /// #30695 review: forms of 1e250 queried at (1e-100, 1e-100, 0): `F` is finite (about
    /// 2e300) but the gradient overflows. Read as a zero gradient, the estimate was `|F|`, about
    /// 2e300; the overflow now makes `first_order` scale and work the quotient again, about
    /// 7.07e-101.
    #[test]
    fn a_sweep_s_distance_retries_when_only_the_gradient_overflows() {
        let a = 1e250;
        let sweep = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(a, 0.0, 0.0),
                Vec3::new(-a, -a, 0.0),
                Vec3::new(0.0, a, 0.0),
            ],
            offsets: [0.0, 1.0, 0.0],
            weight: std::f64::consts::FRAC_1_SQRT_2,
        };
        let d = sweep.distance(Vec3::new(1e-100, 1e-100, 0.0));
        assert!(d.is_finite() && (d / 7.07e-101 - 1.0).abs() < 1e-2, "{d:e}");
    }

    #[test]
    fn a_sweep_s_distance_holds_past_the_largest_double() {
        for a in [1e154, 1e200] {
            let sweep = ConicSection::Sweep {
                origin: Vec3::ZERO,
                forms: [
                    Vec3::new(a, 0.0, 0.0),
                    Vec3::new(-a, -a, 0.0),
                    Vec3::new(0.0, a, 0.0),
                ],
                offsets: [0.0, 1.0, 0.0],
                weight: std::f64::consts::FRAC_1_SQRT_2,
            };
            let d = sweep.distance(Vec3::new(1.0, 1.0, 0.0));
            assert!(
                d.is_finite() && (d - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-6,
                "forms of {a:e}: {d}"
            );
        }
    }

    /// #30695 review: the unit sweep `x`, `1 - x - y`, `y` with weight 1e-170, queried at
    /// (0.5, 0.5, 0), where the affine values are (0.5, 0, 0.5): `|F| = k / 4` and
    /// `|grad F| = k / sqrt 2`, so the estimate is sqrt(2) / 4, about 0.353553, at any weight.
    /// `4 w^2` underflowed to zero, and the estimate was 0. The same at weight 1e170, where it
    /// overflows.
    #[test]
    fn a_sweep_s_distance_holds_when_its_weight_squared_under_or_overflows() {
        for weight in [1e-170, 1e170] {
            let sweep = ConicSection::Sweep {
                origin: Vec3::ZERO,
                forms: [
                    Vec3::new(1.0, 0.0, 0.0),
                    Vec3::new(-1.0, -1.0, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                ],
                offsets: [0.0, 1.0, 0.0],
                weight,
            };
            let d = sweep.distance(Vec3::new(0.5, 0.5, 0.0));
            let want = std::f64::consts::SQRT_2 / 4.0;
            assert!(
                (d - want).abs() < 1e-12,
                "weight {weight:e}: {d} against {want}"
            );
        }
    }

    /// #30695 review: the unit sweep of the test above at weights whose `4 w^2` is far below
    /// the doubles: a subnormal weight (1e-310) and `f64::MIN_POSITIVE`. The estimate at
    /// (0.5, 0.5, 0) is sqrt(2) / 4 at any weight; with a subnormal weight the old rescale was
    /// skipped and it read 0.
    #[test]
    fn a_sweep_s_distance_holds_at_a_subnormal_weight() {
        for weight in [1e-310, f64::MIN_POSITIVE] {
            let sweep = ConicSection::Sweep {
                origin: Vec3::ZERO,
                forms: [
                    Vec3::new(1.0, 0.0, 0.0),
                    Vec3::new(-1.0, -1.0, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                ],
                offsets: [0.0, 1.0, 0.0],
                weight,
            };
            let d = sweep.distance(Vec3::new(0.5, 0.5, 0.0));
            let want = std::f64::consts::SQRT_2 / 4.0;
            assert!(
                (d - want).abs() < 1e-12,
                "weight {weight:e}: {d} against {want}"
            );
        }
    }

    /// #30695 review: where `t_0 = t_2 = 0`, `F = t_1^2` and `grad F = 2 t_1 g_1`, so the
    /// estimate is `|t_1| / (2 |g_1|)` whatever the weight and the other forms. The sweep
    /// `8x`, `1 - 8x - 8y`, `8y` at the origin, weight `f64::MIN_POSITIVE`: 1 / (16 sqrt 2);
    /// the middle gradient divided by the weight overflowed, and the estimate was infinite.
    /// The sweep `A x`, `B y`, `1 - A x - B y` with `A = 2^1020`, `B = 2^-10` at (0, 1024, 0),
    /// weight 1/2: 1 / (2 B) = 512; the inactive forms of 2^1020 set the gradient's scale, the
    /// quotient overflowed, and the estimate was infinite.
    #[test]
    fn a_sweep_s_distance_holds_beside_inactive_forms_of_any_size() {
        let tiny = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(8.0, 0.0, 0.0),
                Vec3::new(-8.0, -8.0, 0.0),
                Vec3::new(0.0, 8.0, 0.0),
            ],
            offsets: [0.0, 1.0, 0.0],
            weight: f64::MIN_POSITIVE,
        };
        let d = tiny.distance(Vec3::ZERO);
        let want = 1.0 / (16.0 * std::f64::consts::SQRT_2);
        assert!(
            (d - want).abs() < 1e-15,
            "weight MIN_POSITIVE: {d} against {want}"
        );

        let (big, small) = (det::powi(2.0, 1020), det::powi(2.0, -10));
        let wide = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(big, 0.0, 0.0),
                Vec3::new(0.0, small, 0.0),
                Vec3::new(-big, -small, 0.0),
            ],
            offsets: [0.0, 0.0, 1.0],
            weight: 0.5,
        };
        let d = wide.distance(Vec3::new(0.0, 1024.0, 0.0));
        assert!(
            (d - 512.0).abs() < 1e-9,
            "forms of 2^1020 beside 2^-10: {d}"
        );
    }

    /// #30695 review: a product that underflows is off by up to half the least subnormal,
    /// which a bound relative to the result does not hold. 1e-170 squared rounds to 0 while
    /// it is 1e-340: its bound must cover that, or a residual whose products all underflow
    /// reads 0 within 0. Before, the bound was 0.
    #[test]
    fn a_product_that_underflows_keeps_its_error_in_its_bound() {
        let d = Scalar::exact(1e-170).mul(Scalar::exact(1e-170));
        assert_eq!(d.v, 0.0);
        assert!(d.r >= UNDERFLOW, "bound {:e}", d.r);
    }

    /// #30695 review: the unit quarter `x`, `1 - x - y`, `y` of weight sqrt(1/2) swept 1
    /// along z, as made (degrees (2, 1)), as the same line elevated to degree 5 along z (six
    /// columns a fifth apart: the same surface), and with the homogeneous coordinates of its
    /// second column negated (x, y, z and w: the same points wherever W is not 0, and a
    /// residual that is homogeneous still vanishes, but W is 0 halfway across, a point at
    /// infinity). Brought in through `from_nurb`, since the canonical constructor refuses
    /// negative weights. The net as made is accepted; the mixed signs are refused; and the
    /// degree-5 net is not certified, which bounds the work of a high-degree patch.
    #[test]
    fn a_conic_check_refuses_a_vanishing_denominator_and_bounds_its_degree() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let section = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(-1.0, -1.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ],
            offsets: [0.0, 1.0, 0.0],
            weight: w,
        };
        let swept = |columns: usize| {
            let mut points = Vec::new();
            let mut weights = Vec::new();
            for &([x, y], ws) in &[([1.0, 0.0], 1.0), ([0.0, 0.0], w), ([0.0, 1.0], 1.0)] {
                for j in 0..columns {
                    #[allow(clippy::cast_precision_loss)]
                    let z = j as f64 / (columns - 1) as f64;
                    points.push(Point3::new(x, y, z));
                    weights.push(ws);
                }
            }
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 2,
                v_degree: columns - 1,
                control_points: &points,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[3, 3],
                v_multiplicities: &[columns, columns],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&weights),
                uv_domain: None,
            })
            .unwrap()
        };
        let net = swept(2);
        assert!(lies_on_conic(&net, &section).unwrap(), "the net as made");
        let mut nurb = net.gw_nurb().unwrap().clone();
        for i in 0..3 {
            let c = nurb.cpt_mut(i, 1).unwrap();
            let cw = if c.w == NOW { 1.0 } else { c.w };
            (c.x, c.y, c.z, c.w) = (-c.x, -c.y, -c.z, -cw);
        }
        let mixed = BSplineSurface::from_nurb(nurb, false);
        assert!(
            !lies_on_conic(&mixed, &section).unwrap(),
            "a net whose W vanishes halfway"
        );
        assert!(
            !lies_on_conic(&swept(6), &section).unwrap(),
            "a degree-5 net is not certified"
        );
    }

    /// #30695 review: the least-weight guard through `from_nurb`, which checks no weight. The
    /// strip from (1, 0, z) at weight d = 1e-170 to (0, 0, z) at weight 1, homogeneous rows
    /// (d, 0, 0, d), (d, 0, d, d) and (0, 0, 0, 1), (0, 0, 1, 1), against the sweep of
    /// (1 - x - y, x, y) and weight 1/2, whose equation is 1 at (1, 0): every coefficient of
    /// the residual is about d^2, which rounds to zero, and without the guard the strip passed.
    #[test]
    fn a_net_whose_weights_underflow_when_multiplied_is_refused() {
        let d = 1e-170;
        let mut nurb = bilinear([
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 1.0],
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
        ])
        .gw_nurb()
        .unwrap()
        .clone();
        for (i, j, c) in [
            (0, 0, [d, 0.0, 0.0, d]),
            (0, 1, [d, 0.0, d, d]),
            (1, 0, [0.0, 0.0, 0.0, 1.0]),
            (1, 1, [0.0, 0.0, 1.0, 1.0]),
        ] {
            let p = nurb.cpt_mut(i, j).unwrap();
            [p.x, p.y, p.z, p.w] = c;
        }
        let strip = BSplineSurface::from_nurb(nurb, false);
        let section = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(-1.0, -1.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ],
            offsets: [1.0, 0.0, 0.0],
            weight: 0.5,
        };
        assert!(!lies_on_conic(&strip, &section).unwrap());
    }

    /// #30695 review: a turn whose radial forms are 2^-600 beside forms of 1, with the weight
    /// 1/2: t = (e rho + 1, 1, 1), so F = -e rho, zero only on the axis, and its gradient is
    /// -e along rho: a patch at rho in [1, 2] lies a whole unit and more off the section. The
    /// radial terms squared underflowed and the patch passed; such a patch is now refused.
    #[test]
    fn a_turn_whose_radial_forms_cannot_be_resolved_is_refused() {
        let e = det::powi(2.0, -600);
        let turn = ConicSection::Turn {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            forms: [[e, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
            weight: 0.5,
        };
        let off = bilinear([
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 1.0],
            [2.0, 0.0, 0.0],
            [2.0, 0.0, 1.0],
        ]);
        assert!(!lies_on_conic(&off, &turn).unwrap());
    }

    /// #30695 review: the sweep x, B y, 1 - x - B y with B = 2^-600 and weight 2^-1000, at
    /// (0, 2^-600, 0): t = (0, 2^-1200, 1), F = 2^-2400 and grad F = (-2^-1998, 2^-1799, 0),
    /// so the estimate is 2^-601. The middle affine value rounded to zero in a double, and the
    /// estimate was 0.
    #[test]
    fn a_sweep_s_distance_keeps_an_affine_value_below_the_doubles() {
        let b = det::powi(2.0, -600);
        let sweep = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, b, 0.0),
                Vec3::new(-1.0, -b, 0.0),
            ],
            offsets: [0.0, 0.0, 1.0],
            weight: det::powi(2.0, -1000),
        };
        let d = sweep.distance(Vec3::new(0.0, b, 0.0));
        let want = det::powi(2.0, -601);
        assert!((d / want - 1.0).abs() < 1e-9, "{d:e} against {want:e}");
    }

    /// #30695 review: the sweep A x, B y, 1 - A x - B y with A = 2^1000, B = 2^-100 and weight
    /// 1/2, at (2^-1001, 0, 0): t = (1/2, 0, 1/2), |F| = 1/4, and the X terms of the gradient
    /// cancel, leaving B / 2 along Y: the estimate is 2^99. One exponent for the whole vector
    /// rounded B away before the cancellation, and the estimate was 1/4.
    #[test]
    fn a_sweep_s_distance_keeps_a_small_gradient_component_through_cancellation() {
        let (a, b) = (det::powi(2.0, 1000), det::powi(2.0, -100));
        let sweep = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(a, 0.0, 0.0),
                Vec3::new(0.0, b, 0.0),
                Vec3::new(-a, -b, 0.0),
            ],
            offsets: [0.0, 0.0, 1.0],
            weight: 0.5,
        };
        let d = sweep.distance(Vec3::new(det::powi(2.0, -1001), 0.0, 0.0));
        let want = det::powi(2.0, 99);
        assert!((d / want - 1.0).abs() < 1e-9, "{d:e} against {want:e}");
    }

    /// #30695 review: the turn about Z of weight 1 with forms `[-1/(2D), 1/(4D), 1/4]`,
    /// `[0, -1/(2D), 1/2]`, `[1/(2D), 1/(4D), 1/4]` at D = 2^600, whose equation is
    /// `(rho/D)^2 - z/D`, against a unit-weight patch with x in [2D, 3D], y in [0, D] and
    /// z = 0, where it is 4 to 10. The radial forms squared (2^-1202) underflowed before
    /// `rho^2` (2^1202) took them back, so every coefficient read zero and the patch passed.
    /// The sphere's own octant, the positive control, is still certified
    /// ([`a_conic_check_holds_to_rounding_on_a_sphere_and_with_huge_forms`]).
    #[test]
    fn a_turn_far_out_with_tiny_radial_forms_is_refused_off_its_section() {
        let d = det::powi(2.0, 600);
        let turn = ConicSection::Turn {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            forms: [
                [-0.5 / d, 0.25 / d, 0.25],
                [0.0, -0.5 / d, 0.5],
                [0.5 / d, 0.25 / d, 0.25],
            ],
            weight: 1.0,
        };
        let off = bilinear([
            [2.0 * d, 0.0, 0.0],
            [3.0 * d, 0.0, 0.0],
            [2.0 * d, d, 0.0],
            [3.0 * d, d, 0.0],
        ]);
        assert!(!lies_on_conic(&off, &turn).unwrap());
    }

    /// #30695 review: the least-weight guard on its own. The strip from (0, 2, z) at weight
    /// d = 1e-170 to (0.4, 0.4, z) at weight 1, against the sweep `(1 - x - y, x, y)` of
    /// weight sqrt(1/2), whose equation `x^2 - 2 (1 - x - y) y` is 0 at (0.4, 0.4) and 4 at
    /// (0, 2). The terms are not small (the coordinates reach 0.4 and W reaches 1), so the
    /// per-term check passes; the coefficient at the light end is about d^2, which rounds
    /// to zero, and the mixed one vanishes with `x = 0` there. Without the guard the strip
    /// passed.
    #[test]
    fn a_net_with_one_end_of_underflowing_weight_is_refused() {
        let d = 1e-170;
        let mut nurb = bilinear([
            [0.0, 2.0, 0.0],
            [0.0, 2.0, 1.0],
            [0.4, 0.4, 0.0],
            [0.4, 0.4, 1.0],
        ])
        .gw_nurb()
        .unwrap()
        .clone();
        for (j, z) in [(0, 0.0), (1, 1.0)] {
            let c = nurb.cpt_mut(0, j).unwrap();
            [c.x, c.y, c.z, c.w] = [0.0, 2.0 * d, z * d, d];
            // the other end at weight 1, marked rational too: a net mixing weights with
            // the non-rational marker is refused before the check runs
            let c = nurb.cpt_mut(1, j).unwrap();
            [c.x, c.y, c.z, c.w] = [0.4, 0.4, z, 1.0];
        }
        let strip = BSplineSurface::from_nurb(nurb, false);
        let section = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(-1.0, -1.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ],
            offsets: [1.0, 0.0, 0.0],
            weight: std::f64::consts::FRAC_1_SQRT_2,
        };
        assert!(!lies_on_conic(&strip, &section).unwrap());
    }

    /// #30695 review: the strip of [`a_net_with_one_end_of_underflowing_weight_is_refused`]
    /// with a light end of weight 1e-20, and of 1e-5, normal doubles whose squares the
    /// least-weight guard lets through. Its coefficients' rounding is set at the heavy end
    /// (about 1e-31 for d = 1e-20), while at the light end the coefficient is `d^2 F` =
    /// 4e-40: the strip, 4 off the section there, passed. A sweep's net whose weights differ
    /// by more than 2^6.5 (their square past 2^13) is now refused.
    #[test]
    fn a_net_whose_weights_differ_by_a_large_ratio_is_refused() {
        for d in [1e-20, 1e-5] {
            let mut nurb = bilinear([
                [0.0, 2.0, 0.0],
                [0.0, 2.0, 1.0],
                [0.4, 0.4, 0.0],
                [0.4, 0.4, 1.0],
            ])
            .gw_nurb()
            .unwrap()
            .clone();
            for (j, z) in [(0, 0.0), (1, 1.0)] {
                let c = nurb.cpt_mut(0, j).unwrap();
                [c.x, c.y, c.z, c.w] = [0.0, 2.0 * d, z * d, d];
                // the other end at weight 1, marked rational too: a net mixing weights with
                // the non-rational marker is refused before the check runs
                let c = nurb.cpt_mut(1, j).unwrap();
                [c.x, c.y, c.z, c.w] = [0.4, 0.4, z, 1.0];
            }
            let strip = BSplineSurface::from_nurb(nurb, false);
            let section = ConicSection::Sweep {
                origin: Vec3::ZERO,
                forms: [
                    Vec3::new(-1.0, -1.0, 0.0),
                    Vec3::new(1.0, 0.0, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                ],
                offsets: [1.0, 0.0, 0.0],
                weight: std::f64::consts::FRAC_1_SQRT_2,
            };
            assert!(!lies_on_conic(&strip, &section).unwrap(), "light end {d:e}");
        }
    }

    /// #30695 review: both sides of the weight-ratio cap, on nets that lie on their section.
    /// The weights `(1, w, 1)` of a conic row become `(1/t, w, t)` under a rational
    /// reparametrisation (the same points, the same surface).
    /// - Swept: at t = 8 the ratio is 64 (amplification 4096) and the net is still
    ///   certified; at t = 16 it is 256 (65536) and is refused, though on the section.
    /// - Turned (the sphere's octant, the section reparametrised; a sphere's turn is even in
    ///   rho, so its residual is the quadratic `G`, held to the turn's cap): at t = 2 the net's
    ///   ratio is 5.7 (amplification about 1024) and it is certified; at t = 4 it is 22.6
    ///   and is refused.
    /// - Below the cap, an off-section net is still refused by the residual itself: the strip
    ///   of [`a_net_whose_weights_differ_by_a_large_ratio_is_refused`] with a light end of
    ///   1/64.
    #[test]
    fn the_weight_ratio_cap_keeps_reparametrised_conics_and_refuses_past_it() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let net = |points: &[Point3], weights: &[f64], (p, q): (usize, usize)| {
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: p,
                v_degree: q,
                control_points: points,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[p + 1, p + 1],
                v_multiplicities: &[q + 1, q + 1],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(weights),
                uv_domain: None,
            })
            .unwrap()
        };
        // the unit quarter x, 1 - x - y, y swept 1 along z, its row weights (1/t, w, t)
        let sweep = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(-1.0, -1.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ],
            offsets: [0.0, 1.0, 0.0],
            weight: w,
        };
        let swept = |t: f64| {
            let mut points = Vec::new();
            let mut weights = Vec::new();
            for &([x, y], ws) in &[([1.0, 0.0], 1.0 / t), ([0.0, 0.0], w), ([0.0, 1.0], t)] {
                for z in [0.0, 1.0] {
                    points.push(Point3::new(x, y, z));
                    weights.push(ws);
                }
            }
            net(&points, &weights, (2, 1))
        };
        assert!(lies_on_conic(&swept(1.0), &sweep).unwrap(), "swept, t = 1");
        assert!(lies_on_conic(&swept(8.0), &sweep).unwrap(), "swept, t = 8");
        assert!(
            !lies_on_conic(&swept(16.0), &sweep).unwrap(),
            "swept, t = 16"
        );
        // the unit sphere's octant, its section reparametrised
        let sphere = ConicSection::Turn {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            forms: [[0.0, -1.0, 1.0], [1.0, 1.0, -1.0], [-1.0, 0.0, 1.0]],
            weight: w,
        };
        let octant = |t: f64| {
            let quarter = [([1.0, 0.0], 1.0), ([1.0, 1.0], w), ([0.0, 1.0], 1.0)];
            let section = [([1.0, 0.0], 1.0 / t), ([1.0, 1.0], w), ([0.0, 1.0], t)];
            let mut points = Vec::new();
            let mut weights = Vec::new();
            for &([rho, z], ws) in &section {
                for &([cx, cy], wc) in &quarter {
                    points.push(Point3::new(rho * cx, rho * cy, z));
                    weights.push(ws * wc);
                }
            }
            net(&points, &weights, (2, 2))
        };
        assert!(
            lies_on_conic(&octant(2.0), &sphere).unwrap(),
            "octant, t = 2"
        );
        assert!(
            !lies_on_conic(&octant(4.0), &sphere).unwrap(),
            "octant, t = 4"
        );
        // below the cap, off the section: refused by the residual
        let d = 1.0 / 64.0;
        let mut nurb = bilinear([
            [0.0, 2.0, 0.0],
            [0.0, 2.0, 1.0],
            [0.4, 0.4, 0.0],
            [0.4, 0.4, 1.0],
        ])
        .gw_nurb()
        .unwrap()
        .clone();
        for (j, z) in [(0, 0.0), (1, 1.0)] {
            let c = nurb.cpt_mut(0, j).unwrap();
            [c.x, c.y, c.z, c.w] = [0.0, 2.0 * d, z * d, d];
            // the other end at weight 1, marked rational too: a net mixing weights with
            // the non-rational marker is refused before the check runs
            let c = nurb.cpt_mut(1, j).unwrap();
            [c.x, c.y, c.z, c.w] = [0.4, 0.4, z, 1.0];
        }
        let strip = BSplineSurface::from_nurb(nurb, false);
        let section = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(-1.0, -1.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ],
            offsets: [1.0, 0.0, 0.0],
            weight: w,
        };
        assert!(
            !lies_on_conic(&strip, &section).unwrap(),
            "off, light end 1/64"
        );
    }

    /// #30695 review: a unit-weight bilinear strip at x in [2, 3], y = 0, z in [-D/2, D/2] is off
    /// the turn `rho^2 + (z / D)^2 = 1` about Z (its residual is at least 3 at any D). With
    /// rho^2 taken as |x|^2 - along^2, at D = 2^40 the two axial squares' rounding was larger
    /// than the whole radial signal, and the strip was certified. The sphere octant (D = 1, on
    /// the section) stays certified.
    #[test]
    fn a_turn_check_keeps_the_radial_signal_of_a_long_thin_turn() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        for d in [1.0, det::powi(2.0, 20), det::powi(2.0, 40)] {
            let turn = ConicSection::Turn {
                origin: Vec3::ZERO,
                axis: Vec3::new(0.0, 0.0, 1.0),
                forms: [[0.0, -1.0 / d, 1.0], [1.0, 1.0 / d, -1.0], [-1.0, 0.0, 1.0]],
                weight: w,
            };
            let (lo, hi) = (-d / 2.0, d / 2.0);
            let strip = bilinear([
                [2.0, 0.0, lo],
                [2.0, 0.0, hi],
                [3.0, 0.0, lo],
                [3.0, 0.0, hi],
            ]);
            assert!(
                !lies_on_conic(&strip, &turn).unwrap(),
                "strip off the turn, D = {d:e}"
            );
        }
    }

    /// #30695 review: forms of 1e250 and 1e308 queried at (1e-170, 1e-170, 0). The affine
    /// values are about (1e80, -2e80, 1e80) times `a / 1e250`, and the gradients about `a`:
    /// `F = 2e160`, `|grad F| = 2 sqrt 2 e330` (for 1e250), so the estimate is about 7.07e-171
    /// at either size. One common scale for both took the gradients to 1 and the values to
    /// 1e-170, whose squares underflowed: the estimate was 0.
    #[test]
    fn a_sweep_s_distance_holds_for_a_tiny_query_against_huge_forms() {
        for a in [1e250, 1e308] {
            let sweep = ConicSection::Sweep {
                origin: Vec3::ZERO,
                forms: [
                    Vec3::new(a, 0.0, 0.0),
                    Vec3::new(-a, -a, 0.0),
                    Vec3::new(0.0, a, 0.0),
                ],
                offsets: [0.0, 1.0, 0.0],
                weight: std::f64::consts::FRAC_1_SQRT_2,
            };
            let d = sweep.distance(Vec3::new(1e-170, 1e-170, 0.0));
            assert!(
                d.is_finite() && (d / 7.07e-171 - 1.0).abs() < 1e-2,
                "forms of {a:e}: {d:e}"
            );
        }
    }

    /// #30695 review: the unit sweep at the origin, where the affine values are (0, 1, 0), so
    /// the weight's term adds nothing to `F` or its gradient: the estimate is `1 / (2 sqrt 2)`
    /// at any weight. At weight 1e170 the middle term, divided by `2 w`, was squared to zero.
    #[test]
    fn a_sweep_s_distance_holds_when_only_the_middle_form_is_active_at_a_huge_weight() {
        for weight in [0.5, 1e170, 1e308] {
            let sweep = ConicSection::Sweep {
                origin: Vec3::ZERO,
                forms: [
                    Vec3::new(1.0, 0.0, 0.0),
                    Vec3::new(-1.0, -1.0, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                ],
                offsets: [0.0, 1.0, 0.0],
                weight,
            };
            let d = sweep.distance(Vec3::ZERO);
            let want = 1.0 / (2.0 * std::f64::consts::SQRT_2);
            assert!(
                (d - want).abs() < 1e-12,
                "weight {weight:e}: {d} against {want}"
            );
        }
    }

    /// #30695 review: a turn about (1, 1, 0) / sqrt 2 queried at (1.3e308, -1.3e308, 0), on
    /// the plane through the origin square to the axis, so the axial coordinate is 0 and the
    /// radius about 1.84e308. The cross product `v x axis` overflows before its length is
    /// taken, and an overflowed one read as a zero radius gave the pole's estimate, 0. The
    /// estimate scales with the query, so it must be 2^1000 times that of the query scaled
    /// down by 2^1000.
    #[test]
    fn a_turn_s_distance_holds_when_its_cross_product_overflows() {
        let turn = ConicSection::Turn {
            origin: Vec3::ZERO,
            axis: Vec3::new(1.0, 1.0, 0.0) * std::f64::consts::FRAC_1_SQRT_2,
            forms: [[0.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 0.0, 1.0]],
            weight: std::f64::consts::FRAC_1_SQRT_2,
        };
        let (big, down) = (1.3e308, det::powi(2.0, -1000));
        let d = turn.distance(Vec3::new(big, -big, 0.0));
        let want = turn.distance(Vec3::new(big * down, -big * down, 0.0)) / down;
        assert!(
            d.is_finite() && want > 0.0 && (d / want - 1.0).abs() < 1e-9,
            "{d:e} against {want:e}"
        );
    }

    /// #30695 review: a bilinear strip at y = 1e-200, x in [5e199, 1e200], z in [0, 1], against
    /// the sweep `x / 1e200`, `1 - x / 1e200 - y / 1e-200`, `y / 1e-200` of weight sqrt(1/2).
    /// The strip is off the conic (its residual runs from about -1 to -2), but the residual
    /// scales the forms by the power of two near the largest, 1e200, and the x coefficient,
    /// 1e-200, became 0: the strip was certified. It is not certified now.
    #[test]
    fn a_conic_check_refuses_forms_that_scaling_would_erase() {
        let section = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(1e-200, 0.0, 0.0),
                Vec3::new(-1e-200, -1e200, 0.0),
                Vec3::new(0.0, 1e200, 0.0),
            ],
            offsets: [0.0, 1.0, 0.0],
            weight: std::f64::consts::FRAC_1_SQRT_2,
        };
        let points = [
            Point3::new(5e199, 1e-200, 0.0),
            Point3::new(5e199, 1e-200, 1.0),
            Point3::new(1e200, 1e-200, 0.0),
            Point3::new(1e200, 1e-200, 1.0),
        ];
        let strip = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        assert!(
            !lies_on_conic(&strip, &section).unwrap(),
            "a strip off the conic"
        );
    }

    /// #30695 review: forms of 1e308 overflow `f1 . v` itself at (1, 1, 0), before
    /// `first_order` can scale, and the estimate was infinite. With the forms and the query
    /// scaled first it is about sqrt(1/2) again, as at forms of 1e70.
    #[test]
    fn a_sweep_s_distance_holds_when_its_affine_values_overflow() {
        let a = 1e308;
        let sweep = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(a, 0.0, 0.0),
                Vec3::new(-a, -a, 0.0),
                Vec3::new(0.0, a, 0.0),
            ],
            offsets: [0.0, 1.0, 0.0],
            weight: std::f64::consts::FRAC_1_SQRT_2,
        };
        let d = sweep.distance(Vec3::new(1.0, 1.0, 0.0));
        assert!(
            d.is_finite() && (d - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-6,
            "{d}"
        );
    }

    /// #30695 review: the unit sphere's turn with its radial and axial coefficients divided
    /// by 2^1022, queried at (1.3e308, 1.3e308, 0): the radius, about 1.84e308, passes
    /// `f64::MAX`, and both branches were infinite. The estimate scales with the query, so it
    /// must be 2^1000 times that of the same section and query both scaled down by 2^1000.
    #[test]
    fn a_turn_s_distance_holds_when_its_radius_overflows() {
        let turn = |scale: f64| ConicSection::Turn {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            forms: [
                [0.0, -1.0 / scale, 1.0],
                [1.0 / scale, 1.0 / scale, -1.0],
                [-1.0 / scale, 0.0, 1.0],
            ],
            weight: std::f64::consts::FRAC_1_SQRT_2,
        };
        let (big, down) = (1.3e308, det::powi(2.0, -1000));
        let d = turn(det::powi(2.0, 1022)).distance(Vec3::new(big, big, 0.0));
        let want = turn(det::powi(2.0, 22)).distance(Vec3::new(big * down, big * down, 0.0)) / down;
        assert!(
            d.is_finite() && want.is_finite() && (d / want - 1.0).abs() < 1e-9,
            "{d:e} against {want:e}"
        );
    }

    /// #30695 review: a turn about (1, 1, 0) / sqrt 2 of the meridian triangle (6, 0),
    /// (4, 0), (4, sqrt 2 D) with weight sqrt(1/2), queried at (D, D, 4): its last foot, at
    /// radius 4 and height sqrt 2 D. At D = 2^53 the radius as the length of `v - axis z` took
    /// the axial rounding, (-2, -2, 4), and the estimate was about 1.27; as the length of
    /// `v x axis` it is 4, and the estimate 0 to rounding.
    #[test]
    fn a_turn_s_distance_takes_its_radius_without_the_axial_rounding() {
        let d = det::powi(2.0, 53);
        let turn = ConicSection::Turn {
            origin: Vec3::ZERO,
            axis: Vec3::new(1.0, 1.0, 0.0) * std::f64::consts::FRAC_1_SQRT_2,
            forms: barycentric([6.0, 0.0], [4.0, 0.0], [4.0, std::f64::consts::SQRT_2 * d]),
            weight: std::f64::consts::FRAC_1_SQRT_2,
        };
        let e = turn.distance(Vec3::new(d, d, 4.0));
        assert!(e < 1e-6, "{e}");
    }

    /// #30695 review: the quarter conic `x / D`, `1 - x / D - y`, `y` of weight sqrt(1/2) at
    /// D = 1e200. A unit-weight patch at y = 1 with x in [D / 2, D] is off it (coefficients
    /// about -1 to -0.75 at D = 1), but a scale taken from the coordinates alone shrank the
    /// terms to 1e-200 and their products to zero, so it passed. The section's own sweep at
    /// that size, from (D, 0) through the corner (0, 0) to (0, 1), still lies on it.
    #[test]
    fn a_conic_check_scales_by_its_terms_not_its_coordinates() {
        let (big, w) = (1e200, std::f64::consts::FRAC_1_SQRT_2);
        let section = ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(1.0 / big, 0.0, 0.0),
                Vec3::new(-1.0 / big, -1.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ],
            offsets: [0.0, 1.0, 0.0],
            weight: w,
        };
        let off = bilinear([
            [big / 2.0, 1.0, 0.0],
            [big, 1.0, 0.0],
            [big / 2.0, 1.0, 1.0],
            [big, 1.0, 1.0],
        ]);
        assert!(
            !lies_on_conic(&off, &section).unwrap(),
            "a patch off the conic at 1e200"
        );
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for &([x, y], ws) in &[([big, 0.0], 1.0), ([0.0, 0.0], w), ([0.0, 1.0], 1.0)] {
            for z in [0.0, 0.5, 1.0] {
                points.push(Point3::new(x, y, z));
                weights.push(ws);
            }
        }
        let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 2,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[3, 3],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&weights),
            uv_domain: None,
        })
        .unwrap();
        assert!(
            lies_on_conic(&net, &section).unwrap(),
            "the section's own sweep at 1e200"
        );
    }

    /// #30695 review: the unit sphere's turn moved D = 2^30 along its axis (forms
    /// `[0, -1, D + 1]`, `[1, 1, -D - 1]`, `[-1, 0, 1]`). A unit-weight patch at z = D with x
    /// in [2, 3] is at least one unit off the sphere, but checked from the turn's origin its
    /// terms of size D^2 hid that in their rounding, and it passed. Checked from the point of
    /// the axis level with the patch it is refused, and the sphere's octant moved by D still
    /// lies on it.
    #[test]
    fn a_turn_far_along_its_axis_is_checked_level_with_the_patch() {
        let (d, w) = (det::powi(2.0, 30), std::f64::consts::FRAC_1_SQRT_2);
        let sphere = ConicSection::Turn {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            forms: [[0.0, -1.0, d + 1.0], [1.0, 1.0, -d - 1.0], [-1.0, 0.0, 1.0]],
            weight: w,
        };
        let off = bilinear([[2.0, 0.0, d], [3.0, 0.0, d], [2.0, 1.0, d], [3.0, 1.0, d]]);
        assert!(
            !lies_on_conic(&off, &sphere).unwrap(),
            "a patch off the moved sphere"
        );
        let quarter = [([1.0, 0.0], 1.0), ([1.0, 1.0], w), ([0.0, 1.0], 1.0)];
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for &([rho, z], ws) in &quarter {
            for &([cx, cy], wc) in &quarter {
                points.push(Point3::new(rho * cx, rho * cy, z + d));
                weights.push(ws * wc);
            }
        }
        let octant = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 2,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[3, 3],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&weights),
            uv_domain: None,
        })
        .unwrap();
        assert!(
            lies_on_conic(&octant, &sphere).unwrap(),
            "the sphere's octant moved by D"
        );
    }

    /// #30689 review: the quarter conic `x`, `1 - x - y`, `y` of weight `w = sqrt(1/2)`
    /// swept along Z, whose forms do not use Z. Against a section of weight `1.01 w` its
    /// largest residual coefficient is about 0.0067, refused at length 5 and, now that Z's
    /// extent no longer enters the rounding, at length 1e6 too, where the shared extent took
    /// the tolerance to about 0.057. The section of the sweep's own weight still holds at
    /// both lengths.
    #[test]
    fn a_long_sweep_does_not_widen_the_conic_check() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let section = |weight: f64| ConicSection::Sweep {
            origin: Vec3::ZERO,
            forms: [
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(-1.0, -1.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ],
            offsets: [0.0, 1.0, 0.0],
            weight,
        };
        for length in [5.0, 1e6] {
            let mut points = Vec::new();
            let mut weights = Vec::new();
            for ([x, y], wc) in [([1.0, 0.0], 1.0), ([0.0, 0.0], w), ([0.0, 1.0], 1.0)] {
                for z in [0.0, length] {
                    points.push(Point3::new(x, y, z));
                    weights.push(wc);
                }
            }
            let swept = BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 2,
                v_degree: 1,
                control_points: &points,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[3, 3],
                v_multiplicities: &[2, 2],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&weights),
                uv_domain: None,
            })
            .unwrap();
            assert!(
                lies_on_conic(&swept, &section(w)).unwrap(),
                "its own section, length {length:e}"
            );
            assert!(
                !lies_on_conic(&swept, &section(1.01 * w)).unwrap(),
                "weight 1.01 w, length {length:e}"
            );
        }
    }

    /// [`off_surface_bound`] of a plane patch a known distance off a plane: the bilinear
    /// patch at x = 2 (y, z from 0 to 1) lies 0.5 from the plane x = 1.5, and its equation
    /// is linear in the homogeneous coordinates (weights 1), so the bound is 0.5 within a
    /// few roundings (PROVEN: never below the true distance), and on the plane x = 2 only
    /// the counted rounding (the slack `2 γ₄₈ · 4 · 2 ≈ 8.5e-14`, `4 = |H|∞ + |O|∞ W`, plus
    /// the coefficients' `τ = γ₃₂ · 4 ≈ 1.4e-14`, under 2e-13). Not a number in a control
    /// point or in the equation has no bound. Cut from a net a million times larger, the
    /// same patch carries that net's rounding: at least `2 γ₄₈ · 2e6 · 2 ≈ 4.3e-8`.
    #[test]
    fn a_plane_patch_off_a_plane_is_bounded_by_its_distance() {
        let patch = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &[
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(2.0, 1.0, 0.0),
                Point3::new(2.0, 0.0, 1.0),
                Point3::new(2.0, 1.0, 1.0),
            ],
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0; 4]),
            uv_domain: None,
        })
        .unwrap();
        let plane = |x: f64| Implicit::Plane {
            origin: Vec3::new(x, 0.0, 0.0),
            normal: Vec3::X,
        };
        let off = off_surface_bound(&patch, &plane(1.5), &patch)
            .unwrap()
            .unwrap();
        assert!((0.5..=0.5 * (1.0 + 1e-12)).contains(&off), "{off:e}");
        let on = off_surface_bound(&patch, &plane(2.0), &patch)
            .unwrap()
            .unwrap();
        assert!((0.0..=2e-13).contains(&on), "{on:e}");
        let large = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &[
                Point3::new(2e6, 0.0, 0.0),
                Point3::new(2e6, 1.0, 0.0),
                Point3::new(2e6, 0.0, 1.0),
                Point3::new(2e6, 1.0, 1.0),
            ],
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0; 4]),
            uv_domain: None,
        })
        .unwrap();
        let from_large = off_surface_bound(&patch, &plane(2.0), &large)
            .unwrap()
            .unwrap();
        assert!(from_large >= 2.0 * gamma(48) * 2e6 * 2.0, "{from_large:e}");
        // (not a number in the equation, or in a control point)
        let nan_plane = Implicit::Plane {
            origin: Vec3::new(f64::NAN, 0.0, 0.0),
            normal: Vec3::X,
        };
        assert_eq!(off_surface_bound(&patch, &nan_plane, &patch).unwrap(), None);
        assert_eq!(
            off_surface_bound(&patch, &cone(1.0, f64::NAN), &patch).unwrap(),
            None
        );
        let nan_patch = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &[
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(f64::NAN, 1.0, 0.0),
                Point3::new(2.0, 0.0, 1.0),
                Point3::new(2.0, 1.0, 1.0),
            ],
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0; 4]),
            uv_domain: None,
        });
        // (a patch so small that its coefficients' rounding `τ` is below
        // `MIN_POSITIVE / ε`, where underflow is outside the `γ` model: no bound)
        let tiny = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &[
                Point3::new(2e-300, 0.0, 0.0),
                Point3::new(2e-300, 1e-300, 0.0),
                Point3::new(2e-300, 0.0, 1e-300),
                Point3::new(2e-300, 1e-300, 1e-300),
            ],
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0; 4]),
            uv_domain: None,
        })
        .unwrap();
        let tiny_plane = Implicit::Plane {
            origin: Vec3::new(1.5e-300, 0.0, 0.0),
            normal: Vec3::X,
        };
        assert_eq!(off_surface_bound(&tiny, &tiny_plane, &tiny).unwrap(), None);
        // (not a number in one coordinate of a source point outside the patch, the others
        // finite: `max` would hide it, and the source's size would not be a number)
        let mut source = patch.gw_nurb().unwrap().clone();
        source.cpt_mut(0, 1).unwrap().x = f64::NAN;
        let source = BSplineSurface::from_nurb(source, true);
        assert_eq!(
            off_surface_bound(&patch, &plane(1.5), &source).unwrap(),
            None
        );
        // (a surface that cannot be made from it is refused earlier, as well)
        if let Ok(nan_patch) = nan_patch {
            assert_eq!(
                off_surface_bound(&nan_patch, &plane(2.0), &nan_patch).unwrap_or(None),
                None
            );
        }
    }

    /// [`off_surface_bound`] of a cylinder r 50, z 0 to 100, as the kernel stores it (a
    /// rational form, exact in exact arithmetic): within roundings of 0 against its own
    /// equation, and against the cylinders r 50 ∓ 1e-3 about the same axis, which every
    /// point of it lies exactly 1e-3 from, at least 1e-3 (PROVEN: never below the true
    /// distance) and at most 5e-3: `|ρ² − ρ_P²| / ρ_P` is `(ρ + ρ_P) / ρ_P ≈ 2` times the
    /// distance, and the rational form's weights 1 and √2/2 give coefficients up to `W₀⁻² =
    /// 2` times the values (ARGUED, so about 4e-3).
    #[test]
    fn a_cylinder_is_bounded_by_its_distance_from_a_coaxial_cylinder() {
        let k = Kernel::default();
        let s = Surface::from(ap::create_cylinder_surface(&k, Point3::ZERO, 50.0, 100.0).unwrap());
        let (form, own) = form_and_equation(&k, &s);
        let on = off_surface_bound(&form, &own, &form).unwrap().unwrap();
        assert!((0.0..=1e-9).contains(&on), "{on:e}");
        for r in [50.0 - 1e-3, 50.0 + 1e-3] {
            let off = off_surface_bound(&form, &cone(r, 0.0), &form)
                .unwrap()
                .unwrap();
            assert!((1e-3..=5e-3).contains(&off), "{r} {off:e}");
        }
    }

    /// [`off_surface_bound`] of a frustum r 50 at z 0 to r 30 at z 100 as the kernel
    /// stores it: within roundings of 0 against its own equation; against the cone of the
    /// same axis and angle shifted out by 1e-3 in radius (every point of the frustum is
    /// 1e-3 · cos(semi-angle) from it), at least that distance (PROVEN) and at most eight
    /// times it: `|ρ² − ρ_P²|` is up to `(50 + 50)` times the radial offset and is divided
    /// by the least radius 30, the weights give up to 2 more, and the radial offset is
    /// `√(1 + t²)` times the distance (ARGUED, so about 6.8; MEASURED 6.80). A sphere's
    /// equation has no bound (`None`).
    #[test]
    fn a_cone_is_bounded_by_its_distance_from_a_shifted_cone() {
        let k = Kernel::default();
        let s =
            Surface::from(ap::create_cone_surface(&k, Point3::ZERO, 50.0, 30.0, 100.0).unwrap());
        let (form, own) = form_and_equation(&k, &s);
        let on = off_surface_bound(&form, &own, &form).unwrap().unwrap();
        assert!((0.0..=1e-9).contains(&on), "{on:e}");
        let Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } = own
        else {
            panic!("{own:?}");
        };
        let shifted = Implicit::Cone {
            origin,
            axis,
            radius: radius + 1e-3,
            tan_angle,
        };
        let d = 1e-3 / (1.0 + tan_angle * tan_angle).sqrt();
        let off = off_surface_bound(&form, &shifted, &form).unwrap().unwrap();
        assert!(d <= off && off <= 8.0 * d, "{d:e} {off:e}");
        let sphere = Implicit::Sphere {
            centre: Vec3::ZERO,
            radius: 50.0,
        };
        assert_eq!(off_surface_bound(&form, &sphere, &form).unwrap(), None);
    }

    /// solidcore#3472: [`cone_radius_floor`] of the frustum r 50 at z 0 to r 30 at z 100
    /// against its own equation is its least radius 30, less only its roundings (PROVEN:
    /// at most 30, the floor encloses it). Cut at half the generator's span (`net_cut`),
    /// each half's floor is its own least radius, 40 below and 30 above (whichever end the
    /// generator starts at), the 40 less what the cut reaches past the half: `net_cut` cuts
    /// a box widened by `2e-8 (1 + |bound|)` past the extraction's snapping (MEASURED
    /// 39.9999998). Against the same cone narrowed by 40 (radii 10 to −10) the
    /// frustum runs through the apex onto the other nappe, and the floor is negative,
    /// about −10. A sphere's equation is not a cone (`None`).
    #[test]
    fn a_cone_radius_floor_is_the_least_radius_over_the_net() {
        use crate::boolean::topology_intersector::curved_strip::net_cut;
        let k = Kernel::default();
        let s =
            Surface::from(ap::create_cone_surface(&k, Point3::ZERO, 50.0, 30.0, 100.0).unwrap());
        let (form, own) = form_and_equation(&k, &s);
        let near = |got: f64, want: f64| want - 1e-9 <= got && got <= want;
        let whole = cone_radius_floor(&form, &own, &form).unwrap().unwrap();
        assert!(near(whole, 30.0), "{whole}");
        // the generator runs along v unless the parameters are swapped: cut its span in two
        // and find the halves' floors 40 and 30 in some order
        let dom = form.natural_uv_domain();
        let halves = [(0.0, 0.5), (0.5, 1.0)].map(|(a, b)| {
            [
                Extent2d::from_bounds(
                    dom.min().x,
                    dom.v_interval().evaluate(a),
                    dom.max().x,
                    dom.v_interval().evaluate(b),
                ),
                Extent2d::from_bounds(
                    dom.u_interval().evaluate(a),
                    dom.min().y,
                    dom.u_interval().evaluate(b),
                    dom.max().y,
                ),
            ]
        });
        let floors = |i: usize| {
            let mut got = halves.map(|h| {
                let cut = BSplineSurface::from_nurb(net_cut(&form, &h[i]).unwrap(), true);
                cone_radius_floor(&cut, &own, &form).unwrap().unwrap()
            });
            got.sort_by(f64::total_cmp);
            got
        };
        let [low, high] = [floors(0), floors(1)]
            .into_iter()
            .find(|f| f[1] > 35.0)
            .unwrap();
        // (the cut half reaches past the middle by the widening, where the radius is lower)
        let past = |got: f64, want: f64| want - 1e-6 <= got && got <= want;
        assert!(near(low, 30.0) && past(high, 40.0), "{low} {high}");
        let Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } = own
        else {
            panic!("{own:?}");
        };
        let narrowed = Implicit::Cone {
            origin,
            axis,
            radius: radius - 40.0,
            tan_angle,
        };
        let through = cone_radius_floor(&form, &narrowed, &form).unwrap().unwrap();
        assert!(near(through, -10.0), "{through}");
        let sphere = Implicit::Sphere {
            centre: Vec3::ZERO,
            radius: 50.0,
        };
        assert_eq!(cone_radius_floor(&form, &sphere, &form).unwrap(), None);
    }

    /// A homogeneous point and the length of the longest chain of
    /// [`CPoint::combine2`](crate::nurbs::math::CPoint::combine2) levels behind it.
    type Tracked = (crate::nurbs::math::CPoint, usize);

    fn mix(a: f64, x: Tracked, b: f64, y: Tracked) -> Tracked {
        (
            crate::nurbs::math::CPoint::combine2(a, x.0, b, y.0),
            x.1.max(y.1) + 1,
        )
    }

    /// One column (or row) of `extract_patch` over `[a, b]`, its loops as written there
    /// (`a`, `b` inside the domain and off the knots, so nothing snaps).
    fn extract_line(pts: &[Tracked], p: usize, u: &[f64], a: f64, b: f64) -> Vec<Tracked> {
        use crate::nurbs::knots::{KnotVector, Side};
        let kv = KnotVector::from_slice(u).unwrap();
        let (span_l, mul) = kv.find_span_and_mult(p, a, Side::Left).unwrap();
        let (span_r, mur) = kv.find_span_and_mult(p, b, Side::Left).unwrap();
        let (p, span_l, mul, span_r, mur) = (
            p as isize,
            span_l as isize,
            mul as isize,
            span_r as isize,
            mur as isize,
        );
        let at = |i: isize| u[i as usize];
        let (is, ie) = (span_l - p, span_r - mur);
        let n = ie - is;
        let mut aw: Vec<Tracked> = pts[is as usize..=ie as usize].to_vec();
        let ll = span_l - p;
        for i in 1..=p - mul {
            for j in 0..=p - i - mul {
                let left = at(ll + i + j);
                let alf = (a - left) / (at(span_l + j + 1) - left);
                let (j, oma) = (j as usize, 1.0 - alf);
                aw[j] = mix(alf, aw[j + 1], oma, aw[j]);
            }
        }
        let (lr, lk) = (span_r - p, n - p + mur);
        for i in 1..=p - mur {
            let mut j = p - i - mur;
            while j >= 0 {
                let k = (lk + i + j) as usize;
                let left = at(lr + i + j).max(a);
                let alf = (b - left) / (at(span_r + j + 1) - left);
                aw[k] = mix(alf, aw[k], 1.0 - alf, aw[k - 1]);
                j -= 1;
            }
        }
        aw
    }

    /// One column (or row) of [`decompose_to_bez`], its loops as written there: the
    /// Bézier segments.
    fn decompose_line(pts: &[Tracked], p: usize, u: &[f64]) -> Vec<Vec<Tracked>> {
        let r = u.len() - 1;
        let mut bw: Vec<Tracked> = pts[..=p].to_vec();
        let mut nbw = bw.clone();
        let (mut al, mut om) = (vec![0.0; p], vec![0.0; p]);
        let (mut isu, mut ieu) = (p, p + 1);
        let mut out = Vec::new();
        while ieu < r {
            let i0 = ieu;
            while ieu < r && u[ieu] == u[ieu + 1] {
                ieu += 1;
            }
            let mlu = ieu - i0 + 1;
            // (the last strip ends at the clamped end, `mlu = p + 1`: no insertion, and
            // nothing is saved)
            let ru = p.saturating_sub(mlu);
            if mlu < p {
                let num = u[ieu] - u[isu];
                for i in (mlu + 1..=p).rev() {
                    let x = num / (u[isu + i] - u[isu]);
                    al[i - mlu - 1] = x;
                    om[i - mlu - 1] = 1.0 - x;
                }
                for i in 1..=ru {
                    let su = mlu + i;
                    for j in (su..=p).rev() {
                        bw[j] = mix(al[j - su], bw[j], om[j - su], bw[j - 1]);
                    }
                    if ieu < r {
                        nbw[ru - i] = bw[p];
                    }
                }
            }
            out.push(bw.clone());
            if ieu < r {
                for i in ru..=p {
                    nbw[i] = pts[ieu - p + i];
                }
            }
            isu = ieu;
            ieu += 1;
            core::mem::swap(&mut bw, &mut nbw);
        }
        out
    }

    /// The deepest chain over the Bézier patches of `net` (rows u, columns v), decomposed
    /// as [`decompose_to_bez`] does, each point checked bit-equal to `real`'s.
    fn deepest(
        net: &[Vec<Tracked>],
        p: usize,
        q: usize,
        u: &[f64],
        v: &[f64],
        real: &[Vec<crate::nurbs::srf_basic::Surface>],
    ) -> usize {
        let cols: Vec<Vec<Vec<Tracked>>> = (0..net[0].len())
            .map(|l| {
                let col: Vec<Tracked> = net.iter().map(|row| row[l]).collect();
                decompose_line(&col, p, u)
            })
            .collect();
        let mut depth = 0;
        for (iu, real_row) in real.iter().enumerate() {
            assert_eq!(cols[0].len(), real.len());
            for k in 0..=p {
                let row: Vec<Tracked> = cols.iter().map(|c| c[iu][k]).collect();
                let segs = decompose_line(&row, q, v);
                assert_eq!(segs.len(), real_row.len());
                for (seg, patch) in segs.iter().zip(real_row) {
                    let got: Vec<_> = patch.rows().nth(k).unwrap().to_vec();
                    let want: Vec<_> = seg.iter().map(|t| t.0).collect();
                    assert_eq!(got, want, "p {p} q {q} strip {iu} row {k}");
                    depth = seg.iter().fold(depth, |d, t| d.max(t.1));
                }
            }
        }
        depth
    }

    /// B7 of #18612's review: [`off_surface_bound`]'s `γ` covers the longest chain of
    /// knot-insertion levels its patches carry. For degrees 1 to 10 in u and v, on
    /// nets with simple interior knots (where the decomposition's chains through saved
    /// points are longest, `p (p − 1) / 2`) and with knots of mixed multiplicity, the
    /// loops of `extract_patch` and [`decompose_to_bez`] run on tracked points (bit-equal
    /// to the real ones), from the net itself (`form` as its own `source`) and from every
    /// patch cut from inside one span to inside the same or a later one. The deepest chain
    /// `L` must be within [`insertion_levels`] and `γ`'s index at least `8 L + 9` (eight
    /// roundings a level, one for the size's feedback, eight for the coefficients'
    /// scale). MEASURED: simple knots give the decomposition alone exactly
    /// `p (p − 1) / 2 + q (q − 1) / 2`, the cut patches 4 levels at `(1, 1)` (the count's
    /// 4), 41 at `(9, 1)` and 96 at `(10, 10)` (counted 130). The count before r4,
    /// `32 (p + q) + 8` from `L ≤ 4 (p + q) − 4`, fails it from `(1, 9)` and `(9, 1)`.
    #[test]
    fn the_rounding_count_covers_the_insertion_chains() {
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as Net;
        use crate::nurbs::srf_tool::p1::extract_patch;
        // clamped knots on [0, spans] with interior multiplicities `mults`
        let knots = |p: usize, mults: &[usize]| {
            let mut u = vec![0.0; p + 1];
            for (i, &m) in mults.iter().enumerate() {
                let t = (i + 1) as f64 + 0.13 * ((i * 7) % 5) as f64;
                u.extend(std::iter::repeat_n(t, m.min(p)));
            }
            let end = (mults.len() + 1) as f64 + 0.5;
            u.extend(std::iter::repeat_n(end, p + 1));
            u
        };
        let mut worst = 0;
        for p in 1..=10_usize {
            for q in 1..=10_usize {
                let simple = |d: usize| vec![1; d + 2];
                let mixed = |d: usize| (0..d + 3).map(|i| [1, 2, 1, 3][i % 4]).collect::<Vec<_>>();
                for (mu, mv) in [(simple(p), simple(q)), (mixed(p), mixed(q))] {
                    let (u, v) = (knots(p, &mu), knots(q, &mv));
                    let (rows, cols) = (u.len() - p - 1, v.len() - q - 1);
                    let net: Vec<Vec<CPoint>> = (0..rows)
                        .map(|i| {
                            (0..cols)
                                .map(|j| {
                                    let (x, y) = (i as f64, j as f64);
                                    let w = 1.0 + 0.25 * det::sin(1.3 * x + 0.7 * y).abs();
                                    CPoint::new(
                                        w * (x + 0.1 * det::sin(y)),
                                        w * (y + 0.1 * det::cos(x)),
                                        w * det::sin(0.3 * x * y),
                                        w,
                                    )
                                })
                                .collect()
                        })
                        .collect();
                    let tracked: Vec<Vec<Tracked>> = net
                        .iter()
                        .map(|row| row.iter().map(|&c| (c, 0)).collect())
                        .collect();
                    let source = Net::new(net, p, q, u.clone(), v.clone()).unwrap();
                    // the net decomposed as it is
                    let own = deepest(&tracked, p, q, &u, &v, &decompose_to_bez(&source).unwrap());
                    // patches cut from it, each from inside a span to inside a later one
                    // (or the same), the same choice in u and v: the extraction's chains
                    // feed the decomposition's
                    let spans = |k: &[f64], d: usize| -> Vec<usize> {
                        (d..k.len() - d - 1).filter(|&i| k[i] < k[i + 1]).collect()
                    };
                    let (su, sv) = (spans(&u, p), spans(&v, q));
                    let inside = |k: &[f64], i: usize, f: f64| k[i] + f * (k[i + 1] - k[i]);
                    let mut from_cut = 0;
                    for a in 0..su.len().max(sv.len()) {
                        for b in a..su.len().max(sv.len()) {
                            let pick = |s: &[usize], i: usize| s[i.min(s.len() - 1)];
                            let (ul, ur) = (
                                inside(&u, pick(&su, a), 0.37),
                                inside(&u, pick(&su, b), 0.61),
                            );
                            let (vl, vr) = (
                                inside(&v, pick(&sv, a), 0.41),
                                inside(&v, pick(&sv, b), 0.58),
                            );
                            let rect = crate::nurbs::geom::Rectangle {
                                ul,
                                ur,
                                vb: vl,
                                vt: vr,
                            };
                            let cut = extract_patch(&source, rect).unwrap();
                            let (_, _, cr, cs) = cut.array_sizes();
                            let aw: Vec<Vec<Tracked>> = (0..cols)
                                .map(|l| {
                                    let col: Vec<Tracked> =
                                        tracked.iter().map(|row| row[l]).collect();
                                    extract_line(&col, p, &u, ul, ur)
                                })
                                .collect();
                            let cut_net: Vec<Vec<Tracked>> = (0..aw[0].len())
                                .map(|i| {
                                    let row: Vec<Tracked> = aw.iter().map(|c| c[i]).collect();
                                    extract_line(&row, q, &v, vl, vr)
                                })
                                .collect();
                            let real: Vec<Vec<CPoint>> =
                                cut.rows().map(<[CPoint]>::to_vec).collect();
                            let mirror: Vec<Vec<CPoint>> = cut_net
                                .iter()
                                .map(|row| row.iter().map(|t| t.0).collect())
                                .collect();
                            assert_eq!(real, mirror, "p {p} q {q} box {a} {b}: the extraction");
                            from_cut = from_cut.max(deepest(
                                &cut_net,
                                p,
                                q,
                                &cut.u_knots()[..=cr],
                                &cut.v_knots()[..=cs],
                                &decompose_to_bez(&cut).unwrap(),
                            ));
                        }
                    }
                    let chain = own.max(from_cut);
                    worst = worst.max(chain);
                    assert!(
                        chain <= insertion_levels(p, q),
                        "p {p} q {q}: {chain} levels, {} counted",
                        insertion_levels(p, q)
                    );
                    assert!(
                        rounding_index(p, q) >= 8 * chain + 9,
                        "p {p} q {q}: γ index {} below 8 · {chain} + 9",
                        rounding_index(p, q)
                    );
                    // (simple knots: the decomposition alone reaches its count)
                    if mu.iter().all(|&m| m == 1) && mv.iter().all(|&m| m == 1) {
                        assert_eq!(own, p * (p - 1) / 2 + q * (q - 1) / 2, "p {p} q {q}");
                    }
                }
            }
        }
        assert_eq!(worst, 96, "the deepest chain, at (10, 10)");
    }

    /// A drafted cylinder whose cone support starts the face at a different meridian.
    #[test]
    fn offset_seam_keeps_the_drafted_cone_sweep_and_step_points() {
        let k = Kernel::default();
        let placement = Axis2Placement::IDENTITY;
        let radius = 5.0_f64;
        let height = 8.0_f64;
        let angle_deg = -1.0_f64;
        let slope = det::tan(angle_deg.to_radians());
        let support = AnalyticSupport::Cone {
            placement,
            base_radius: radius,
            semi_angle_deg: angle_deg,
        };

        for (start, span, expected_min, expected_max) in [
            (0.0_f64, 270.0, 0.0, 270.0),
            (90.0, 270.0, 90.0, 360.0),
            (90.0, 315.0, -270.0, 45.0),
        ] {
            let (x, y) = if start == 0.0 {
                (placement.x_axis(), placement.y_axis())
            } else {
                (placement.y_axis(), -placement.x_axis())
            };
            let mut cylinder = Cone::new_cylinder_bounded(
                placement.origin(),
                x,
                y,
                radius,
                0.0,
                span,
                height,
                false,
                false,
                false,
            );
            cylinder.make_nurb(&k).unwrap();
            let drafted = cylinder.lean_cylinder(&k, slope, 0.0).unwrap();
            let form = drafted.rev.base().copy();
            let (raw_min, raw_max) = sweep_about(&placement, drafted.rev.swap_uv, &form)
                .unwrap()
                .expect("recover cone meridians");
            assert!((raw_min - start).abs() < 1e-8);
            assert!((raw_max - (start + span)).abs() < 1e-8);
            let placed = support.place_on(&k, &form).expect("place drafted cone");
            assert_eq!(AnalyticSupport::of(&placed), Some(support));
            let SurfaceKind::Cone(cone) = placed.kind() else {
                panic!("expected analytic cone");
            };
            let angles = cone.rev.anal_uv_domain;
            assert!(
                (angles.u_min() - expected_min).abs() < 1e-8
                    && (angles.u_max() - expected_max).abs() < 1e-8,
                "CONE DOMAIN: {start} + {span} returned {angles:?}"
            );
            let domain = form.natural_uv_domain();
            for u in [0.1, 0.3, 0.6, 0.9] {
                for v in [0.2, 0.7] {
                    let uv = domain.evaluate(u, v);
                    let step = placed.convert_uv_from_nurbs_to_step(&k, uv).unwrap();
                    let actual = placed.evaluate_step_point(&k, step).unwrap();
                    let expected = form.evaluate_point(uv).unwrap();
                    assert!((actual - expected).length() < 1e-9);
                }
            }
            eprintln!("CONE PASS: {start} + {span} retained label, span, and STEP points");
        }
    }

    /// #25712: a near-semicircular cylinder whose `reparam_mult_knots` placed unequal interior
    /// double knots builds as a drafted cone via `exact_form_converter`, round-trips its label,
    /// and both a turned support frame (#2588) and a Moebius-reparametrised span are still
    /// refused.
    #[test]
    fn drafted_near_semicircle_cone_builds_and_refuses_moebius() {
        use crate::kernel::KernelOptions;
        use crate::nurbs::math::CPoint;
        let k = Kernel::new(&KernelOptions::default());
        let placement = Axis2Placement::IDENTITY;
        let radius = 5.0_f64;
        let height = 8.0_f64;
        let angle_rad = 1.0_f64.to_radians();
        let slope = -det::tan(angle_rad);

        for eps in [2.834e-12_f64, -4.006e-12_f64] {
            let sweep_deg = (PI + eps).to_degrees();
            let mut cyl = Cone::new_cylinder_bounded(
                placement.origin(),
                placement.x_axis(),
                placement.y_axis(),
                radius,
                0.0,
                sweep_deg,
                height,
                false,
                false,
                false,
            );
            cyl.make_nurb(&k).unwrap();
            let leaned = cyl.lean_cylinder(&k, slope, 0.0).unwrap();
            let form = leaned.rev.base().copy();
            let support = AnalyticSupport::Cone {
                placement,
                base_radius: radius,
                semi_angle_deg: -1.0,
            };
            let built = support.build(&k, form.copy()).unwrap();
            assert_eq!(AnalyticSupport::of(&built), Some(support));
            // Check interior evaluation at both spans.
            let dom = form.natural_uv_domain();
            for fu in [0.15, 0.37, 0.63, 0.85] {
                for fv in [0.2, 0.8] {
                    let uv = dom.evaluate(fu, fv);
                    let got = built.evaluate_point(&k, uv).unwrap();
                    let want = form.evaluate_point(uv).unwrap();
                    let off = (got - want).length();
                    assert!(
                        off <= 64.0 * f64::EPSILON * 10.0,
                        "eps={eps:e}: off={off:e}"
                    );
                }
            }
            // Turning the support frame by 1e-6 rad about its axis must still be refused (#2588).
            let (ct, st) = (det::cos(1e-6_f64), det::sin(1e-6_f64));
            let turned_support = AnalyticSupport::Cone {
                placement: Axis2Placement::new(
                    placement.origin(),
                    placement.x_axis() * ct + placement.y_axis() * st,
                    -placement.x_axis() * st + placement.y_axis() * ct,
                ),
                base_radius: radius,
                semi_angle_deg: -1.0,
            };
            assert!(
                turned_support.build(&k, form).is_err(),
                "eps={eps:e}: turned support frame must be refused"
            );
        }

        // A Moebius reparametrisation of the sweep span must still be refused.
        for c in [2.0_f64, 1.0 + 1e-6] {
            let w = core::f64::consts::FRAC_1_SQRT_2 * c;
            let arc = [(2.0, 0.0, 1.0), (2.0, 2.0, w), (0.0, 2.0, c * c)];
            let rows: Vec<Vec<CPoint>> = [0.0, 5.0]
                .iter()
                .map(|&z| {
                    arc.iter()
                        .map(|&(x, y, wt)| CPoint::new(x * wt, y * wt, z * wt, wt))
                        .collect()
                })
                .collect();
            let nurb = crate::nurbs::srf_basic::Surface::new(
                rows,
                1,
                2,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap();
            let moved = BSplineSurface::from_nurb(nurb, true);
            let support = AnalyticSupport::Cylinder {
                placement,
                radius: 2.0,
            };
            assert!(
                support.build(&k, moved).is_err(),
                "Moebius reparametrisation c={c} must be refused"
            );
        }
    }

    /// SolidCraft #26082: `place_on` must verify `evaluates_as` and fall back to
    /// `Reading::AboutAxis` when a stored cylinder or cone placement's `x_axis` is rotated by a
    /// quarter turn (90°, 180°, 270°) from the form's first meridian, rather than returning a
    /// `Cone` whose STEP points and NURBS `base` normals disagree by that rotation. A non-quarter
    /// rotation must be refused.
    #[test]
    fn place_on_handles_quarter_rotated_placement_and_refuses_turned_frame() {
        use crate::kernel::KernelOptions;
        use crate::nurbs::knots::Side;
        let k = Kernel::new(&KernelOptions::default());
        let origin = Point3::new(18.8, 5.55, 1.75);
        let radius = 0.85_f64;
        let height = 3.0_f64;
        let axis_z = Point3::new(0.0, 1.0, 0.0);
        let x0 = Point3::new(0.0, 0.0, 1.0);
        let y0 = axis_z.cross(x0);

        // Sweep from 90° to 270° in `(x0, y0)`: the form's first meridian lies along `y0`,
        // 90° from `placement.x_axis()` (`x0`), matching the cylinder support in SolidCraft #26082.
        for &(start_deg, end_deg) in &[(90.0_f64, 270.0_f64), (180.0, 360.0), (270.0, 360.0)] {
            let mut cyl = Cone::new_cylinder_bounded(
                origin, x0, y0, radius, start_deg, end_deg, height, false, false, false,
            );
            cyl.make_nurb(&k).unwrap();
            let form = cyl.rev.base().copy();
            let support = AnalyticSupport::Cylinder {
                placement: cyl.rev.position,
                radius,
            };
            let placed = support.place_on(&k, &form).unwrap();
            assert_eq!(AnalyticSupport::of(&placed), Some(support));
            let dom = form.natural_uv_domain();
            for fu in [0.1, 0.5, 0.9] {
                for fv in [0.2, 0.8] {
                    let uv = dom.evaluate(fu, fv);
                    let got_p = placed.evaluate_point(&k, uv).unwrap();
                    let want_p = form.evaluate_point(uv).unwrap();
                    assert!(
                        (got_p - want_p).length() < 1e-11,
                        "sweep ({start_deg}, {end_deg}) point mismatch: {}",
                        (got_p - want_p).length()
                    );
                    let got_n = placed
                        .evaluate_normal(&k, uv, Side::Right, Side::Right)
                        .unwrap();
                    let radial = (got_p - origin) - axis_z * (got_p - origin).dot(axis_z);
                    let want_n = radial / radial.length();
                    assert!(
                        got_n.dot(want_n).abs() > 0.999_999,
                        "sweep ({start_deg}, {end_deg}) normal dot {} (expected ~1)",
                        got_n.dot(want_n)
                    );
                }
            }

            // A non-quarter frame rotation must be refused by `place_on`.
            let (ct, st) = (det::cos(0.1_f64), det::sin(0.1_f64));
            let turned = AnalyticSupport::Cylinder {
                placement: Axis2Placement::new(origin, x0 * ct + y0 * st, -x0 * st + y0 * ct),
                radius,
            };
            assert!(
                turned.place_on(&k, &form).is_err(),
                "sweep ({start_deg}, {end_deg}): turned frame must be refused by place_on"
            );
        }
    }

    #[test]
    fn offset_seam_uses_an_equivalent_cylinder_angle_interval() {
        let k = Kernel::default();
        let origin = Point3::new(4.0, -3.0, 2.0);
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        let support = AnalyticSupport::Cylinder {
            placement: Axis2Placement::new(origin, x, y),
            radius: 10.0,
        };
        for (x0, y0, span) in [
            (x, y, 360.0),
            (y, -x, 360.0),
            (-x, -y, 360.0),
            (-x, -y, 270.0),
            (-x, -y, 180.0),
            (-y, x, 360.0),
        ] {
            for swap in [false, true] {
                let mut cylinder = Cone::new_cylinder_bounded(
                    origin, x0, y0, 10.0, 0.0, span, 15.0, swap, false, false,
                );
                cylinder.make_nurb(&k).unwrap();
                let form = cylinder.rev.base().copy();
                let placed = support.place_on(&k, &form).unwrap();
                assert_eq!(AnalyticSupport::of(&placed), Some(support));
                let SurfaceKind::Cone(c) = placed.kind() else {
                    panic!("expected a cylindrical surface");
                };
                let d = c.rev.anal_uv_domain;
                assert!(d.u_min() >= -360.0 && d.u_max() <= 360.0, "{d:?}");
                assert!((d.u_max() - d.u_min() - span).abs() < 1e-8, "{d:?}");
                let d = form.natural_uv_domain();
                for u in [0.1, 0.3, 0.6, 0.9] {
                    for v in [0.2, 0.7] {
                        let uv = d.evaluate(u, v);
                        let step = placed.convert_uv_from_nurbs_to_step(&k, uv).unwrap();
                        let p = placed.evaluate_step_point(&k, step).unwrap();
                        assert!((p - form.evaluate_point(uv).unwrap()).length() < 1e-9);
                    }
                }
            }
        }
    }

    /// A quarter circle r 0.001 at height 1000 on the z axis, its middle control point moved
    /// out radially by a few parts in 10⁴ of the radius: [`curve_lies_on`] still accepts it on
    /// the cylinder r 0.001 (the move is inside the rounding of the equation's coefficients
    /// at that size), though its middle point lies far further off than the rounding of a
    /// point there. [`curve_distance_bound`] bounds how far every point of it lies off the
    /// cylinder (radially) and the plane z 1000, and is near `|F| / 2ρ`, not `√|F|`.
    #[test]
    fn curve_distance_bound_encloses_a_circle_moved_within_the_rounding() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;
        let (rho, h) = (1e-3, 1000.0);
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let out = 1.0 + 5e-4;
        let pw = vec![
            CPoint::new(rho, 0.0, h, 1.0),
            CPoint::new(rho * out * w, rho * out * w, h * w, w),
            CPoint::new(0.0, rho, h, 1.0),
        ];
        let nurb = NurbCurve::new(pw, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        let curve = BSplineCurve::from_nurb(nurb, 3, false);
        let cylinder = Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::Z,
            radius: rho,
            tan_angle: 0.0,
        };
        let plane = Implicit::Plane {
            origin: Vec3::new(0.0, 0.0, h),
            normal: Vec3::Z,
        };
        assert!(curve_lies_on(&curve, &cylinder).unwrap());
        let radial = curve_distance_bound(&curve, &cylinder, [0.0, 0.0])
            .unwrap()
            .unwrap();
        let height = curve_distance_bound(&curve, &plane, [0.0, 0.0])
            .unwrap()
            .unwrap();
        let mut off = 0.0_f64;
        for i in 0..=256 {
            let t = f64::from(i) / 256.0;
            let b = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t) * w, t * t];
            let mid = rho * out * w;
            let x = (b[0] * rho + b[1] * mid / w) / (b[0] + b[1] + b[2]);
            let y = (b[1] * mid / w + b[2] * rho) / (b[0] + b[1] + b[2]);
            off = off.max((det::hypot(x, y) - rho).abs());
        }
        // far off the cylinder for the rounding of a point at height 1000 (about 1e-12)
        assert!(off > 1e-7, "{off}");
        assert!(off <= radial && radial < 1e-4, "{off} {radial}");
        // every point is at height 1000 (its weights cancel), the plane's bound small
        assert!(height < 1e-9, "{height}");
        // a move outside the coefficients' rounding is refused
        let far = vec![
            CPoint::new(rho, 0.0, h, 1.0),
            CPoint::new(rho * 1.1 * w, rho * 1.1 * w, h * w, w),
            CPoint::new(0.0, rho, h, 1.0),
        ];
        let far = BSplineCurve::from_nurb(
            NurbCurve::new(far, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap(),
            3,
            false,
        );
        assert_eq!(
            curve_distance_bound(&far, &cylinder, [0.0, 0.0]).unwrap(),
            None
        );
    }

    /// A cylinder's exact rational form supplies the same SSI support after a record reader
    /// has left it as a spline, but only during the second construction of a refused cut.
    /// The implicit polynomial is identically zero in either frame; no sampled fit decides it.
    #[test]
    fn a_cylinders_native_form_supplies_boundary_evidence_only_on_the_second_try() {
        use crate::kernel::{ContactReadings, CylinderBoundaries};

        let mut k = Kernel::default();
        for placement in [
            Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y),
            Axis2Placement::new(Vec3::new(7.0, -3.0, 5.0), Vec3::Y, Vec3::Z),
        ] {
            let cylinder = Surface::from(
                Cone::create_canonical_cylinder_from_written_frame(&k, &placement, 32.0).unwrap(),
            );
            let form = crate::blend::fillet_section::station::as_b_spline(&k, &cylinder)
                .unwrap()
                .unwrap();
            let spline = Surface::from(form.into_owned());
            let mut read = |boundaries: &CylinderBoundaries| {
                k.set_contact_readings(
                    ContactReadings::default().with_cylinder_boundaries(boundaries),
                );
                AnalyticSupport::for_boundary_classification(&k, &spline).unwrap()
            };
            let watched = CylinderBoundaries::watched();
            assert!(read(&CylinderBoundaries::default()).is_none());
            assert!(read(&watched).is_none());
            assert!(
                watched.met(),
                "the second try could read it as the cylinder"
            );
            assert!(matches!(
                read(&CylinderBoundaries::apart()),
                Some(AnalyticSupport::Cylinder { .. })
            ));
            k.set_contact_readings(ContactReadings::default());
        }
    }

    /// The radial polynomial, not its controls or endpoints, decides separation. A lifted
    /// circle stays clear on either side of the cylinder, in either orientation. A curve
    /// whose ends are clear but whose interior crosses the band supplies no proof.
    #[test]
    fn a_cylinder_band_is_clear_only_of_the_whole_native_spline() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;

        let k = Kernel::default();
        for placement in [
            Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y),
            Axis2Placement::new(Vec3::new(7.0, -3.0, 5.0), Vec3::Y, Vec3::Z),
        ] {
            let spline = |radius: f64, middle: f64| {
                let w = std::f64::consts::FRAC_1_SQRT_2;
                let control = |x: f64, y: f64, z: f64, weight: f64| {
                    let p = placement.origin() * weight
                        + placement.x_axis() * x
                        + placement.y_axis() * y
                        + placement.z_axis() * z;
                    CPoint::new(p.x, p.y, p.z, weight)
                };
                BSplineCurve::from_nurb(
                    NurbCurve::new(
                        vec![
                            control(radius, 0.0, 0.0, 1.0),
                            control(middle * w, middle * w, w, w),
                            control(0.0, radius, 2.0, 1.0),
                        ],
                        2,
                        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    )
                    .unwrap(),
                    3,
                    false,
                )
            };
            for (gap, clear) in [(-1.5e-5, true), (0.5e-5, false), (1.5e-5, true)] {
                let r = 32.0 + gap;
                let got = curve_clears_cylinder(&k, &spline(r, r), &placement, 32.0, 1e-5).unwrap();
                assert_eq!(got, clear, "gap {gap}, placement {placement:?}");
            }
            let dips = spline(32.0 + 1.5e-5, 0.0);
            let got = curve_clears_cylinder(&k, &dips, &placement, 32.0, 1e-5).unwrap();
            assert!(!got, "placement {placement:?}");
        }
    }

    /// A straight segment 100 long held 1e-10 off the plane z = 0 (both ends at that height)
    /// and a quarter circle of radius 5 grown out by 1e-10 about the cylinder r 5: both are
    /// off their supports by more than the rounding [`curve_lies_on`] accepts, and
    /// [`curve_off_bound`] encloses the true distance with a bound of the same size. A segment
    /// 1e-3 off has a bound near 1e-3; a sphere has none.
    #[test]
    fn curve_off_bound_encloses_curves_just_off_a_plane_and_a_cylinder() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;
        let plane = Implicit::Plane {
            origin: Vec3::new(0.0, 0.0, 0.0),
            normal: Vec3::Z,
        };
        let segment = |z: f64| {
            let pw = vec![
                CPoint::new(0.0, 0.0, z, NOW),
                CPoint::new(100.0, 0.0, z, NOW),
            ];
            BSplineCurve::from_nurb(
                NurbCurve::new(pw, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap(),
                3,
                false,
            )
        };
        let near = segment(1e-10);
        assert!(!curve_lies_on(&near, &plane).unwrap());
        let d = curve_off_bound(&near, &plane).unwrap().unwrap();
        assert!((1e-10..2e-10).contains(&d), "{d}");
        let far = curve_off_bound(&segment(1e-3), &plane).unwrap().unwrap();
        assert!((1e-3..1.0001e-3).contains(&far), "{far}");
        let (r, e) = (5.0, 1e-10);
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let out = r + e;
        let pw = vec![
            CPoint::new(out, 0.0, 0.0, 1.0),
            CPoint::new(out * w, out * w, 0.0, w),
            CPoint::new(0.0, out, 0.0, 1.0),
        ];
        let arc = BSplineCurve::from_nurb(
            NurbCurve::new(pw, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap(),
            3,
            false,
        );
        let cylinder = Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::Z,
            radius: r,
            tan_angle: 0.0,
        };
        assert!(!curve_lies_on(&arc, &cylinder).unwrap());
        let d = curve_off_bound(&arc, &cylinder).unwrap().unwrap();
        assert!((e..1e-8).contains(&d), "{d}");
        // the ends' coefficients are `2 r e`, over the least weight's square (1/2): `|F| ≤ 4 r e`,
        // so `|F| / ρ_P` alone gave at least 4 e; `|F| / (2 ρ_P - e₁)` gives about 2 e
        assert!(d < 3.0 * e, "{d}");
        let sphere = Implicit::Sphere {
            centre: Vec3::new(0.0, 0.0, 0.0),
            radius: r,
        };
        assert_eq!(curve_off_bound(&arc, &sphere).unwrap(), None);
    }

    /// `spans_are_arcs` (#35560): a span the table set-up did not flag exact is still an arc
    /// where its measured span is the one its weight gives to the rounding of the circle's points
    /// ([`same_point_angles`]: a chord of `SM_EFF_ZERO * (1 + scale)` at each end, so half the
    /// span within that over the radius), and is refused past it: on a cylinder of radius 0.1
    /// about 1e4 from the origin, a span whose half is measured half that bound off its weight's
    /// 45 degrees is an arc, one twice it off is not, nor one whose end weights differ.
    #[test]
    fn a_span_off_its_weight_by_its_rounding_is_an_arc_and_past_it_is_not() {
        let k = Kernel::default();
        let origin = Point3::new(3066.009363562935, -4778.341083578629, 8232.074044341985);
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let radius = 0.1;
        let mut cyl =
            Cone::new_cylinder_bounded(origin, x, y, radius, 0.0, 360.0, 0.1, false, false, false);
        cyl.make_nurb(&k).unwrap();
        assert!(spans_are_arcs(&cyl).unwrap());
        let circle = cyl.rev.polar_curve().unwrap();
        let scale = circle.position().origin().max_dimension() + circle.radius().abs();
        // the half span's bound, in degrees; the span's is twice it
        let bound_deg = crate::math::EFF_ZERO * (1.0 + scale) / radius * 180.0 / PI;
        let measured = cyl.rev.polar.angles.clone();
        for (moved_by, arc) in [(0.0, true), (bound_deg, true), (4.0 * bound_deg, false)] {
            let mut c = cyl.clone();
            c.rev.polar.exact_conversion[1] = false;
            c.rev.polar.angles[2] = measured[2] + moved_by;
            assert_eq!(
                spans_are_arcs(&c).unwrap(),
                arc,
                "{moved_by:e} of {bound_deg:e}"
            );
        }
        // a span whose end weights differ is no arc, though its middle weight over its end one
        // is still the cosine its measured span gives: the first point's weight 1e-6 heavier
        // (the same point) on a span not flagged exact
        let mut c = cyl.clone();
        c.rev.polar.exact_conversion[0] = false;
        let polar = c.rev.polar_curve.as_mut().and_then(|p| match p.kind_mut() {
            crate::curve::curve::CurveKind::Ellipse(e) => e.base.nurb.as_mut(),
            _ => None,
        });
        let first = &mut polar.unwrap().cpts_mut()[0];
        let f = 1.0 + 1e-6;
        (first.x, first.y, first.z, first.w) = (first.x * f, first.y * f, first.z * f, first.w * f);
        assert!(!spans_are_arcs(&c).unwrap());
    }

    /// SolidCraft #32347: rebuilding a small-radius cylinder far from the origin via
    /// `AnalyticSupport::build` must keep the generator's `line_scale` at `1.0` (cone
    /// validity Test #5) and sync the polar converter's knots to the form's clamped
    /// double-knot sweep vector (revolution validity Test #7) even when far-from-origin
    /// arc-length rounding shifts interior knots past `EFF_ZERO`.
    #[test]
    fn far_small_cylinder_build_keeps_gen_line_scale_and_polar_knots_valid() {
        use crate::geom::assert_array::{AssertArray, ObjectKey};
        use crate::nurbs::srf_basic::Surface as NurbSurface;

        let k = Kernel::default();
        let origin = Point3::new(100_000.0, -200_000.0, 50_000.0);
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        let radius = 0.14_f64;
        let height = 0.24_f64;

        let mut cyl = Cone::new_cylinder_bounded(
            origin, x, y, radius, 0.0, 360.0, height, false, false, false,
        );
        cyl.make_nurb(&k).unwrap();
        let nurb = cyl.rev.base().gw_nurb().unwrap();
        let (u_deg, v_deg) = nurb.degrees();
        let mut u_knots = nurb.u_knots().to_vec();
        // Shift interior double knots by ~2e-11 (past Test #7's EFF_ZERO = 1e-12),
        // matching the far-from-origin arc-length rounding drift on `s=0.01 far`.
        for idx in [3, 4] {
            u_knots[idx] -= 2.0e-11;
        }
        for idx in [5, 6] {
            u_knots[idx] += 1.5e-11;
        }
        let drifted = NurbSurface::new(
            nurb.cpts().clone(),
            u_deg,
            v_deg,
            u_knots,
            nurb.v_knots().to_vec(),
        )
        .unwrap();
        let form = BSplineSurface::from_nurb(drifted, false);

        let support = AnalyticSupport::Cylinder {
            placement: Axis2Placement::new(origin, x, y),
            radius,
        };
        let built = support.build(&k, form.copy()).unwrap();
        assert_eq!(AnalyticSupport::of(&built), Some(support));

        let mut report = AssertArray::new();
        let valid = built
            .assert_valid(&k, Some(&mut report), 2, ObjectKey(1))
            .unwrap();
        assert!(
            valid,
            "rebuilt far small cylinder failed assert_valid: {report:?}"
        );

        let SurfaceKind::Cone(c) = built.kind() else {
            panic!("expected a cylindrical surface");
        };
        let polar_curve = c.rev.polar_curve().unwrap();
        let current = polar_curve
            .polar_converter()
            .is_current(&k, polar_curve, None, ObjectKey(2))
            .unwrap();
        assert!(
            current,
            "polar curve converter must stay current after knot sync"
        );

        // A turned support frame must still be refused.
        let (ct, st) = (det::cos(1e-3_f64), det::sin(1e-3_f64));
        let turned = AnalyticSupport::Cylinder {
            placement: Axis2Placement::new(origin, x * ct + y * st, -x * st + y * ct),
            radius,
        };
        assert!(
            turned.build(&k, form).is_err(),
            "turned frame must still be refused"
        );
    }

    /// The band between `are_same` and `evaluates_as` (solidcraft#32347 follow-up): a cylinder
    /// of radius 1000 whose form's interior sweep knots (arc lengths 1571 to 4712) are moved by
    /// 1e-10, inside `are_same`'s `EFF_ZERO * (1 + |knot|)` (about 2e-9) but past the rounding
    /// `evaluates_as` allows. Kept canonical, the knots do not prove the form; both readings
    /// then take the form's own knots (`proved_with_form_knots`), so `build` and `place_on`
    /// give back the support, valid.
    #[test]
    fn cylinder_knots_between_are_same_and_evaluates_as_build_with_the_forms_knots() {
        use crate::geom::assert_array::{AssertArray, ObjectKey};
        use crate::nurbs::srf_basic::Surface as NurbSurface;

        let k = Kernel::default();
        let (origin, x, y) = (
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let radius = 1000.0_f64;
        let mut cyl =
            Cone::new_cylinder_bounded(origin, x, y, radius, 0.0, 360.0, 10.0, false, false, false);
        cyl.make_nurb(&k).unwrap();
        let nurb = cyl.rev.base().gw_nurb().unwrap();
        let (u_deg, v_deg) = nurb.degrees();
        let canonical = nurb.u_knots().to_vec();
        let mut u_knots = canonical.clone();
        for (idx, shift) in [(3, -1.0e-10), (4, -1.0e-10), (5, 1.0e-10), (6, 1.0e-10)] {
            u_knots[idx] += shift;
        }
        assert!(
            canonical
                .iter()
                .zip(&u_knots)
                .all(|(&a, &b)| crate::geom::tol::are_same(a, b)),
            "the moved knots are the canonical ones to are_same"
        );
        let moved = NurbSurface::new(
            nurb.cpts().clone(),
            u_deg,
            v_deg,
            u_knots,
            nurb.v_knots().to_vec(),
        )
        .unwrap();
        let form = BSplineSurface::from_nurb(moved, false);
        let support = AnalyticSupport::Cylinder {
            placement: Axis2Placement::new(origin, x, y),
            radius,
        };
        let kept = support.on_form(&k, &form, Reading::Recognised).unwrap();
        assert!(
            !evaluates_as(&k, &kept, &form).unwrap(),
            "with the canonical knots kept the form is not proved: the band is real"
        );

        for (how, built) in [
            ("build", support.build(&k, form.copy()).unwrap()),
            ("place_on", support.place_on(&k, &form).unwrap()),
        ] {
            assert_eq!(AnalyticSupport::of(&built), Some(support), "{how}");
            assert!(
                evaluates_as(&k, &built, &form).unwrap(),
                "{how} evaluates as the form"
            );
            let mut report = AssertArray::new();
            let valid = built
                .assert_valid(&k, Some(&mut report), 2, ObjectKey(1))
                .unwrap();
            assert!(valid, "{how}: assert_valid failed: {report:?}");
        }
    }
}
