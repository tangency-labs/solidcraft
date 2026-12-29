//! A flat curve folded onto a cylinder or a cone at its true size, following it within a proved
//! bound.
//!
//! The flat (a sketch's plane) lies on the surface at an anchor: one of its points on a point of
//! the surface, its x axis at an angle from the surface's parallel there ([`FlatAnchor`]). The fold
//! `F` keeps every length and angle (an isometry; do Carmo §4-2), so a flat line becomes a geodesic
//! (a helix on a cylinder) and drawn distances stay what they were.
//!
//! In the flat's own coordinates at the anchor, `x'` along the parallel and `y'` along the ruling:
//! - a cylinder of radius R: the angle round the axis is `u = u₀ + x'/R`, the height `v₀ + y'`;
//!   any number of turns;
//! - a cone of half angle α whose anchor is `ρ₀` from the tip: the flat point is `ρ₀` along the
//!   ray from the tip through the anchor, plus `(x', y')`; its distance ρ from the tip is kept and
//!   its angle φ from that ray is `|sin α|` of the angle round the axis. φ lies in `(-π, π)`: a
//!   curve that meets the ray behind the tip is refused ([`DevelopFailure::BehindApexCut`]), or
//!   neighbours either side of it would land a flat turn apart.
//!
//! **Exact images** are kept: a flat line along a ruling is a line; a flat line along a parallel
//! of a cylinder, and a flat arc about a cone's tip, are circular arcs, up to a whole circle. Each is
//! taken where its distance from the fold, bounded below, is within the target.
//!
//! **Every other curve** is followed by cubic pieces, one a step of its parameter, joined in one
//! C1 cubic B-spline; a corner of the curve stays a corner. Over a step `h` a piece has the point and
//! the rate of `f = F(c(t))` at both ends, so it lies within `h⁴/384 · max|f⁗|` of `f` at the same
//! parameter ([`crate::develop::hermite`]). `max|f⁗|` comes from the bounds on `c`'s first four
//! derivatives and the bounds `g` on `F`'s (Faà di Bruno, [`hermite::fourth`]). `F` starts from a
//! plane, which has an inner product, so the norm of a symmetric derivative is reached on the
//! diagonal (Banach), and a bound along every single direction bounds the mixed ones too:
//! - cylinder: a unit-speed flat line is a helix, `g = [1, 1/R, 1/R², 1/R³]`;
//! - cone, with `s = |sin α|`, `k = |cot α|`: a unit-speed flat line at the angle θ to the ruling
//!   (`S = sin θ`, `C = cos θ`) is a geodesic with `ρ' = C`, `θ' = -S/ρ` and the normal curvature
//!   `κ = k S²/ρ`, so `F″ = κ n` (`n` the unit normal), at most `k/ρ`.
//!   `F‴ = κ′n + κn′` with `κ′ = -3k S²C/ρ²`, `|n′| = k S/ρ`, `n′` square to `n`:
//!   `|F‴|² = k²/ρ⁴ (9 S⁴C² + k²S⁶)`, at most `k² (4/3 + k²)/ρ⁴` (`S⁴C² ≤ 4/27`).
//!   `F⁗ = κ″n + 2κ′n′ + κn″` with `κ″ = k S² (12 - 15 S²)/ρ³`, at most `3k/ρ³`,
//!   `|2κ′n′| = 6k² S³|C|/ρ³`, `|κn″| ≤ k² (2 S³|C| + S⁴/s)/ρ³`, and `S³|C| ≤ 3√3/16`:
//!   at most `(3k + (3√3/2) k² + k²/s)/ρ³`.
//!
//! **ρ over a step.** At equal parameter `c` lies within `e = h²/8 · max|c″|` (and its reading's
//! rounding) of the chord between the step's ends, so the chord's distance from the tip less `e`
//! bounds ρ from below, and the chord's distance from the ray behind the tip less `e` above 0 proves
//! that the step doesn't meet the ray. A step that doesn't prove both is halved; one no longer
//! than the target that still doesn't is refused. Off the ray, φ is continuous in `(-π, π)`, so
//! each node's own angle is the right one with no choice of turn.
//!
//! **How far round the axis** a curve reaches is read where the angle turns back too: over a step
//! the cubic with the angle and its rate at both ends stands for it, as the piece does for the point.
//!
//! **What a step's bound adds up**, each rounded up:
//! - the remainder `h⁴/384 · max|f⁗|`;
//! - the ends' points: how far the point read from the curve's form may be off
//!   ([`Smooth::slack`]; `F` doesn't lengthen), and the radius of the enclosure of its fold, which
//!   is computed in intervals from the surface's stored numbers. The Hermite weights of the two
//!   points are never below 0 and add to 1, so the larger counts;
//! - the ends' rates, times `h/4` (the weights of the rates add to at most that): the rate's
//!   reading ([`Smooth::rate_slack`]), the change of `F`'s derivative over the point's slack
//!   (`g₂ · slack · |c′|`), and the radius of the rate's enclosure;
//! - at a knot of the curve where the pieces of its form on the two sides read one rate within
//!   their rounding, the left one's point and rate serve both, and the right step counts the
//!   difference. Past the rounding the curve has a corner there, and the B-spline's knot has full
//!   multiplicity;
//! - the rounding of the cubics' control points, [`ROUNDING`] of the sizes they are made of. At a
//!   double knot the shared point is left out of the B-spline: it is the point
//!   `(h₁ b₂ + h₀ b₃)/(h₀ + h₁)` of the line of its neighbours, no further off than they are.
//!
//! **Curves that run on end to end** ([`fold_chain`]) share their joints. Each is folded within a third
//! of the target, so the two folds of a joint are at most two thirds apart, and what the drawn ends
//! were apart. One point serves both: the end of an arc where one of them is an arc (an arc has no
//! end to move), else the earlier curve's. A line's end is moved there; of a B-spline the end point and
//! the one beside it are moved alike, which keeps its direction. The weights of the moved points are
//! never below 0 and add to at most 1, so no point moves further than the farther moved end, and
//! the bound grows by that; a curve whose bound then passes the target is refused. Two arcs in a row whose ends are one point but for their rounding are left
//! as they are; further apart (two lines nearly along a parallel, at two heights), the later one is
//! followed by cubic pieces instead, whose end can move.
//!
//! The surface's frame is orthonormal within 1e-12 (`Chart::of` checks), so every length the maths
//! above keeps is kept within `FRAME`, by which the bounds are widened.
//!
//! The frame, the radius and the anchor's own stored numbers are taken as exact: they say where the
//! flat lies. On a cone so slender that its tip is far off, the enclosures are wide and the sum passes
//! the target: [`DevelopFailure::NotCertified`], never a smaller number.
//!
//! **A B-spline wall** that unrolls ([`FlatAnchor::on_wall`]) is followed by the same steps, pieces, corners
//! and joints. What stands for ρ there, the bounds `g` and a step's ends are [`fold_wall`]'s.
//!
//! Upstream: none (not in SMLib).
//!
//! References: M. P. do Carmo, *Differential Geometry of Curves and Surfaces* (1976), §4-2
//! (isometries), §4-4 (geodesics); G. Birkhoff and A. Priver, "Hermite interpolation errors for
//! derivatives", J. Math. Phys. 46 (1967) 440-447; S. Banach, "Über homogene Polynome in (L²)",
//! Studia Math. 7 (1938) 36-44; R. E. Moore, *Interval Analysis* (1966).
//!
//! | Rust              | Upstream |
//! |-------------------|----------|
//! | [`FlatAnchor`]    | (none)   |
//! | [`FoldedCurve`]   | (none)   |
//! | [`fold_curve`]    | (none)   |
//! | [`fold_chain`]    | (none)   |
//! | [`ChainRefusal`]  | (none)   |
//!
//! Deviations: no upstream counterpart. No recursion: a step is halved on an explicit stack, at most
//! `MAX_LEVEL` times and `MAX_PIECES` pieces a curve.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing comparisons, kept as written

