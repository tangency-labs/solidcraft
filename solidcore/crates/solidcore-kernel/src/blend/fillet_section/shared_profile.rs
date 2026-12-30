//! Two supports that share one height profile over a plane (the rounds of one radius along two
//! edges of a planar face's rim), and the station system that stays regular where their
//! normals agree (not the fork's).
//!
//! Such a support is a tube of radius rho whose centre line lies in one plane `n . X = h`: a
//! torus about an axis along n (a rim's arc) or a cylinder with its axis in that plane (a
//! rim's straight edge). A ball of radius r rolled along the two tubes' crossing has its
//! centre on both offsets. At a point of a tube at height z over the plane the outward unit
//! normal's part along n is `z / rho`, so the offset point's height is `z (1 - r / rho)` for a
//! ball inside the tube and `z (1 + r / rho)` outside it: one function of z on both tubes
//! where the ball is on the same side of both. And z is one function of the tube's own
//! parameter where the two nets hold the same profile. The station's three equations
//! `V1 - V2 = 0` then hold where the two equations across n hold and the two tubes' parameters
//! agree, to the rounding the two profiles agree within.
//!
//! The two systems have the same roots on this branch, but not the same Jacobian. Where the
//! crossing runs out on the plane face both normals are n: the height is stationary in the
//! tube's parameter there, the system `V1 - V2 = 0` is singular (the offsets touch, their
//! other crossing passes through the same point), and no step and no enclosure of it holds.
//! The equality of the parameters stays of full rank, so the stations solve and Krawczyk's
//! operator proves the feet up to and at that point, where the section's arc closes to a
//! point.
//!
//! The pair is read from the supports' NURBS forms and proved, never assumed: each form lies
//! on its tube ([`lies_on`], both tubes given one plane and one radius), the profiles'
//! weights and heights agree row by row within the rounding of computing them, and the ball
//! is inside both tubes or outside both. Anything else has no shared profile (`None`) and
//! keeps the general system.
//!
//! Upstream: none (solidcore-native). No recursion.

use super::series::{GnScalar, Ser, Trunc};
use super::station::{as_b_spline, surface_partials, vec3, Nurbs};
use crate::error::Result;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::Point2;
use crate::nurbs::math::gamma;
use crate::surface::implicit::{lies_on, Implicit};
use crate::surface::procedural_blend::chamfer::{HeldAngle, StationSize};
use crate::surface::surface::{Surface, SurfaceKind};

/// The operations a net's profile value takes (the homogeneous division, a dot product with
/// the plane's normal and the weights' ratio), and the stored points' own few ulps: the
/// rounding two equal profiles may differ by is `gamma` of it at the supports' size.
const PROFILE_OPS: usize = 64;

const OP: &str = "blend::fillet_section::SharedProfile::of";

/// How a station closes the ball's centre on its two supports, where the general system
/// (offsets of fixed lengths, `V1 - V2 = 0`) is not the one to solve.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum StationRule {
    /// The setbacks along faces 0 and 1 (equal, or two that differ: T-7073) measured at the
    /// current oriented normals, instead of fixed offsets or a radius prescribed along the
    /// leader.
    EqualSetback([f64; 2]),
    /// A distance along one face and the angle to it, measured at the current oriented
    /// normals.
    HeldAngle(HeldAngle),
    /// Supports of one height profile: the profile parameters equal, instead of the heights.
    SharedProfile(SharedProfile),
}

impl StationRule {
    /// The chamfer's size held at the current normals ([`Self::EqualSetback`],
    /// [`Self::HeldAngle`]).
    #[must_use]
    pub const fn station_size(self) -> Option<StationSize> {
        match self {
            Self::EqualSetback(d) => Some(StationSize::Setbacks(d)),
            Self::HeldAngle(held) => Some(StationSize::Angle(held)),
            Self::SharedProfile(_) => None,
        }
    }

    /// The supports of [`Self::SharedProfile`].
    #[must_use]
    pub const fn shared_profile(self) -> Option<SharedProfile> {
        match self {
            Self::SharedProfile(p) => Some(p),
            Self::EqualSetback(_) | Self::HeldAngle(_) => None,
        }
    }
}

impl From<StationSize> for StationRule {
    fn from(size: StationSize) -> Self {
        match size {
            StationSize::Setbacks(d) => Self::EqualSetback(d),
            StationSize::Angle(held) => Self::HeldAngle(held),
        }
    }
}