use crate::blend::fillet_section::interval::{atan2_enclosed, sin_cos_certified, Ivl, ATAN2_ERR};
use crate::develop::chart::Chart;
use crate::develop::hermite::{self, Smooth, MAX_PIECES, ROUNDING};
use crate::develop::DevelopFailure;
use crate::eval::vec::VecExt;
use crate::eval::{Curve, Frame, Surface};
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec2, Vec3, PI, TWO_PI};
use crate::prism::profile::frame_is_orthonormal;
use crate::{Result, SolidError};

#[path = "fold_wall.rs"]
mod fold_wall;

use fold_wall::{Ask, Node, Wall};

const OP: &str = "develop::fold_curve";

/// Most halvings of one smooth piece: past them a step is far under any target a length has.
const MAX_LEVEL: u32 = 48;

/// What a length kept by an exactly orthonormal frame is at most in a stored one, whose axes are
/// unit and square to each other within 1e-12, and in the flat's own turn, a rounded cosine and
/// sine.
const FRAME: f64 = 1.0 + 1e-11;

/// An axis whose part along a direction is smaller than this has none: it is the rounding of a
/// turned part, not a lean.
const NO_LEAN: f64 = 1e-9;
/// The share of the target that the errors carried along a wall may take up.
const SPENT: f64 = 0.75;

fn fail(failure: DevelopFailure) -> SolidError {
    SolidError::develop(OP, failure)
}

/// Where a flat lies on a cylinder, a cone or a wall that unrolls: one of its points on a point of the surface, its x
/// axis at an angle from the parallel there, and the side it reads the right way round from.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatAnchor {
    round: Round,
    /// The anchor on the surface.
    at: Point3,
    /// The flat's point that lies on the anchor.
    from: Point2,
    /// The turn of the flat's x axis from the parallel, seen from the side it reads from.
    cos: f64,
    sin: f64,
    /// Whether the flat's "right" runs with the surface's angle u, and its "up" with its axis: 1
    /// or -1 each.
    right: f64,
    up: f64,
}

/// The surface the flat lies on, and the anchor's place on it.
#[derive(Clone, Debug, PartialEq)]
enum Round {
    /// The axis through `o` along `z = x × y`, the radius, the anchor's angle and height.
    Cylinder {
        o: Point3,
        x: Vec3,
        y: Vec3,
        z: Vec3,
        radius: f64,
        u0: f64,
        v0: f64,
    },
    /// The tip and the axis `z = x × y`, enclosed: `sin α`, `|sin α|` and `cos α`; `side` is the
    /// sign of α (the cone opens along `side · z`), the anchor's angle and its distance from the tip.
    Cone {
        tip: [Ivl; 3],
        x: Vec3,
        y: Vec3,
        z: Vec3,
        sin: Ivl,
        abs_sin: Ivl,
        cos: Ivl,
        side: f64,
        u0: f64,
        rho0: f64,
    },
    /// A B-spline wall that unrolls, with the anchor's place.
    Wall(Box<Wall>),
}

/// A flat curve folded onto a cylinder, a cone or a wall that unrolls.
#[derive(Clone, Debug, PartialEq)]
pub struct FoldedCurve {
    /// The curve: a line, a circle or a cubic B-spline.
    pub curve: Curve,
    /// Its interval, run the way the flat curve runs.
    pub span: [f64; 2],
    /// At most how far a point of the fold lies from the curve, and a point of the curve from the
    /// fold.
    pub bound: f64,
    /// The least and greatest angle round the axis along the curve (radians, never taken modulo a
    /// turn), as near as the curve lies to the fold. On a wall, the share of its length round, as an
    /// angle: a whole turn is the way round a closed one, and an open one has less.
    pub u: [f64; 2],
}

/// `ivl` of a stored number.
fn iv(x: f64) -> Ivl {
    Ivl::from(x)
}

/// The sum of vectors times enclosed factors, from `o`.
fn combine(o: [Ivl; 3], terms: &[(Vec3, Ivl)]) -> [Ivl; 3] {
    terms.iter().fold(o, |[x, y, z], (v, s)| {
        [x + iv(v.x) * *s, y + iv(v.y) * *s, z + iv(v.z) * *s]
    })
}

/// `a s + b t` of enclosed vectors.
fn blend(a: [Ivl; 3], s: Ivl, b: [Ivl; 3], t: Ivl) -> [Ivl; 3] {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [ax * s + bx * t, ay * s + by * t, az * s + bz * t]
}

/// Half an interval's width about its computed middle, rounded up.
fn half_width(x: Ivl) -> f64 {
    let m = iv(x.mid());
    (iv(x.hi) - m).mag().max((m - iv(x.lo)).mag())
}

/// The middle of an enclosed vector and a radius that holds the rest of it.
fn mid_rad([x, y, z]: [Ivl; 3]) -> (Vec3, f64) {
    let rad = (half_width(x) + half_width(y) + half_width(z)) * (1.0 + ROUNDING);
    (Vec3::new(x.mid(), y.mid(), z.mid()), rad)
}

const ORIGIN: [Ivl; 3] = [Ivl::new(0.0, 0.0); 3];

/// A flat point and a flat rate in the surface's flat: `(x', y')` on a cylinder, the point from the
/// tip along the anchor's ray and square to it on a cone. With the point's middle and a radius.
#[derive(Clone, Copy, Debug)]
struct Flat {
    q: [Ivl; 2],
    dq: [Ivl; 2],
    mid: Vec2,
    rad: f64,
}

/// The fold of a flat point and rate: middles, radii and the angle round the axis.
#[derive(Clone, Copy, Debug)]
struct Folded {
    p: Vec3,
    p_rad: f64,
    d: Vec3,
    d_rad: f64,
    /// The angle round the axis, and its rate.
    u: f64,
    du: f64,
}

impl FlatAnchor {
    /// The flat with its point `from` on the point of `surface` (a cylinder or a cone) nearest
    /// `near`, its x axis turned by `angle` (radians) from the parallel there.
    ///
    /// `outward` is a point of the face and the face's outward direction there: the flat reads the
    /// right way round from that side, or with `flip` from the other. At no angle its y axis runs along
    /// the ruling, in the sense that agrees with `up`.
    ///
    /// # Errors
    /// `NotExactClass` for any other surface and the refusals of [`Chart::of`]; `NotFinite`;
    /// `NoUnitDirection` for a point on the axis, an outward direction along the surface, or an `up` square
    /// to the axis; `AtApex` for a
    /// cone's tip or a point that is nearest to it.
    pub fn new(
        surface: &Surface,
        near: Point3,
        (on, normal): (Point3, Vec3),
        up: Vec3,
        from: Point2,
        angle: f64,
        flip: bool,
    ) -> Result<FlatAnchor> {
        let numbers = [from.x, from.y, angle];
        let points = [near, on, normal, up];
        let finite = points.into_iter().all(VecExt::is_finite);
        if !(finite && numbers.into_iter().all(f64::is_finite)) {
            return Err(fail(DevelopFailure::NotFinite));
        }
        Chart::of(surface, 0.0)?;
        let (Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. }) = surface else {
            return Err(fail(DevelopFailure::NotExactClass));
        };
        let o = Vec3::from_array(frame.origin);
        let x = Vec3::from_array(frame.x_axis);
        let y = Vec3::from_array(frame.y_axis);
        let z = x.cross(y);
        // The angle round the axis, the height along it, the distance from it and the way out.
        let polar = |p: Point3| {
            let w = p - o;
            let (wx, wy) = (w.dot(x), w.dot(y));
            let radial = det::hypot(wx, wy);
            if !(radial > ROUNDING * (p.length() + o.length())) {
                return Err(fail(DevelopFailure::NoUnitDirection));
            }
            let out = (x * wx + y * wy) * (1.0 / radial);
            Ok((det::atan2(wy, wx), w.dot(z), radial, out))
        };
        let (u0, height, radial, _) = polar(near)?;
        let (_, _, _, out) = polar(on)?;
        let (round, natural) = match *surface {
            Surface::Cone {
                radius_at_origin: r0,
                half_angle,
                ..
            } => {
                let (sin, cos) = sin_cos_certified(iv(half_angle));
                let side = if half_angle > 0.0 { 1.0 } else { -1.0 };
                let abs_sin = sin * iv(side);
                if !(abs_sin.lo > 0.0 && cos.lo > 0.0) {
                    return Err(fail(DevelopFailure::HalfAngle { half_angle }));
                }
                let tip_height = iv(0.0) - iv(r0) * cos / sin;
                let tip = combine([iv(o.x), iv(o.y), iv(o.z)], &[(z, tip_height)]);
                // Along the generator from the tip.
                let rho0 = radial * abs_sin.mid() + (height - tip_height.mid()) * side * cos.mid();
                if !(rho0 > 0.0 && rho0.is_finite()) {
                    return Err(fail(DevelopFailure::AtApex));
                }
                let round = Round::Cone {
                    tip,
                    x,
                    y,
                    z,
                    sin,
                    abs_sin,
                    cos,
                    side,
                    u0,
                    rho0,
                };
                (round, out * cos.mid() - z * sin.mid())
            }
            Surface::Cylinder { radius, .. } => {
                let round = Round::Cylinder {
                    o,
                    x,
                    y,
                    z,
                    radius,
                    u0,
                    v0: height,
                };
                (round, out)
            }
            _ => return Err(fail(DevelopFailure::NotExactClass)),
        };
        let (right, up) = sided(z, natural, (normal, up), flip)?;
        let (sin, cos) = det::sin_cos(angle);
        let mut anchor = FlatAnchor {
            round,
            at: near,
            from,
            cos,
            sin,
            right,
            up,
        };
        let here = anchor.flat(Vec3::new(from.x, from.y, 0.0), Vec3::ZERO);
        let folded = anchor
            .fold(&here)
            .ok_or_else(|| fail(DevelopFailure::AtApex))?;
        anchor.at = folded.p;
        Ok(anchor)
    }

    /// [`FlatAnchor::new`] on a B-spline `surface` with a straight line through every point, along one
    /// of its parameters, that unrolls ([`fold_wall`]). The wall's straight lines stand for the
    /// rulings, and the direction square to them for the parallel.
    ///
    /// The certificate that the wall unrolls is made here, once for all curves folded from the anchor.
    ///
    /// # Errors
    /// `NotFinite`; `NotSpline`, `CurvatureNotZero` and `Crease` where the wall isn't proved to unroll;
    /// `NoRulings` where its straight lines can't be read; `NoUnitDirection` for an outward
    /// direction along the surface, an `up` square to the ruling, or a point `near` with no one nearest place;
    /// `AtApex` where the rulings meet; `OffSurface` for a point beside an end of the wall.
    pub fn on_wall(
        k: &Kernel,
        surface: &Surface,
        near: Point3,
        (on, normal): (Point3, Vec3),
        up: Vec3,
        (from, angle): (Point2, f64),
        flip: bool,
    ) -> Result<FlatAnchor> {
        let numbers = [from.x, from.y, angle];
        let finite = [near, on, normal, up].into_iter().all(VecExt::is_finite);
        if !(finite && numbers.into_iter().all(f64::is_finite)) {
            return Err(fail(DevelopFailure::NotFinite));
        }
        let (wall, foot) = Wall::new(k, surface, near)?;
        let side = wall.foot(on)?;
        // The normal with the ruling up and the way u grows to the right looks at the reader.
        let (right, up) = sided(foot.ruling, side.normal, (normal, up), flip)?;
        let (sin, cos) = det::sin_cos(angle);
        Ok(FlatAnchor {
            at: near + foot.at,
            round: Round::Wall(Box::new(wall)),
            from,
            cos,
            sin,
            right,
            up,
        })
    }

    /// The anchor: the point of the surface the flat's point `from` lies on.
    #[must_use]
    pub fn at(&self) -> Point3 {
        self.at
    }

    /// Whether the surface runs round into itself, so that the angle u of its curves counts turns.
    /// An open wall's u is only its place between its two ends.
    #[must_use]
    pub fn goes_round(&self) -> bool {
        match &self.round {
            Round::Cylinder { .. } | Round::Cone { .. } => true,
            Round::Wall(wall) => wall.closes(),
        }
    }

    /// The flat point `p` and rate `d` (their z is 0) in the surface's flat.
    fn flat(&self, p: Vec3, d: Vec3) -> Flat {
        let turned = |x: Ivl, y: Ivl| {
            let right = iv(self.cos) * x - iv(self.sin) * y;
            let up = iv(self.sin) * x + iv(self.cos) * y;
            (right * iv(self.right), up * iv(self.up))
        };
        let (x, y) = turned(iv(p.x) - iv(self.from.x), iv(p.y) - iv(self.from.y));
        let (dx, dy) = turned(iv(d.x), iv(d.y));
        let (q, dq) = match &self.round {
            Round::Cylinder { .. } | Round::Wall(_) => ([x, y], [dx, dy]),
            // The ruling leaves the tip along `side · z`; the angle φ falls as `side · u` grows.
            Round::Cone { side, rho0, .. } => {
                let zero = iv(0.0);
                (
                    [iv(*rho0) + iv(*side) * y, zero - iv(*side) * x],
                    [iv(*side) * dy, zero - iv(*side) * dx],
                )
            }
        };
        let [a, b] = q;
        Flat {
            q,
            dq,
            mid: Vec2::new(a.mid(), b.mid()),
            rad: (half_width(a) + half_width(b)) * (1.0 + ROUNDING),
        }
    }

    /// The fold of a flat point and rate, enclosed. `None` where the enclosure of a point of a
    /// cone's flat holds its tip, and on a wall, where a point is reached from another
    /// ([`fold_wall`]).
    fn fold(&self, f: &Flat) -> Option<Folded> {
        let ([qx, qy], [dx, dy]) = (f.q, f.dq);
        let (p, d, u, du) = match &self.round {
            Round::Wall(_) => return None,
            Round::Cylinder {
                o,
                x,
                y,
                z,
                radius,
                u0,
                v0,
            } => {
                let u = iv(*u0) + qx / iv(*radius);
                let (s, c) = sin_cos_certified(u);
                let origin = [iv(o.x), iv(o.y), iv(o.z)];
                let r = iv(*radius);
                let p = combine(origin, &[(*z, iv(*v0) + qy), (*x, c * r), (*y, s * r)]);
                let d = combine(ORIGIN, &[(*z, dy), (*x, iv(0.0) - s * dx), (*y, c * dx)]);
                (p, d, u, dx / r)
            }
            Round::Cone {
                tip,
                x,
                y,
                z,
                sin,
                abs_sin,
                cos,
                side,
                u0,
                ..
            } => {
                let rho = (qx.square() + qy.square()).sqrt();
                let u = iv(*u0) - angle_from_ray(f)? / *sin;
                let (s, c) = sin_cos_certified(u);
                // The unit generator and the unit tangent of the parallel.
                let along = combine(
                    ORIGIN,
                    &[
                        (*x, c * *abs_sin),
                        (*y, s * *abs_sin),
                        (*z, iv(*side) * *cos),
                    ],
                );
                let round = combine(ORIGIN, &[(*x, iv(0.0) - s), (*y, c)]);
                let [tx, ty, tz] = *tip;
                let [ax, ay, az] = along;
                let p = [tx + ax * rho, ty + ay * rho, tz + az * rho];
                let out = (qx * dx + qy * dy) / rho;
                let across = (qx * dy - qy * dx) / rho;
                let d = blend(along, out, round, iv(0.0) - iv(*side) * across);
                (p, d, u, iv(0.0) - across / rho / *sin)
            }
        };
        let ((p, p_rad), (d, d_rad)) = (mid_rad(p), mid_rad(d));
        let whole = p.is_finite() && d.is_finite() && p_rad.is_finite() && d_rad.is_finite();
        whole.then_some(Folded {
            p,
            p_rad,
            d,
            d_rad,
            u: u.mid(),
            du: du.mid(),
        })
    }

    /// Bounds on the fold's first four derivatives where the flat is at least `rho` from a cone's
    /// tip (module docs).
    fn rates(&self, rho: f64) -> [f64; 4] {
        let g = match &self.round {
            Round::Wall(_) => [f64::INFINITY; 4],
            Round::Cylinder { radius, .. } => {
                let k = 1.0 / radius;
                [1.0, k, k * k, k * k * k]
            }
            Round::Cone { abs_sin, cos, .. } => {
                let s = abs_sin.lo;
                let k = cos.hi / s;
                [
                    1.0,
                    k / rho,
                    k * (4.0 / 3.0 + k * k).sqrt() / (rho * rho),
                    // 3√3/2, rounded up.
                    (3.0 * k + 2.598_076_211_353_4 * k * k + k * k / s) / (rho * rho * rho),
                ]
            }
        };
        g.map(|g| g * FRAME)
    }

    /// What proves a step of the curve between the flat points `a` and `b`, within `off` of
    /// their chord: the least distance from a cone's tip; or why there is none. On a cylinder
    /// there is no tip: infinity.
    fn clear(&self, a: &Flat, b: &Flat, off: f64, target: f64) -> Result<f64, DevelopFailure> {
        if matches!(self.round, Round::Cylinder { .. }) {
            return Ok(f64::INFINITY);
        }
        let off = off + a.rad.max(b.rad) + ROUNDING * (a.mid.length() + b.mid.length());
        let tip = tip_distance(a.mid, b.mid) - off;
        if !(tip > target) {
            return Err(DevelopFailure::AtApex);
        }
        if !(ray_distance(a.mid, b.mid) - off > 0.0) {
            return Err(DevelopFailure::BehindApexCut);
        }
        Ok(tip)
    }
}