/// Two supports of one height profile (see the [module](self)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SharedProfile {
    /// Two unit directions that span the plane.
    across: [[f64; 3]; 2],
    /// Each support's profile parameter among the station's unknowns `(u1, v1, u2, v2)`.
    at: [usize; 2],
    /// The second support's parameter at the first's `x`: `slope x + shift`.
    slope: f64,
    shift: f64,
    /// The length a step of the second parameter is counted as (the tube's radius), so the
    /// equation is one in lengths as the others are.
    scale: f64,
}

/// The system's first three equations from `V1 - V2` as `d` and the unknowns `x`.
impl SharedProfile {
    /// Writes every field into `d`.
    pub(crate) fn content(&self, d: &mut crate::geom::content::Digest) {
        let Self {
            across: [a, b],
            at: [first, second],
            slope,
            shift,
            scale,
        } = self;
        d.f64s(a);
        d.f64s(b);
        d.usize(*first);
        d.usize(*second);
        d.f64s(&[*slope, *shift, *scale]);
    }

    /// `V1 - V2` across the plane's normal, and the parameters' equality, at a point.
    pub(crate) fn close<T: GnScalar>(&self, d: [T; 3], x: &[T; 4]) -> [T; 3] {
        let [a, b] = self.across.map(|e| dot(&d, e));
        let [i, j] = self.at;
        let p = match (x.get(i), x.get(j)) {
            (Some(&p), Some(&q)) => {
                (q - p * T::of(self.slope) - T::of(self.shift)) * T::of(self.scale)
            }
            _ => T::of(f64::NAN),
        };
        [a, b, p]
    }

    /// [`Self::close`]'s derivative along the unknown `c`, `d` that of `V1 - V2`.
    pub(crate) fn close_along<T: GnScalar>(&self, d: [T; 3], c: usize) -> [T; 3] {
        let [a, b] = self.across.map(|e| dot(&d, e));
        let [i, j] = self.at;
        let along = |q: usize| T::of(if c == q { 1.0 } else { 0.0 });
        let p = (along(j) - along(i) * T::of(self.slope)) * T::of(self.scale);
        [a, b, p]
    }

    /// [`Self::close`] for series: every coefficient `tr` computes, the rest 0.
    pub(crate) fn close_series<T: GnScalar>(
        &self,
        d: &[Ser<T>; 3],
        x: &[Ser<T>; 4],
        tr: Trunc,
    ) -> [Ser<T>; 3] {
        let mut out = [(); 3].map(|()| Ser::constant(T::of(0.0)));
        for i in 0..=tr.s() {
            for k in 0..=tr.e() {
                if !tr.computes(i, k) {
                    continue;
                }
                let at = d.each_ref().map(|c| c.at(i, k));
                let xs = x.each_ref().map(|c| c.at(i, k));
                let [a, b, mut p] = self.close(at, &xs);
                if (i, k) != (0, 0) {
                    // (the shift is the constant term's alone)
                    let [p0, p1] = self
                        .at
                        .map(|q| xs.get(q).copied().unwrap_or_else(|| T::of(f64::NAN)));
                    p = (p1 - p0 * T::of(self.slope)) * T::of(self.scale);
                }
                for (o, v) in out.iter_mut().zip([a, b, p]) {
                    o.set(i, k, v);
                }
            }
        }
        out
    }

    /// A profile of plain numbers, for the evaluators' own tests.
    #[cfg(test)]
    pub(crate) const fn sample() -> Self {
        Self {
            across: [[0.6, 0.8, 0.0], [0.0, 0.0, 1.0]],
            at: [1, 2],
            slope: -0.75,
            shift: 0.3,
            scale: 2.5,
        }
    }

    /// Whether the station's unknowns `x` are on the branch the equality describes, within
    /// the length `tol`.
    fn holds_at(&self, x: &[f64; 4], tol: f64) -> bool {
        let [_, _, off] = self.close([0.0; 3], x);
        off.abs() <= tol
    }

    /// The shared profile of `faces`, the ball on their sides `sides` (along their normals),
    /// where the feet `feet` (the unknowns at stations along the blend, at least one) run at
    /// equal profile parameters within the length `tol`. `None` where the supports have no
    /// shared profile, the ball is inside one tube and outside the other, or the feet do not
    /// run so.
    ///
    /// # Errors
    ///
    /// Those of reading the supports' NURBS forms and of the Bezier decomposition.
    pub fn of(
        k: &Kernel,
        faces: [&Surface; 2],
        sides: [f64; 2],
        feet: &[[f64; 4]],
        tol: f64,
    ) -> Result<Option<Self>> {
        let [f0, f1] = faces;
        // (a blend's form is its net, not the surface)
        let blend = |s: &Surface| matches!(s.kind(), SurfaceKind::ProceduralBlend(_));
        let Some(&[u0, v0, u1, v1]) = feet.first() else {
            return Ok(None);
        };
        if blend(f0) || blend(f1) {
            return Ok(None);
        }
        let (Some(b0), Some(b1)) = (as_b_spline(k, f0)?, as_b_spline(k, f1)?) else {
            return Ok(None);
        };
        let (n0, n1) = (Nurbs::of(&b0)?, Nurbs::of(&b1)?);
        for (d0, d1) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            // (each pairing reads and proves both nets whole)
            k.check_cancelled(OP)?;
            let (Some(t0), Some(t1)) = (Tube::read(&n0, d0), Tube::read(&n1, d1)) else {
                continue;
            };
            let Some(n) = common_normal(&t0, &t1) else {
                continue;
            };
            let (Some(p0), Some(p1)) = (Profile::of(&n0, d0, n), Profile::of(&n1, d1, n)) else {
                continue;
            };
            // the branch the feet run on, where only one of the two maps holds at them all
            // (on a profile short enough in its parameter both may: the branch is then not
            // known from the feet)
            let maps = [false, true].map(|reversed| p0.onto(&p1, reversed));
            let mut fits = maps.into_iter().flatten().filter_map(|(slope, shift)| {
                let shared = Self {
                    across: across(n).map(|e| [e.x, e.y, e.z]),
                    at: [d0, 2 + d1],
                    slope,
                    shift,
                    scale: t0.rho,
                };
                feet.iter()
                    .all(|x| shared.holds_at(x, tol))
                    .then_some(shared)
            });
            let (Some(shared), None) = (fits.next(), fits.next()) else {
                continue;
            };
            // the second support is proved on a tube of the first's plane and radius
            let (h, rho) = (t0.centre.dot(n), t0.rho);
            let mut proved = true;
            for (form, tube) in [(&b0, &t0), (&b1, &t1)] {
                proved = proved
                    && match tube.on(n, h, rho) {
                        Some(i) => lies_on(form, &i)?,
                        None => false,
                    };
            }
            if !proved {
                continue;
            }
            // the ball inside both tubes or outside both (a tube's normal keeps its sense)
            let mut outside = [false; 2];
            let rows = outside.iter_mut().zip(faces).zip(sides);
            for (((out, face), side), (tube, [u, v])) in
                rows.zip([(&t0, [u0, v0]), (&t1, [u1, v1])])
            {
                let p = surface_partials(k, face, Point2::new(u, v), 1)?;
                let normal = vec3(p.at(1, 0)).cross(vec3(p.at(0, 1)));
                *out = normal.dot(tube.outward(vec3(p.at(0, 0)))) * side > 0.0;
            }
            let [a, b] = outside;
            if a == b {
                return Ok(Some(shared));
            }
        }
        Ok(None)
    }
}