/// The point of a B-spline `surface` that unrolls nearest `near`, and the unit direction of the
/// straight line through it, as [`FlatAnchor::on_wall`] finds them. The surface goes on along its
/// straight lines past its ends.
///
/// # Errors
/// As [`FlatAnchor::on_wall`].
pub fn ruling_at(k: &Kernel, surface: &Surface, near: Point3) -> Result<(Point3, Vec3)> {
    if !near.is_finite() {
        return Err(fail(DevelopFailure::NotFinite));
    }
    let (_, foot) = Wall::new(k, surface, near)?;
    let length = foot.ruling.length();
    Ok((near + foot.at, foot.ruling * (1.0 / length)))
}

/// Whether the flat's right runs with the surface's angle u, and its up with the `ruling`: 1 or -1
/// each. It is read from the side the face's `normal` points to, or with `flip` from the other, and its
/// up agrees with `up`; `natural` is the surface's own normal where the face's is given.
fn sided(
    ruling: Vec3,
    natural: Vec3,
    (normal, up): (Vec3, Vec3),
    flip: bool,
) -> Result<(f64, f64)> {
    let facing = natural.dot(normal);
    if !(facing.abs() > NO_LEAN * normal.length()) {
        return Err(fail(DevelopFailure::NoUnitDirection));
    }
    let lean = ruling.dot(up);
    if !(lean.abs() > NO_LEAN * up.length()) {
        return Err(fail(DevelopFailure::NoUnitDirection));
    }
    let up = lean.signum();
    // Seen from the natural normal's side with the axis up, the angle u grows to the right.
    let right = if (facing > 0.0) == flip { -up } else { up };
    Ok((right, up))
}

/// The angle of a point of a cone's flat from the ray through the anchor, in `[-π, π]`, enclosed.
/// The enclosure's radius turns the direction of a vector `v` by at most `asin(r/|v|) ≤ (π/2) r/|v|`.
fn angle_from_ray(f: &Flat) -> Option<Ivl> {
    let size = f.mid.length() * (1.0 - ROUNDING);
    if !(size > f.rad) {
        return None;
    }
    let a = atan2_enclosed(f.mid.y, f.mid.x)?;
    let off = (ATAN2_ERR + 1.6 * f.rad / size) * (1.0 + ROUNDING);
    Some(iv(a) + Ivl::new(-off, off))
}

/// The distance of the segment from `a` to `b` from the origin.
fn tip_distance(a: Vec2, b: Vec2) -> f64 {
    let ab = b - a;
    let len2 = ab.dot(ab);
    if !(len2 > 0.0) {
        return a.length();
    }
    let t = (-a.dot(ab) / len2).clamp(0.0, 1.0);
    (a + ab * t).length()
}

/// The distance of the segment from `a` to `b` from the ray `(x ≤ 0, y = 0)`: 0 where they meet,
/// else that of an end of one from the other. Where rounding hides on which side of the tip they
/// cross, the tip is within the rounding of the segment.
fn ray_distance(a: Vec2, b: Vec2) -> f64 {
    let from_ray = |p: Vec2| if p.x > 0.0 { p.length() } else { p.y.abs() };
    if (a.y > 0.0) != (b.y > 0.0) && a.y != b.y {
        let x = a.x - a.y * ((b.x - a.x) / (b.y - a.y));
        if x <= 0.0 {
            return 0.0;
        }
    }
    tip_distance(a, b).min(from_ray(a)).min(from_ray(b))
}

/// How far out of the flat `z = 0` the curve's own numbers reach; `None` for a curve that is not
/// one of the flat (a traced intersection).
fn out_of_flat(curve: &Curve) -> Option<f64> {
    let far = |z: &mut dyn Iterator<Item = f64>| z.fold(0.0, |m: f64, z| m.max(z.abs()));
    let in_frame = |f: &Frame| {
        let ([.., o], [.., x], [.., y]) = (f.origin, f.x_axis, f.y_axis);
        far(&mut [o, x, y].into_iter())
    };
    Some(match curve {
        Curve::Line {
            start: [.., a],
            end: [.., b],
        } => far(&mut [*a, *b].into_iter()),
        Curve::Circle { frame, .. } | Curve::Ellipse { frame, .. } => in_frame(frame),
        Curve::Polyline { points } | Curve::Spline { points, .. } => {
            far(&mut points.iter().map(|&[.., z]| z))
        }
        Curve::RationalSpline { homogeneous, .. } => {
            far(&mut homogeneous.iter().map(|&[_, _, z, _]| z))
        }
        Curve::SurfaceIntersection { .. } => return None,
    })
}

/// The part from `span[0]` to `span[1]` of the flat curve `curve` (its z is 0), folded onto the surface of
/// `anchor`: exactly where the fold is a line or a circle within `target`, else a cubic B-spline on
/// the curve's own parameter proved within `target` of it (module docs).
///
/// # Errors
/// `NotFinite` for a `target` that is not above 0; `OffFlat` for a curve out of the flat;
/// `NotSpline` for one whose smooth pieces can't be had; `EdgeNoLength` for one with no length;
/// `AtApex` where the curve comes within `target` of a cone's tip (a ruling may end there);
/// `BehindApexCut` where it meets the ray behind the tip, or isn't proved off it within `target`;
/// `NotCertified` where the bounds stay above `target`.
pub fn fold_curve(
    k: &Kernel,
    anchor: &FlatAnchor,
    curve: &Curve,
    span: [f64; 2],
    target: f64,
) -> Result<FoldedCurve> {
    fold_as(k, anchor, curve, span, target, true)
}

/// [`fold_curve`]; without `exact`, by cubic pieces also where the fold is a line or a circle.
fn fold_as(
    k: &Kernel,
    anchor: &FlatAnchor,
    curve: &Curve,
    span: [f64; 2],
    target: f64,
    exact: bool,
) -> Result<FoldedCurve> {
    if !(target > 0.0 && target.is_finite()) {
        return Err(fail(DevelopFailure::NotFinite));
    }
    let off = out_of_flat(curve).ok_or_else(|| fail(DevelopFailure::NotSpline))?;
    if !(off == 0.0) {
        return Err(fail(DevelopFailure::OffFlat { off }));
    }
    let pieces =
        hermite::smooth_pieces(curve, span).ok_or_else(|| fail(DevelopFailure::NotSpline))?;
    if pieces.iter().all(Smooth::is_point) {
        return Err(fail(DevelopFailure::EdgeNoLength));
    }
    let length: f64 = pieces.iter().map(reach).sum();
    let ends = pieces.first().zip(pieces.last());
    let ends = ends.and_then(|(a, b)| Some((read(anchor, a, span[0])?, read(anchor, b, span[1])?)));
    let (start, end) = ends.ok_or_else(|| fail(DevelopFailure::NotSpline))?;
    let slack = pieces.iter().map(Smooth::slack).fold(0.0, f64::max) * FRAME;
    // No point or rate of the fold is made of sizes past these: the fold doesn't lengthen, so
    // the curve stays within its length of its start, and that as far from the anchor as drawn.
    let from = anchor.from;
    let drawn = pieces.first().and_then(|s| s.at(span[0]));
    let far = drawn.map_or(0.0, |(p, _)| det::hypot(p.x - from.x, p.y - from.y));
    let size = anchor.at.length() + far + 2.0 * length;
    let rounding = ROUNDING * size;
    let kept = exact
        .then(|| anchor.exact(curve, span, [&start, &end], slack + rounding, target))
        .flatten();
    if let Some(kept) = kept {
        return Ok(kept);
    }
    let mut follow = Follow {
        k,
        anchor,
        target,
        rounding,
        made: Vec::new(),
        bound: 0.0,
        u: [f64::INFINITY, f64::NEG_INFINITY],
        here: None,
        lead: false,
        chord: 0.0,
    };
    if let Round::Wall(wall) = &anchor.round {
        follow.here = Some(wall.anchor().clone());
        let start = drawn.map_or(Vec3::ZERO, |(p, _)| p);
        let lead = Curve::Line {
            start: Vec3::new(from.x, from.y, 0.0).to_array(),
            end: start.to_array(),
        };
        follow.lead = true;
        let lead = hermite::smooth_pieces(&lead, [0.0, 1.0]);
        for piece in lead.iter().flatten().filter(|piece| !piece.is_point()) {
            follow.piece(piece)?;
        }
        follow.lead = false;
    }
    for piece in &pieces {
        follow.piece(piece)?;
    }
    if let Some(kept) = follow.straight(curve) {
        return Ok(kept);
    }
    follow.spline()
}

/// Why a chain isn't folded.
#[derive(Debug)]
pub struct ChainRefusal {
    /// The curve refused, by its place in the chain.
    pub curve: usize,
    /// Its refusal ([`fold_curve`]).
    pub why: Box<SolidError>,
}

/// The flat `curves`, each from its first parameter to its second, folded onto the surface of
/// `anchor` as [`fold_curve`] folds one, with one point at each joint (module docs): between a curve
/// and the next, and where the chain is `closed` between the last and the first (two arcs that meet
/// there are left with their own rounding). Each lies within
/// `target` of its fold, what it was moved to meet its neighbours included. A curve with no length is
/// left out, and its neighbours meet over it; no curve comes back where none has a length. Drawn ends
/// less than a third of `target` apart always meet within it.
///
/// # Errors
/// [`ChainRefusal`]: the first curve that [`fold_curve`] refuses, or `NotCertified` for the first one
/// moved out of `target` to meet a neighbour, as where the drawn ends are too far apart.
pub fn fold_chain(
    k: &Kernel,
    anchor: &FlatAnchor,
    curves: &[(Curve, [f64; 2])],
    closed: bool,
    target: f64,
) -> std::result::Result<Vec<FoldedCurve>, ChainRefusal> {
    let fold = |i: usize, (curve, span): &(Curve, [f64; 2]), exact: bool| {
        fold_as(k, anchor, curve, *span, target / 3.0, exact).map_err(|why| ChainRefusal {
            curve: i,
            why: Box::new(why),
        })
    };
    let drawn: Vec<_> = curves
        .iter()
        .enumerate()
        .filter(|(_, (curve, span))| !no_length(curve, *span))
        .collect();
    let mut made = Vec::new();
    for &(i, one) in &drawn {
        made.push(fold(i, one, true)?);
    }
    let round = (closed && made.len() > 1).then(|| (made.len() - 1, 0));
    for (a, b) in (1..made.len()).map(|b| (b - 1, b)).chain(round) {
        let ends = made.get(a).zip(made.get(b));
        if !ends.is_some_and(|(before, after)| arcs_apart(before, after)) {
            continue;
        }
        if let Some((slot, &(i, one))) = made.get_mut(b).zip(drawn.get(b)) {
            *slot = fold(i, one, false)?;
        }
    }
    let mut moved = vec![0.0; made.len()];
    for next in 1..made.len() {
        meet(&mut made, &mut moved, [next - 1, next]);
    }
    if closed {
        if let Some(last) = made.len().checked_sub(1) {
            meet(&mut made, &mut moved, [last, 0]);
        }
    }
    for ((folded, by), (i, _)) in made.iter_mut().zip(moved).zip(&drawn) {
        folded.bound = (folded.bound + by) * (1.0 + ROUNDING);
        // The drawn ends can be apart, and so can two ways to one point of a wall that unrolls only
        // within its rounding.
        if !(folded.bound <= target) {
            let (bound, t) = (folded.bound, folded.span);
            let why = DevelopFailure::NotCertified { t, bound, target };
            return Err(ChainRefusal {
                curve: *i,
                why: Box::new(fail(why)),
            });
        }
    }
    Ok(made)
}

/// Whether the part of a flat curve is one point.
fn no_length(curve: &Curve, span: [f64; 2]) -> bool {
    hermite::smooth_pieces(curve, span).is_some_and(|pieces| pieces.iter().all(Smooth::is_point))
}

/// Whether both are arcs, and the end of the first and the start of the second further apart than
/// the rounding of the two.
fn arcs_apart(before: &FoldedCurve, after: &FoldedCurve) -> bool {
    let (Curve::Circle { radius: r0, .. }, Curve::Circle { radius: r1, .. }) =
        (&before.curve, &after.curve)
    else {
        return false;
    };
    let turns = [before.u, after.u].concat();
    let turns = turns.into_iter().fold(1.0, |m: f64, u| m.max(u.abs()));
    let ends = before.end(true).zip(after.end(false));
    ends.is_some_and(|(p, q)| {
        (p - q).length() > ROUNDING * (p.length() + q.length() + (r0 + r1) * (1.0 + turns))
    })
}