/// Two unit directions square to the unit `n` and to each other.
fn across(n: Vec3) -> [Vec3; 2] {
    // (the axis n leans on least: its cross product with n is longest)
    let (x, y, z) = (n.x.abs(), n.y.abs(), n.z.abs());
    let lean = if x <= y && x <= z {
        Vec3::X
    } else if y <= z {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let e = n.cross(lean);
    let e = e * (1.0 / e.length());
    [e, n.cross(e)]
}

fn dot<T: GnScalar>(d: &[T; 3], e: [f64; 3]) -> T {
    let [x, y, z] = *d;
    let [a, b, c] = e;
    x * T::of(a) + y * T::of(b) + z * T::of(c)
}

/// The control value `(point, weight)` of `net` at `along` in the direction `dir` (0 u, 1 v)
/// and `across` in the other; `None` outside the net or where the weight is not positive.
fn value(net: &Nurbs, dir: usize, along: usize, across: usize) -> Option<(Vec3, f64)> {
    let (i, j) = if dir == 0 {
        (along, across)
    } else {
        (across, along)
    };
    if i >= net.nu || j >= net.nv {
        return None;
    }
    let q = 4 * (i * net.nv + j);
    let c = |o: usize| net.pw.get(q + o).copied();
    let w = c(3)?;
    (w > 0.0).then_some((Vec3::new(c(0)?, c(1)?, c(2)?) * (1.0 / w), w))
}

/// The centre and radius of the circle a rational quadratic arc's control points are of: the
/// chord's midpoint pushed away from the middle point by `a^2 / h`, `a` the half chord, `h`
/// the middle point's distance from that midpoint. `None` for a straight one.
fn circle_of([p0, p1, p2]: [Vec3; 3]) -> Option<(Vec3, f64)> {
    let mid = (p0 + p2) * 0.5;
    let (a, h) = ((p0 - mid).length(), (mid - p1).length());
    let bends = h > gamma(PROFILE_OPS) * (p0.length() + p1.length() + p2.length());
    if !bends {
        return None;
    }
    let centre = mid + (mid - p1) * (a * a / (h * h));
    Some((centre, (p0 - centre).length()))
}

/// A support read off its net as a tube, its circles along one direction of the net: about a
/// circle (`major`), or straight. A reading only: the form is then proved on it.
struct Tube {
    centre: Vec3,
    /// The circle's axis, or the straight tube's own direction.
    axis: Vec3,
    major: Option<f64>,
    rho: f64,
}

impl Tube {
    /// The tube whose circles run along the direction `dir` of `net`.
    fn read(net: &Nurbs, dir: usize) -> Option<Self> {
        let (along, across, count) = if dir == 0 {
            (net.p, net.q, net.nv)
        } else {
            (net.q, net.p, net.nu)
        };
        if along != 2 || across > 2 {
            return None;
        }
        let at = |m: usize, r: usize| value(net, dir, m, r).map(|(p, _)| p);
        let first = at(0, 0)?;
        let (centre, rho) = circle_of([first, at(1, 0)?, at(2, 0)?])?;
        if across == 2 {
            let (a, b) = (at(0, 1)?, at(0, 2)?);
            if let Some((o, _)) = circle_of([first, a, b]) {
                let axis = (a - first).cross(b - first);
                let len = axis.length();
                let plane = len > 0.0;
                if !plane {
                    return None;
                }
                let axis = axis * (1.0 / len);
                let off = centre - o;
                return Some(Self {
                    centre: o + axis * off.dot(axis),
                    axis,
                    major: Some((off - axis * off.dot(axis)).length()),
                    rho,
                });
            }
        }
        let axis = at(0, count.checked_sub(1)?)? - first;
        let len = axis.length();
        (len > 0.0).then(|| Self {
            centre,
            axis: axis * (1.0 / len),
            major: None,
            rho,
        })
    }

    /// From the tube's centre line to the point `p` of it.
    fn outward(&self, p: Vec3) -> Vec3 {
        let v = p - self.centre;
        let along = self.axis * v.dot(self.axis);
        let Some(major) = self.major else {
            return v - along;
        };
        let radial = v - along;
        v - radial * (major / radial.length())
    }

    /// This tube with its centre line in the plane `n . X = h` and of radius `rho`: what the
    /// support's form is then proved to lie on.
    fn on(&self, n: Vec3, h: f64, rho: f64) -> Option<Implicit> {
        let centre = self.centre + n * (h - self.centre.dot(n));
        if let Some(major) = self.major {
            return Some(Implicit::Torus {
                centre,
                axis: n,
                major,
                minor: rho,
            });
        }
        let in_plane = self.axis - n * self.axis.dot(n);
        let len = in_plane.length();
        (len > 0.0).then(|| Implicit::Cone {
            origin: centre,
            axis: in_plane * (1.0 / len),
            radius: rho,
            tan_angle: 0.0,
        })
    }
}

/// The normal of the plane both tubes' centre lines lie in, if they lie in one: a circle's
/// axis, or square to two straight tubes. Only a candidate: the forms are proved on it.
fn common_normal(a: &Tube, b: &Tube) -> Option<Vec3> {
    let n = match (a.major, b.major) {
        (Some(_), _) => a.axis,
        (None, Some(_)) => b.axis,
        (None, None) => a.axis.cross(b.axis),
    };
    let len = n.length();
    (len.is_finite() && len > 0.0).then(|| n * (1.0 / len))
}

/// A support's profile over the planes square to a normal, along one direction of its net:
/// the knots, and each control value's weight (the first's 1) and height.
struct Profile {
    degree: usize,
    knots: Vec<f64>,
    values: Vec<(f64, f64)>,
    size: f64,
}

impl Profile {
    /// The profile of `net` along `dir` over the planes square to `n`: every row of the net
    /// holds the same weights, to one factor, and the same heights, so the height is one
    /// function of the parameter. `None` where it is not.
    fn of(net: &Nurbs, dir: usize, n: Vec3) -> Option<Self> {
        let (degree, knots, along, across) = if dir == 0 {
            (net.p, &net.u, net.nu, net.nv)
        } else {
            (net.q, &net.v, net.nv, net.nu)
        };
        let mut size = 0.0_f64;
        let mut rows = Vec::new();
        for r in 0..across {
            let (_, w0) = value(net, dir, 0, r)?;
            let mut row = Vec::new();
            for m in 0..along {
                let (p, w) = value(net, dir, m, r)?;
                size = size.max(p.length());
                row.push((w / w0, p.dot(n)));
            }
            rows.push(row);
        }
        let values = rows.first()?.clone();
        rows.iter()
            .all(|row| agree(&values, row, size))
            .then(|| Self {
                degree,
                knots: knots.clone(),
                values,
                size,
            })
    }

    /// The knots' domain.
    fn domain(&self) -> Option<(f64, f64)> {
        let last = self.knots.len().checked_sub(self.degree + 1)?;
        let (a, b) = (*self.knots.get(self.degree)?, *self.knots.get(last)?);
        (b > a).then_some((a, b))
    }

    /// `(slope, shift)` of the affine map of this profile's parameter onto `o`'s (its ends
    /// the other way round with `reversed`), where the map takes the knots onto `o`'s and the
    /// profiles then agree value by value: the two are one function. `None` otherwise.
    fn onto(&self, o: &Self, reversed: bool) -> Option<(f64, f64)> {
        if self.degree != o.degree || self.knots.len() != o.knots.len() {
            return None;
        }
        let ((a, b), (c, d)) = (self.domain()?, o.domain()?);
        let (c, d) = if reversed { (d, c) } else { (c, d) };
        let slope = (d - c) / (b - a);
        let shift = c - slope * a;
        let reach = (slope * a).abs() + (slope * b).abs() + c.abs() + d.abs();
        let onto = |x: f64, y: f64| (slope * x + shift - y).abs() <= gamma(PROFILE_OPS) * reach;
        let mut knots = o.knots.clone();
        let mut values = o.values.clone();
        if reversed {
            knots.reverse();
            values.reverse();
            let w0 = values.first()?.0;
            for (w, _) in &mut values {
                *w /= w0;
            }
        }
        (self.knots.iter().zip(&knots).all(|(&x, &y)| onto(x, y))
            && agree(&self.values, &values, self.size.max(o.size)))
        .then_some((slope, shift))
    }
}

/// Whether two rows hold the same weights and heights within the rounding of computing them
/// at the size `size`.
fn agree(a: &[(f64, f64)], b: &[(f64, f64)], size: f64) -> bool {
    let u = gamma(PROFILE_OPS);
    a.len() == b.len()
        && a.iter().zip(b).all(|(&(wa, za), &(wb, zb))| {
            (wa - wb).abs() <= u * wa.abs().max(wb.abs()) && (za - zb).abs() <= u * size
        })
}

#[cfg(test)]
mod tests {
    use super::super::certificate::{gn_certify_span, gn_enclose, GnLaw, NurbsCurve};
    use super::super::station::{
        gn_solve_station_with, nurbs_partials, span, vec3, GnStation, StationOptions,
    };
    use super::*;
    use crate::error::SolidError;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::geom::extent2d::Extent2d;
    use crate::geom::vector3d::sqrt;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::surface::torus::{Torus, TorusOptions};

    /// The rounds of a disc's rim and of a scallop cut into it (radii 20 and 8, their centres
    /// 20 apart, both rims rounded R3.5): tubes of radius 3.5 about the circles of radius 16.5
    /// and 11.5 in the plane z = 0, their upper halves (a rim's round is an arc from its wall
    /// to the top, so the two profiles run on to one another's ends).
    const TUBE: f64 = 3.5;
    const CIRCLES: [(f64, f64); 2] = [(0.0, 16.5), (20.0, 11.5)];

    fn tube(k: &Kernel, at: Vec3, major: f64, minor: f64) -> Surface {
        let upper = Extent2d::from_bounds(0.0, 0.0, 360.0, 180.0);
        let opts = TorusOptions::default();
        let mut t = Torus::new(k, at, Vec3::X, Vec3::Y, upper, major, minor, opts).unwrap();
        t.make_nurb(k).unwrap();
        Surface::from(t)
    }

    fn rims(k: &Kernel) -> [Surface; 2] {
        CIRCLES.map(|(y, major)| tube(k, Vec3::new(0.0, y, 0.0), major, TUBE))
    }

    /// The centre of a ball of radius `r` inside both tubes, `q` outside the first circle in
    /// plan: it lies on both tubes of radius `3.5 - r`, so `q` inside the second, at the
    /// height `sqrt((3.5 - r)^2 - q^2)`. At `q = 0` the crossing runs out.
    fn centre(r: f64, q: f64) -> Vec3 {
        let (a, b) = (16.5 + q, 11.5 - q);
        let y = (400.0 + a * a - b * b) / 40.0;
        Vec3::new(
            sqrt(a * a - y * y),
            y,
            sqrt((TUBE - r) * (TUBE - r) - q * q),
        )
    }

    /// The balls' touch points on the two tubes: 3.5 from each tube's own centre line.
    fn feet(r: f64, q: f64) -> [Vec3; 2] {
        let m = centre(r, q);
        CIRCLES.map(|(y, major)| {
            let o = Vec3::new(0.0, y, 0.0);
            let plan = Vec3::new(m.x, m.y, 0.0) - o;
            let c = o + plan * (major / plan.length());
            c + (m - c) * (TUBE / (TUBE - r))
        })
    }

    /// A straight leader along the crossing's tangent where it runs out, that point at 4,
    /// and the parameter of the ball `q` on it.
    fn leader(r: f64) -> (BSplineCurve, impl Fn(f64) -> f64) {
        let tip = centre(r, 0.0);
        let x = tip.x;
        let t = Vec3::new((16.5 - 13.5 * 1.4) / x, 1.4, 0.0);
        let t = t * (1.0 / t.length());
        let l = BSplineCurve::create_line_segment(3, tip + t * 4.0, tip).unwrap();
        let d = l.natural_interval();
        let (lo, hi) = (d.min(), d.max());
        (l, move |q| {
            hi - (hi - lo) * (centre(r, q) - tip).dot(t) / 4.0
        })
    }

    fn nurbs(k: &Kernel, s: &Surface) -> Nurbs {
        Nurbs::of(&as_b_spline(k, s).unwrap().unwrap()).unwrap()
    }

    fn at(n: &Nurbs, u: f64, v: f64) -> [Vec3; 3] {
        let (ku, kv) = (span(&n.u, n.p, n.nu, u), span(&n.v, n.q, n.nv, v));
        let p = nurbs_partials(n, ku, kv, u, v, 1);
        [vec3(p.at(0, 0)), vec3(p.at(1, 0)), vec3(p.at(0, 1))]
    }

    /// The parameters of the net's point nearest `p`, on a grid.
    fn nearest(n: &Nurbs, p: Vec3) -> [f64; 2] {
        let mut best = (f64::INFINITY, [0.0; 2]);
        for i in 0..=400 {
            for j in 0..=200 {
                let u = n.u[0] + (n.u[n.u.len() - 1] - n.u[0]) * f64::from(i) / 400.0;
                let v = n.v[0] + (n.v[n.v.len() - 1] - n.v[0]) * f64::from(j) / 200.0;
                let d = (at(n, u, v)[0] - p).length();
                if d < best.0 {
                    best = (d, [u, v]);
                }
            }
        }
        best.1
    }

    struct Case {
        k: Kernel,
        faces: [Surface; 2],
        nets: [Nurbs; 2],
        leader: BSplineCurve,
        side: [f64; 2],
        r: f64,
    }

    impl Case {
        fn new(r: f64) -> Self {
            let k = Kernel::default();
            let faces = rims(&k);
            let nets = faces.each_ref().map(|f| nurbs(&k, f));
            let m = centre(r, 1.0);
            let ball = feet(r, 1.0);
            let side = [0, 1].map(|f| {
                let [u, v] = nearest(&nets[f], ball[f]);
                let [_, su, sv] = at(&nets[f], u, v);
                (m - ball[f]).dot(su.cross(sv)).signum()
            });
            Self {
                k,
                faces,
                nets,
                leader: leader(r).0,
                side,
                r,
            }
        }

        /// Grid seeds of the ball `q`'s feet.
        fn seed(&self, q: f64) -> [f64; 4] {
            let [a, b] = feet(self.r, q);
            let ([u0, v0], [u1, v1]) = (nearest(&self.nets[0], a), nearest(&self.nets[1], b));
            [u0, v0, u1, v1]
        }

        fn solve(&self, q: f64, rule: Option<StationRule>) -> Result<GnStation> {
            let s = leader(self.r).1(q);
            let opts = StationOptions {
                rule,
                ..StationOptions::default()
            };
            gn_solve_station_with(
                &self.k,
                self.faces.each_ref(),
                &self.leader,
                s,
                self.seed(q),
                [self.r; 2],
                self.side,
                Trunc::new(1, 0).unwrap(),
                1e-9,
                opts,
            )
            .0
            .map(|(st, _)| st)
        }

        /// The shared profile, the branch named by two balls' feet within the grid's step.
        fn shared(&self) -> SharedProfile {
            let seeds = [2.0, 0.5].map(|q| self.seed(q));
            SharedProfile::of(&self.k, self.faces.each_ref(), self.side, &seeds, 0.2)
                .unwrap()
                .expect("two tubes of one radius about circles in one plane")
        }
    }

    fn point(v: &super::super::series::VSer<f64>) -> Vec3 {
        Vec3::new(v.a[0].at(0, 0), v.a[1].at(0, 0), v.a[2].at(0, 0))
    }

    /// solidcore#3742: the stations solve to the closed form up to and at the point where the
    /// crossing runs out, where the general system has no regular root.
    #[test]
    fn stations_solve_to_the_point_where_the_crossing_runs_out() {
        for r in [1.0, 0.5, 0.25] {
            let case = Case::new(r);
            let rule = Some(StationRule::SharedProfile(case.shared()));
            for q in [2.0, 1.0, 0.1, 1e-3, 1e-6, 0.0] {
                let st = case.solve(q, rule).unwrap();
                let off = (point(&st.v) - centre(r, q)).length();
                assert!(off < 1e-11, "r {r} q {q}: the centre {off:e} off");
                for (f, p) in st.f.iter().zip(feet(r, q)) {
                    let off = (point(f) - p).length();
                    assert!(off < 1e-11, "r {r} q {q}: a foot {off:e} off");
                }
            }
            // at the end both feet are the top's crossing of the two circles
            let end = case.solve(0.0, rule).unwrap();
            assert!((point(&end.f[0]) - point(&end.f[1])).length() < 1e-12);
            assert!(case.solve(0.0, None).is_err(), "r {r}");
        }
    }

    /// The feet are enclosed and the round's span certified over the last stretch, the end
    /// included, where the general system proves nothing.
    #[test]
    fn the_last_span_is_proved_with_its_end() {
        for r in [1.0, 0.5, 0.25] {
            let case = Case::new(r);
            let shared = case.shared();
            let rule = Some(StationRule::SharedProfile(shared));
            let law = GnLaw::SharedProfile(shared);
            let ln = NurbsCurve::of(&case.leader).unwrap();
            let nets = [&case.nets[0], &case.nets[1]];
            let [far, a, b] = [0.05, 0.01, 0.0].map(|q| case.solve(q, rule).unwrap());
            let over = |law: Option<&GnLaw<'_>>| {
                let rr = [r; 2];
                gn_enclose(&case.k, nets, &ln, &a, &b, rr, case.side, 0, 2, law, None).unwrap()
            };
            let e = over(Some(&law)).expect("proved with the shared profile");
            assert!(over(None).is_none(), "r {r}");
            for q in [0.01, 0.006, 0.002, 1e-4, 0.0] {
                let st = case.solve(q, rule).unwrap();
                for (x, e) in st.x.iter().zip(&e.x) {
                    let (x, e) = (x.at(0, 0), e.at(0, 0));
                    assert!(e.lo - 1e-12 <= x && x <= e.hi + 1e-12, "r {r} q {q}");
                }
            }
            let bound = gn_certify_span(
                &case.k,
                nets,
                &ln,
                case.faces.each_ref(),
                &case.leader,
                &far,
                &b,
                [r; 2],
                case.side,
                1,
                1e-6,
                None,
                Some(&law),
                None,
            )
            .unwrap();
            assert!(bound <= 1e-6, "r {r}: {bound:e}");
        }
    }

    /// After a motion with a uniform scale the moved supports read as the same profile (a
    /// motion derives it again, as a read does), and its system has the moved feet.
    #[test]
    fn a_motion_carries_the_profile() {
        let case = Case::new(1.0);
        let shared = case.shared();
        let third = 1.0 / 3.0;
        let place = Axis2Placement::new(
            Vec3::new(40.0, -7.0, 3.0),
            Vec3::new(2.0 * third, 2.0 * third, third),
            Vec3::new(-2.0 * third, third, 2.0 * third),
        );
        let factor = 2.5;
        let by = Some(Vec3::new(factor, factor, factor));
        let moved = |v: Vec3| place.transform_point(v * factor);
        let mut faces = case.faces.clone();
        for f in &mut faces {
            f.transform(&case.k, &place, by).unwrap();
        }
        let mut leader = case.leader.clone();
        leader.transform(&place, by).unwrap();
        let seeds = [2.0, 0.5].map(|q| case.seed(q));
        let read = SharedProfile::of(&case.k, faces.each_ref(), case.side, &seeds, 0.5)
            .unwrap()
            .expect("the moved tubes share their profile");
        assert_eq!((read.at, read.slope), (shared.at, shared.slope));
        assert!((read.scale - shared.scale * factor).abs() <= 1e-12 * read.scale);
        {
            let rule = read;
            for q in [1.0, 1e-3, 0.0] {
                let at = case
                    .solve(q, Some(StationRule::SharedProfile(shared)))
                    .unwrap();
                let opts = StationOptions {
                    rule: Some(StationRule::SharedProfile(rule)),
                    ..StationOptions::default()
                };
                let st = gn_solve_station_with(
                    &case.k,
                    faces.each_ref(),
                    &leader,
                    at.s,
                    case.seed(q),
                    [factor; 2],
                    case.side,
                    Trunc::new(1, 0).unwrap(),
                    1e-9,
                    opts,
                )
                .0
                .unwrap()
                .0;
                let off = (point(&st.v) - moved(centre(1.0, q))).length();
                assert!(off < 1e-10, "q {q}: {off:e}");
            }
        }
    }

    /// The series leaves the coefficients a truncation does not compute at 0
    /// (`Trunc::computing`), as every other series operation does.
    #[test]
    fn the_series_keeps_only_what_the_truncation_computes() {
        let mut x = [(); 4].map(|()| Ser::constant(0.0));
        x[2].set(1, 0, 1.0);
        let d = [(); 3].map(|()| Ser::constant(0.0));
        let tr = Trunc::new(1, 0).unwrap();
        let p = SharedProfile::sample();
        // (x2 - slope x1) scale, with x1 = 0 and the shift the constant term's alone
        assert_eq!(p.close_series(&d, &x, tr)[2].at(1, 0), 2.5);
        assert_eq!(p.close_series(&d, &x, tr.computing(0, 0))[2].at(1, 0), 0.0);
    }

    /// The profile's equation stands for the heights only where one ball of one radius
    /// closes on both tubes: a pair of radii is refused, not solved as the first's.
    #[test]
    fn a_shared_profile_station_takes_one_radius() {
        let case = Case::new(1.0);
        let opts = StationOptions {
            rule: Some(StationRule::SharedProfile(case.shared())),
            ..StationOptions::default()
        };
        let solved = gn_solve_station_with(
            &case.k,
            case.faces.each_ref(),
            &case.leader,
            leader(1.0).1(0.0),
            case.seed(0.0),
            [1.0, 0.5],
            case.side,
            Trunc::new(1, 0).unwrap(),
            1e-9,
            opts,
        )
        .0;
        assert!(
            matches!(solved, Err(SolidError::InvalidInput { .. })),
            "{solved:?}"
        );
    }

    /// Only a pair proved to share its profile, on the branch its feet run along.
    #[test]
    fn other_pairs_keep_the_general_system() {
        let case = Case::new(1.0);
        let seeds = [case.seed(2.0)];
        let of = |b: &Surface, tol: f64| {
            SharedProfile::of(&case.k, [&case.faces[0], b], case.side, &seeds, tol).unwrap()
        };
        let o = Vec3::new(0.0, 20.0, 0.0);
        assert!(of(&case.faces[1], 0.2).is_some());
        // another radius, another height, and a tilted circle
        assert!(of(&tube(&case.k, o, 11.5, 3.5 + 1e-9), 0.2).is_none());
        assert!(of(&tube(&case.k, o + Vec3::Z * 1e-9, 11.5, TUBE), 0.2).is_none());
        let faces = case.faces.each_ref();
        let read = |sides: [f64; 2], feet: &[[f64; 4]]| {
            SharedProfile::of(&case.k, faces, sides, feet, 0.2).unwrap()
        };
        assert!(read(case.side, &seeds).is_some());
        // feet at unequal heights are on no crossing of the two
        let mut other = case.seed(2.0);
        other[1] = 0.5 * (other[1] + other[3]);
        assert_eq!(read(case.side, &[other]), None);
        assert_eq!(read(case.side, &[]), None);
        // a ball inside one tube and outside the other has its centres at unequal heights
        // where the parameters agree; outside both they agree again
        let [a, b] = case.side;
        assert_eq!(read([a, -b], &seeds), None);
        assert_eq!(read([-a, b], &seeds), None);
        assert!(read([-a, -b], &seeds).is_some());
    }
}