/// Give the end of the curve `a` and the start of the curve `b` one point (module docs). `moved` keeps
/// how far the farther moved end of each curve went.
fn meet(made: &mut [FoldedCurve], moved: &mut [f64], [a, b]: [usize; 2]) {
    let ends = made.get(a).zip(made.get(b));
    let Some((before, after)) = ends else {
        return;
    };
    let (arc, next_arc) = (before.is_arc(), after.is_arc());
    let point = if next_arc && !arc {
        after.end(false)
    } else {
        before.end(true)
    };
    let Some(point) = point else {
        return;
    };
    for (i, last) in [(a, true), (b, false)] {
        if let Some((folded, moved)) = made.get_mut(i).zip(moved.get_mut(i)) {
            *moved = moved.max(folded.move_end(last, point));
        }
    }
}

impl FoldedCurve {
    fn is_arc(&self) -> bool {
        matches!(self.curve, Curve::Circle { .. })
    }

    /// The curve's last point, or its first.
    fn end(&self, last: bool) -> Option<Vec3> {
        match &self.curve {
            Curve::Line { start, end } => Some(Vec3::from_array(if last { *end } else { *start })),
            Curve::Spline { points, .. } => {
                let end = if last { points.last() } else { points.first() };
                end.map(|p| Vec3::from_array(*p))
            }
            Curve::Circle { frame, radius } => {
                let [a, b] = self.span;
                let (s, c) = det::sin_cos(if last { b } else { a });
                let [o, x, y] = [frame.origin, frame.x_axis, frame.y_axis].map(Vec3::from_array);
                Some(o + x * (radius * c) + y * (radius * s))
            }
            _ => None,
        }
    }

    /// Move the curve's last point, or its first, to `to`, and say how far. An arc stays.
    fn move_end(&mut self, last: bool, to: Vec3) -> f64 {
        if self.is_arc() {
            return 0.0;
        }
        let Some(by) = self.end(last).map(|end| to - end) else {
            return 0.0;
        };
        match &mut self.curve {
            Curve::Line { start, end } => {
                *(if last { end } else { start }) = to.to_array();
            }
            Curve::Spline { points, .. } => {
                let mut pair = if last {
                    let mut back = points.iter_mut().rev();
                    [back.next(), back.next()]
                } else {
                    let mut front = points.iter_mut();
                    [front.next(), front.next()]
                };
                let [end, beside] = &mut pair;
                if let Some(end) = end {
                    **end = to.to_array();
                }
                if let Some(beside) = beside {
                    **beside = (Vec3::from_array(**beside) + by).to_array();
                }
            }
            _ => {}
        }
        by.length()
    }
}

/// At most how long a smooth piece is.
fn reach(piece: &Smooth) -> f64 {
    let ([a, b], [rate, ..]) = (piece.span(), piece.rates());
    (b - a) * rate * (1.0 + ROUNDING)
}

/// The flat point and rate of `piece` at `t`.
fn read(anchor: &FlatAnchor, piece: &Smooth, t: f64) -> Option<Flat> {
    piece.at(t).map(|(p, d)| anchor.flat(p, d))
}

impl FlatAnchor {
    /// The fold where it is a line or a circle within `target`: that of a flat line, from `start`
    /// to `end`, along a ruling or a cylinder's parallel, or of a flat arc about a cone's tip.
    /// `loose` is what the reading of the curve and the rounding of the result add.
    fn exact(
        &self,
        curve: &Curve,
        span: [f64; 2],
        [start, end]: [&Flat; 2],
        loose: f64,
        target: f64,
    ) -> Option<FoldedCurve> {
        let loose = loose + start.rad.max(end.rad);
        let made = match (curve, &self.round) {
            (Curve::Line { .. }, Round::Cylinder { .. }) => {
                let along = (end.mid.x - start.mid.x).abs();
                let up = (end.mid.y - start.mid.y).abs();
                if along <= up {
                    self.cylinder_ruling([start, end], along, loose)
                } else {
                    self.cylinder_parallel([start, end], loose, target)
                }
            }
            (Curve::Line { .. }, Round::Cone { .. }) => {
                self.cone_ruling([start, end], loose, target)
            }
            (Curve::Circle { frame, radius }, Round::Cone { .. }) => {
                self.cone_parallel(frame, *radius, span, start, loose, target)
            }
            _ => None,
        }?;
        (made.bound <= target).then_some(made)
    }

    /// A flat line that leaves the ruling through its start by at most `off`: at each point the
    /// fold is within `off` of that ruling's (the fold doesn't lengthen), and so are the ends the
    /// line is drawn through.
    fn cylinder_ruling(&self, [a, b]: [&Flat; 2], off: f64, loose: f64) -> Option<FoldedCurve> {
        let (pa, pb) = (self.fold(a)?, self.fold(b)?);
        Some(FoldedCurve {
            curve: Curve::Line {
                start: pa.p.to_array(),
                end: pb.p.to_array(),
            },
            span: [0.0, 1.0],
            bound: (2.0 * off + 2.0 * loose) * FRAME + pa.p_rad.max(pb.p_rad),
            u: [pa.u.min(pb.u), pa.u.max(pb.u)],
        })
    }

    /// A flat line along a cylinder's parallel: the circle at its middle height, at most half its
    /// rise off. A whole circle where it is a turn long within `target`; none past a turn.
    fn cylinder_parallel(
        &self,
        [a, b]: [&Flat; 2],
        loose: f64,
        target: f64,
    ) -> Option<FoldedCurve> {
        let Round::Cylinder {
            o,
            z,
            radius,
            u0,
            v0,
            ..
        } = &self.round
        else {
            return None;
        };
        let along = b.mid.x - a.mid.x;
        let height = v0 + 0.5 * (a.mid.y + b.mid.y);
        let off = 0.5 * (b.mid.y - a.mid.y).abs() + 2.0 * loose;
        let turn = [u0 + a.mid.x / radius, along / radius];
        self.arc(*o + *z * height, *radius, turn, off, target)
    }

    /// A flat line along a ruling of a cone. Let `far` be its end farther from the tip and `off`
    /// the distance of the near one from the ray through it: the line stays within `off` of a
    /// piece `m` of the ruling, at the same share of the way, and the fold of `m` is straight. Where
    /// no point of the ray behind the tip lies between the two, their folds are within `off`. Where
    /// one does, it is within `off` of `m`, so `m` is there within `off / sin θ` of the tip, θ the
    /// angle between the ruling and that ray (or a right angle), the line within `off` more, and their
    /// folds, both that near the tip, are within `off (1 + 2 / sin θ)`. The same holds for the near
    /// end, so the line through the folded ends counts it twice. A near end within an eighth of
    /// the target of the tip, or past it, is the tip.
    fn cone_ruling(&self, [a, b]: [&Flat; 2], loose: f64, target: f64) -> Option<FoldedCurve> {
        let Round::Cone { tip, .. } = &self.round else {
            return None;
        };
        let turned = a.mid.length() > b.mid.length();
        let (near, far) = if turned { (b, a) } else { (a, b) };
        let (n, f) = (near.mid.length(), far.mid.length());
        let ahead = near.mid.dot(far.mid) > 0.0;
        let to_tip = !ahead || n <= 0.125 * target;
        if !(f > 0.0) || (to_tip && !(n <= 0.125 * target)) {
            return None;
        }
        let cross = near.mid.x * far.mid.y - near.mid.y * far.mid.x;
        let off = if ahead { cross.abs() / f } else { n } + 2.0 * loose;
        let clear = if far.mid.x >= 0.0 {
            1.0
        } else {
            far.mid.y.abs() / f - ROUNDING
        };
        if !(clear > 0.0) {
            return None;
        }
        let off = off * (1.0 + 2.0 / clear);
        let folded = self.fold(far)?;
        let (p, more, u) = if to_tip {
            let (p, rad) = mid_rad(*tip);
            (p, rad + n, folded.u)
        } else {
            let near = self.fold(near)?;
            (near.p, near.p_rad, near.u)
        };
        let (start, end) = if turned { (folded.p, p) } else { (p, folded.p) };
        Some(FoldedCurve {
            curve: Curve::Line {
                start: start.to_array(),
                end: end.to_array(),
            },
            span: [0.0, 1.0],
            bound: 2.0 * off * FRAME + folded.p_rad.max(more),
            u: [u.min(folded.u), u.max(folded.u)],
        })
    }

    /// A flat arc whose centre is `off` from a cone's tip: moved by `off` it is about the tip, and
    /// its fold a parallel. Both arcs and what lies between them are proved off the ray behind the
    /// tip: the moved one stays `2 off / ρ` of an angle from it, whose sine is above `off / ρ`.
    fn cone_parallel(
        &self,
        frame: &Frame,
        rho: f64,
        [a, b]: [f64; 2],
        start: &Flat,
        loose: f64,
        target: f64,
    ) -> Option<FoldedCurve> {
        let Round::Cone {
            tip,
            z,
            sin,
            abs_sin,
            cos,
            side,
            u0,
            ..
        } = &self.round
        else {
            return None;
        };
        if !frame_is_orthonormal(frame) {
            return None;
        }
        let ([cx, cy, _], [xx, xy, _], [yx, yy, _]) = (frame.origin, frame.x_axis, frame.y_axis);
        let centre = self.flat(Vec3::new(cx, cy, 0.0), Vec3::ZERO);
        let off = centre.mid.length() + centre.rad + 2.0 * loose;
        if !(off <= target && rho > 4.0 * off) {
            return None;
        }
        let from = start.mid - centre.mid;
        let first = det::atan2(from.y, from.x);
        // The arc turns with its frame, the flat reflected or not.
        let way = if xx * yy - xy * yx > 0.0 { 1.0 } else { -1.0 } * self.right * self.up;
        let sweep = way * (b - a);
        if !(first.abs().max((first + sweep).abs()) < PI - 2.0 * off / rho - 1e-12) {
            return None;
        }
        let radius = rho * abs_sin.mid();
        let along = iv(rho) * iv(*side) * *cos;
        let [x, y, height] = combine(*tip, &[(*z, along)]);
        let (centre, rad) = mid_rad([x, y, height]);
        let turn = [u0 - first / sin.mid(), -sweep / sin.mid()];
        // The angles' own rounding, as lengths on the flat.
        let angles = rho * (2.0 * ATAN2_ERR + 2.0 * loose / rho) + ROUNDING * rho;
        self.arc(centre, radius, turn, off + rad + angles, target)
    }

    /// The circle of `radius` about `centre` on the axis, from the angle `u` round it over `sweep`: a
    /// whole circle where it is a turn within `target`, counted; `None` past a turn. `off` is what it
    /// is off by besides.
    fn arc(
        &self,
        centre: Vec3,
        radius: f64,
        [u, sweep]: [f64; 2],
        off: f64,
        target: f64,
    ) -> Option<FoldedCurve> {
        let (Round::Cylinder { x, y, .. } | Round::Cone { x, y, .. }) = &self.round else {
            return None;
        };
        let short = radius * (sweep.abs() - TWO_PI);
        let whole = short.abs() <= target;
        if !whole && short > 0.0 {
            return None;
        }
        let (s, c) = det::sin_cos(u);
        let way = if sweep < 0.0 { -1.0 } else { 1.0 };
        let turns = ROUNDING * radius * (1.0 + u.abs() + sweep.abs());
        Some(FoldedCurve {
            curve: Curve::Circle {
                frame: Frame {
                    origin: centre.to_array(),
                    x_axis: (*x * c + *y * s).to_array(),
                    y_axis: ((*y * c - *x * s) * way).to_array(),
                },
                radius,
            },
            span: [0.0, if whole { TWO_PI } else { sweep.abs() }],
            bound: (off + if whole { short.abs() } else { 0.0 } + turns) * FRAME,
            u: [u.min(u + sweep), u.max(u + sweep)],
        })
    }
}

/// A cubic step kept: its parameters, the fold at its ends, and whether the curve has a corner at
/// its start.
struct Step {
    t: [f64; 2],
    ends: [Folded; 2],
    corner: bool,
}

/// The cubic steps that follow a curve's fold, being made in order.
struct Follow<'a> {
    k: &'a Kernel,
    anchor: &'a FlatAnchor,
    target: f64,
    /// The rounding of a control point (module docs).
    rounding: f64,
    made: Vec<Step>,
    bound: f64,
    u: [f64; 2],
    /// Where the flat has been rolled to on a wall, and whether only to get to the curve's start.
    here: Option<Node>,
    lead: bool,
    /// How far the last step's chord may lie from the fold, on a wall.
    chord: f64,
}

/// Why a step isn't kept: it is halved, or, no longer than the target, refused with this. Or it is
/// cut at a parameter where it meets a knot line of a wall.
enum Halve {
    Unclear(DevelopFailure),
    Over(f64),
    At(f64),
}

impl Follow<'_> {
    /// Follow one smooth piece of the curve.
    fn piece(&mut self, piece: &Smooth) -> Result<()> {
        let unread = || fail(DevelopFailure::NotSpline);
        let [a, b] = piece.span();
        let [rate, ..] = piece.rates();
        let flat = |t: f64| read(self.anchor, piece, t).ok_or_else(unread);
        let mut todo = vec![(a, flat(a)?, b, flat(b)?, 0_u32)];
        let first = self.made.len();
        while let Some((t0, f0, t1, f1, level)) = todo.pop() {
            self.k.check_cancelled(OP)?;
            let why = match self.step(piece, [t0, t1], [&f0, &f1], first)? {
                Ok(()) => continue,
                Err(why) => why,
            };
            let m = match why {
                Halve::At(t) if t0 < t && t < t1 => t,
                _ => 0.5 * (t0 + t1),
            };
            let whole = (t1 - t0) * rate;
            // What the start is known to doesn't get smaller with the step.
            if let Some(known) = self.spent(piece) {
                return Err(fail(DevelopFailure::NotCertified {
                    t: [t0, t1],
                    bound: known,
                    target: self.target,
                }));
            }
            let stuck = level >= MAX_LEVEL
                || !(t0 < m && m < t1)
                || self.made.len() + todo.len() >= MAX_PIECES;
            match why {
                Halve::Unclear(why) if stuck || whole <= self.target => return Err(fail(why)),
                Halve::Over(bound) if stuck => {
                    return Err(fail(DevelopFailure::NotCertified {
                        t: [t0, t1],
                        bound,
                        target: self.target,
                    }));
                }
                Halve::At(_) if stuck => {
                    return Err(fail(DevelopFailure::KnotLine { t: [t0, t1] }));
                }
                _ => {}
            }
            let fm = read(self.anchor, piece, m).ok_or_else(unread)?;
            todo.push((m, fm, t1, f1, level + 1));
            todo.push((t0, f0, m, fm, level + 1));
        }
        Ok(())
    }

    /// What the place the flat has been rolled to on a wall is known to, where that leaves a step next to
    /// nothing of the target.
    fn spent(&self, piece: &Smooth) -> Option<f64> {
        let known = self.here.as_ref()?.off() + piece.slack() + self.rounding;
        (known > SPENT * self.target).then_some(known)
    }

    /// The step from `t0` to `t1` of `piece` between the flat points `f0` and `f1`, kept where its
    /// bound is within the target. `first` is the number of the piece's own first step.
    fn step(
        &mut self,
        piece: &Smooth,
        [t0, t1]: [f64; 2],
        [f0, f1]: [&Flat; 2],
        first: usize,
    ) -> Result<std::result::Result<(), Halve>> {
        let h = t1 - t0;
        if let (Round::Wall(wall), Some(here)) = (&self.anchor.round, &self.here) {
            let flat = |t: f64| read(self.anchor, piece, t).map(|f| f.mid);
            let ask = Ask {
                k: self.k,
                piece,
                t: [t0, t1],
                ends: [f0, f1],
                target: self.target,
                lead: self.lead,
                flat: &flat,
            };
            let lift = match wall.step(here, &ask)? {
                Ok(lift) => lift,
                Err(why) => return Ok(Err(why)),
            };
            let ends = [lift.start, lift.end];
            if !self.lead {
                let kept = self.keep(piece, [t0, t1], ends, [lift.remainder, lift.bend], first);
                if let Err(why) = kept {
                    return Ok(Err(why));
                }
                self.chord = lift.chord;
            }
            self.here = Some(lift.node);
            return Ok(Ok(()));
        }
        let rates @ [_, c2, ..] = piece.rates();
        let off = (h * h / 8.0 * c2 + piece.slack()) * FRAME;
        let rho = match self.anchor.clear(f0, f1, off, self.target) {
            Ok(rho) => rho,
            Err(why) => return Ok(Err(Halve::Unclear(why))),
        };
        let g @ [_, g2, ..] = self.anchor.rates(rho);
        let remainder = hermite::remainder(h, hermite::fourth(rates, g));
        if !(remainder <= self.target) {
            return Ok(Err(Halve::Over(remainder)));
        }
        // Proved further than the target from the tip, both ends have a fold.
        let at_tip = || fail(DevelopFailure::AtApex);
        let fold = |f: &Flat| self.anchor.fold(f).ok_or_else(at_tip);
        // The start of a step that goes on from the last is that one's end.
        let start = match self.made.last() {
            Some(Step { ends: [_, end], .. }) if self.made.len() > first => *end,
            _ => fold(f0)?,
        };
        let ends = [start, fold(f1)?];
        Ok(self.keep(piece, [t0, t1], ends, [remainder, g2], first))
    }

    /// The step with the folds `start` and `end` of its ends, kept where its bound is within the
    /// target: `remainder` is the cubic's own, `g2` a bound on the fold's second derivative.
    fn keep(
        &mut self,
        piece: &Smooth,
        [t0, t1]: [f64; 2],
        [start, end]: [Folded; 2],
        [remainder, g2]: [f64; 2],
        first: usize,
    ) -> std::result::Result<(), Halve> {
        let h = t1 - t0;
        let [c1, ..] = piece.rates();
        let slack = piece.slack() * FRAME;
        let rate_slack = piece.rate_slack() * FRAME + g2 * slack * c1;
        let (start, corner) = match self.made.last() {
            Some(Step { ends: [_, end], .. }) if self.made.len() > first => (*end, false),
            Some(Step { ends: [_, end], .. }) => joined(end, &start, rate_slack),
            None => (start, false),
        };
        let points = start.p_rad.max(end.p_rad) + slack;
        let ends = 0.25 * h * (start.d_rad.max(end.d_rad) + rate_slack);
        let bound = (remainder + points + ends + self.rounding) * (1.0 + ROUNDING);
        if !(bound <= self.target) {
            return Err(Halve::Over(bound));
        }
        self.bound = self.bound.max(bound);
        let ([lo, hi], [a, b]) = (self.u, reached(&start, &end, h));
        self.u = [lo.min(a), hi.max(b)];
        self.made.push(Step {
            t: [t0, t1],
            ends: [start, end],
            corner,
        });
        Ok(())
    }

    /// The one step of a flat line whose fold on a wall is straight within the target: along a ruling, or
    /// where the wall is flat. The chord keeps the line's own speed, as the fold does.
    fn straight(&self, curve: &Curve) -> Option<FoldedCurve> {
        let (Curve::Line { .. }, Round::Wall(_)) = (curve, &self.anchor.round) else {
            return None;
        };
        let [Step { ends: [a, b], .. }] = self.made.as_slice() else {
            return None;
        };
        let slack = self.rounding + a.p_rad.max(b.p_rad);
        let bound = (self.chord + slack) * (1.0 + ROUNDING);
        // The line is read over [0, 1] of the curve's own parameter.
        (bound <= self.target).then_some(FoldedCurve {
            curve: Curve::Line {
                start: a.p.to_array(),
                end: b.p.to_array(),
            },
            span: [0.0, 1.0],
            bound,
            u: self.u,
        })
    }

    /// The steps as one cubic B-spline on the curve's parameter: a double knot between two steps
    /// that run on at one rate, a triple one, and the point, at a corner.
    fn spline(self) -> Result<FoldedCurve> {
        let (Some(first), Some(last)) = (self.made.first(), self.made.last()) else {
            return Err(fail(DevelopFailure::NotSpline));
        };
        let ([a, _], [_, b]) = (first.t, last.t);
        let mut knots = vec![a; 4];
        let mut points = vec![first.ends[0].p.to_array()];
        for (i, step) in self.made.iter().enumerate() {
            let ([t0, t1], [start, end]) = (step.t, step.ends);
            if i > 0 {
                knots.extend([t0; 2]);
            }
            if step.corner {
                knots.push(t0);
                points.push(start.p.to_array());
            }
            let inner = hermite::cubic_inner(start.p, start.d, end.p, end.d, t1 - t0);
            points.extend(inner.map(Vec3::to_array));
        }
        points.push(last.ends[1].p.to_array());
        knots.extend([b; 4]);
        Ok(FoldedCurve {
            curve: Curve::Spline { knots, points },
            span: [a, b],
            bound: self.bound,
            u: self.u,
        })
    }
}

/// The least and greatest angle of the step of length `h` from `start` to `end`: of the cubic with
/// their angles and rates, at its ends and where its own rate is 0 between them.
fn reached(start: &Folded, end: &Folded, h: f64) -> [f64; 2] {
    let (m0, m1, rise) = (h * start.du, h * end.du, end.u - start.u);
    // `u(s) = u₀ + s (m₀ + s (b + s c))`, so its rate is `m₀ + 2 b s + 3 c s²`.
    let (b, c) = (3.0 * rise - 2.0 * m0 - m1, m0 + m1 - 2.0 * rise);
    // Its zeros without cancellation; none, or one past the step, is no `s` in it.
    let root = (b * b - 3.0 * c * m0).sqrt();
    let q = -(b + if b < 0.0 { -root } else { root });
    let turns = [q / (3.0 * c), m0 / q];
    let inside = turns.into_iter().filter(|s| *s > 0.0 && *s < 1.0);
    let at = inside.map(|s| start.u + s * (m0 + s * (b + s * c)));
    at.chain([end.u])
        .fold([start.u; 2], |[lo, hi], u| [lo.min(u), hi.max(u)])
}

/// The start of a smooth piece of the curve, folded as `start`, after one that ended as `end`: the
/// end's point, and its rate too where the two rates are one within their rounding, the
/// differences counted; and whether they are not, so the curve has a corner there.
fn joined(end: &Folded, start: &Folded, rate_slack: f64) -> (Folded, bool) {
    let turned = (start.d - end.d).length();
    let corner = !(turned <= start.d_rad + end.d_rad + 2.0 * rate_slack);
    let p_rad = start.p_rad + (start.p - end.p).length();
    let joined = if corner {
        Folded {
            p: end.p,
            p_rad,
            ..*start
        }
    } else {
        Folded {
            p_rad,
            d_rad: start.d_rad + turned,
            ..*end
        }
    };
    (joined, corner)
}

#[cfg(test)]
#[path = "fold_curve_tests.rs"]
mod tests;
