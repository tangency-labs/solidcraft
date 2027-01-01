//! Geodesics of a plane, a cylinder and a cone in closed form (#43241). Not upstream.
//!
//! Each of the three unrolls flat without stretching, so a geodesic of it is a straight line of
//! the unrolled surface, and a point `s` along one is a few operations: no differential equation
//! is integrated. With `r` the distance from the axis, `a` the cone's half angle, `h` the height
//! along the axis and `e_g`, `e_t` the unit directions along the ruling (up the axis) and round
//! the axis:
//!
//! - **Plane.** `P + s w`.
//! - **Cylinder.** Unrolled, `(r theta, h)` are Cartesian: leaving along `w = w_g e_g + w_t e_t`
//!   the geodesic climbs `s w_g` and turns `s w_t / r`; its direction keeps both parts (a helix).
//! - **Cone.** Unrolled about its apex, `(L, theta sin a)` are polar, `L = r / sin a` the
//!   distance from the apex along the ruling. The line from `(L, 0)` along `(w_r, w_t)` (`w_r`
//!   away from the apex) reaches `(L + s w_r, s w_t)`, whose length `L'` and angle `phi` give
//!   `r' = r + (L' - L) sin a` and the turn `phi / sin a`; its direction turns by `-phi` against
//!   the ruling and the circle there. `L' - L` is formed as `(2 L s w_r + s^2) / (L' + L)`, so
//!   nothing cancels where the cone is nearly a cylinder and `L` is long.
//!
//! **Which surfaces.** Only one that is one of the three: a plane, cylinder or cone by its kind,
//! which evaluates its points by its own formula, or a B-spline, a surface of extrusion or of
//! revolution whose net is proved to be one with its standard structure
//! ([`analytic_of`] with a support, by [`crate::surface::implicit::lies_on`]). Its parameter
//! lines are then the rulings and circles (or a plane's affine net) and its parameter box is a
//! range of height by a range of angle. Nothing within a mere tolerance of one is taken: a net
//! whose points are off by more than their rounding is integrated.
//!
//! A cylinder or cone held as a B-spline and carried on past its sides keeps a joint where each
//! side was: three rows or more along its rulings, and spans of unequal end weights round it. That
//! is no standard structure, but the net is still proved to be the cylinder or cone
//! ([`ConeForm`]), its straight lines can only be rulings, and it is taken where each of its rows
//! round the axis lies at one height ([`carried_on`]).
//!
//! Such a net can run through the cone's apex and out on the other side of it, where a cone by its
//! kind stops. The two sides are one cone each, with the apex between them, and no geodesic goes
//! from one to the other but through it: each is unrolled, up to the apex ([`Round::parted`]), and a
//! geodesic stays on the one it starts on. The box's middle can lie on either: a short cone extended
//! far has most of its box past the apex.
//!
//! **Where it answers.** It gives `None`, and the caller integrates as it always has (with that
//! path's own refusals), for:
//! - a geodesic that runs out of the parameter box (one that stops at a side is answered: the
//!   length up to a height is a quadratic's root, up to a ruling the crossing of two lines), one
//!   that starts on a side moving out, or drifts out of one by no more than the settling;
//! - a geodesic that comes within [`APEX_CLEARANCE`] settlings of a cone's apex, where the surface
//!   has no tangent plane: past the apex there is no straight on. One that passes farther off
//!   turns by less than `pi / sin a` round the axis, however long it is, and is answered however
//!   often it goes round;
//! - more than 2^20 turns ([`MAX_TURNS`]).
//!
//! A strip that wraps round needs no care of its own: the turn is the whole angle, not taken into
//! one turn, and a box that is not the full turn is met at its ruling.
//!
//! `solidcore-develop` unrolls whole faces, but stands on this crate, so it can't be asked here.

use super::MAX_TURNS;
use crate::blend::fillet_section::station::as_b_spline;
use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3, PI};
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::surface::extend::ConeForm;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::recognise::analytic_of;
use crate::surface::surface::{Surface, SurfaceKind};

/// How far a point may lie past a side of the box and still be on it, against the size of the
/// coordinates: their rounding, some thousands of units in the last place.
const SIDE_REL: f64 = 1e-12;
/// The settlings a geodesic keeps off a cone's apex: the tolerance it is made to.
const APEX_CLEARANCE: f64 = 10.0;
/// How far a tangent may lean off the ruling, or the circle, it is told to be (a sine): the
/// surface is proved already, so this only tells the two directions apart.
const LEAN: f64 = 1e-6;
/// The longest step of the angle read from one point of a circle to the next, under half a turn
/// (past which the way round is not told).
const LONGEST_STEP: f64 = 2.5;
/// The most an angle read between two points as good as one can be: the rounding of their
/// coordinates against the radius. Its sign says nothing of the way round.
const STILL: f64 = 1e-9;

/// A surface that unrolls flat, over its parameter box.
#[derive(Debug)]
pub(super) struct Unrolled {
    shape: Shape,
    /// The cone's other side, past the apex, where the box runs on over it ([`Round::parted`]).
    beyond: Option<Round>,
    /// 1 where the surface's own normal (`S_u x S_v`) is the shape's, -1 where it is against it.
    sense: f64,
    /// How far past a side of the box is still on it.
    slack: f64,
    /// How near an integration would have settled.
    settle: f64,
}

#[derive(Debug)]
enum Shape {
    Plate(Plate),
    Round(Round),
}

/// A plane over the parallelogram `corner + a sides[0] + b sides[1]`, `a` and `b` in `[0, 1]`.
#[derive(Debug)]
struct Plate {
    corner: Vec3,
    sides: [Vec3; 2],
    normal: Vec3,
    /// The parallelogram's width across each parameter: the length one of `a` (of `b`) spans
    /// square to the side of constant `a` (`b`).
    widths: [f64; 2],
}

/// A cylinder or a cone over a range of height and of angle.
#[derive(Debug)]
struct Round {
    origin: Vec3,
    axis: Vec3,
    /// The directions the angle is measured from and to, square to the axis and each other.
    x: Vec3,
    y: Vec3,
    /// The radius at the origin's height, and what it grows by per unit of height.
    radius: f64,
    tan: f64,
    /// The sine (signed as `tan`) and cosine of the half angle.
    sin: f64,
    cos: f64,
    heights: [f64; 2],
    /// The range of angle about 0 (`x`); `None` for the full turn.
    angles: Option<[f64; 2]>,
}

/// A point of the surface a geodesic leaves.
#[derive(Debug, Clone, Copy)]
pub(super) struct Start {
    pub(super) p: Point3,
    /// The surface's own unit normal there (`S_u x S_v`).
    pub(super) normal: Vec3,
    /// A plate's `(a, b)`; a round one's height and angle.
    at: [f64; 2],
    /// Whether it lies on the cone's other side ([`Unrolled::beyond`]).
    beyond: bool,
}

/// The end of a geodesic.
#[derive(Debug, Clone, Copy)]
pub(super) struct End {
    pub(super) p: Point3,
    /// The geodesic's unit direction there.
    pub(super) along: Vec3,
    /// The surface's own unit normal there.
    pub(super) normal: Vec3,
}

/// The cylinder or cone that `s`, a B-spline without that structure, is proved to be
/// ([`ConeForm::read`]), where its rows round the axis are circles: every control point of a row at
/// one height, to the rounding of its coordinates. Then its parameter lines are rulings and turns
/// about the axis, and its ends are circles. `None` for any other surface, one that ends on
/// slanted sections of a cylinder among them.
fn carried_on(k: &Kernel, s: &Surface) -> Result<Option<Implicit>> {
    let Some(implicit) = ConeForm::read(k, s)?.map(|form| form.implicit()) else {
        return Ok(None);
    };
    let Implicit::Cone { origin, axis, .. } = implicit else {
        return Ok(None);
    };
    let (Ok(axis), Some(form)) = (axis.unitize(), as_b_spline(k, s)?) else {
        return Ok(None);
    };
    let Some(net) = form.gw_nurb() else {
        return Ok(None);
    };
    let round_u = match net.degrees() {
        (2, 1) => true,
        (1, 2) => false,
        _ => return Ok(None),
    };
    // (its weights are proved positive)
    let mut size = size_of(origin);
    let mut heights: Vec<Vec<f64>> = Vec::new();
    for row in net.rows() {
        let mut along = Vec::new();
        for c in row {
            let p = Vec3::new(c.x / c.w, c.y / c.w, c.z / c.w);
            size = size.max(size_of(p));
            along.push((p - origin).dot(axis));
        }
        heights.push(along);
    }
    let near = SIDE_REL * size;
    let level = |a: &f64, b: &f64| (a - b).abs() <= near;
    let circles = if round_u {
        heights
            .iter()
            .zip(heights.iter().skip(1))
            .all(|(row, next)| row.iter().zip(next).all(|(a, b)| level(a, b)))
    } else {
        heights
            .iter()
            .all(|row| row.iter().zip(row.iter().skip(1)).all(|(a, b)| level(a, b)))
    };
    Ok(circles.then_some(implicit))
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn size_of(v: Vec3) -> f64 {
    v.x.abs().max(v.y.abs()).max(v.z.abs())
}

/// `s`'s point and first derivatives at `uv`.
fn tangents(k: &Kernel, s: &Surface, uv: Point2) -> Result<Option<[Vec3; 3]>> {
    let d = s.evaluate(k, uv, 1, 1, EvaluateFlags::default())?;
    let at = |i: usize, j: usize| d.get(i).and_then(|r| r.get(j)).copied();
    Ok(match (at(0, 0), at(1, 0), at(0, 1)) {
        (Some(p), Some(su), Some(sv)) if finite(p) && finite(su) && finite(sv) => Some([p, su, sv]),
        _ => None,
    })
}

impl Unrolled {
    /// `surface` over `domain` unrolled, `periods` its periods along u and v there (0: none);
    /// `None` where it is not proved to be a plane, a cylinder or a cone, or its box is not read
    /// (module notes).
    ///
    /// # Errors
    /// A cancelled run. Any other failure to prove it or to read its box is `None`: the geodesics
    /// are then integrated. So is work that has run out while it was proved: the proof is an
    /// extra, and whether the run may go on is for the integration's own polls to say.
    pub(super) fn of(
        k: &Kernel,
        surface: &Surface,
        domain: &Extent2d,
        periods: (f64, f64),
        settle: f64,
    ) -> Result<Option<Self>> {
        match Self::read(k, surface, domain, periods, settle) {
            Err(e @ SolidError::Cancelled { .. }) => Err(e),
            read => Ok(read.unwrap_or_default()),
        }
    }

    fn read(
        k: &Kernel,
        surface: &Surface,
        domain: &Extent2d,
        periods: (f64, f64),
        settle: f64,
    ) -> Result<Option<Self>> {
        let implicit = match surface.kind() {
            SurfaceKind::Plane(_) | SurfaceKind::Cone(_) => match AnalyticSupport::of(surface) {
                Some(support) => support.implicit(),
                None => return Ok(None),
            },
            SurfaceKind::BSpline(_)
            | SurfaceKind::SurfOfExtrusion(_)
            | SurfaceKind::SurfOfRevolution(_) => {
                // (no tolerance: only what is proved, and with the structure that makes the
                // parameter lines rulings and circles)
                match analytic_of(k, surface, 0.0)? {
                    Some(r) if r.exact && r.support.is_some() => r.implicit,
                    _ => match carried_on(k, surface)? {
                        Some(implicit) => implicit,
                        None => return Ok(None),
                    },
                }
            }
            _ => return Ok(None),
        };
        let Some([p, su, sv]) = tangents(k, surface, domain.mid())? else {
            return Ok(None);
        };
        let Ok(normal) = su.cross(sv).unitize() else {
            return Ok(None);
        };
        let mut beyond = None;
        let (shape, shape_normal) = match implicit {
            Implicit::Plane { .. } if periods == (0.0, 0.0) => {
                let Some(plate) = Plate::read(k, surface, domain, p)? else {
                    return Ok(None);
                };
                let n = plate.normal;
                (Shape::Plate(plate), n)
            }
            Implicit::Cone { .. } => {
                let Some(round) = Round::read(k, surface, domain, periods, &implicit, [p, su, sv])?
                else {
                    return Ok(None);
                };
                let n = round.normal(round.x);
                let (round, other) = round.parted();
                beyond = other;
                (Shape::Round(round), n)
            }
            _ => return Ok(None),
        };
        let facing = normal.dot(shape_normal);
        // (the surface's normal is the shape's, either way: anything else was misread)
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(facing.abs() >= 1.0 - LEAN) {
            return Ok(None);
        }
        let slack = SIDE_REL * shape.size().max(beyond.as_ref().map_or(0.0, Round::size));
        Ok((slack.is_finite() && settle.is_finite()).then_some(Self {
            shape,
            beyond,
            sense: facing.signum(),
            slack,
            settle,
        }))
    }

    /// The point of the surface nearest `p`, where a geodesic leaves it; `None` where it lies
    /// farther out of the box than the settling, or on a cone's or cylinder's axis.
    pub(super) fn start(&self, p: Point3) -> Option<Start> {
        let near = match &self.shape {
            Shape::Plate(s) => s.start(p, self.settle),
            Shape::Round(s) => s.start(p, self.settle),
        };
        // (a point has a height on one side of the apex only)
        let beyond = near.is_none();
        let other = || self.beyond.as_ref()?.start(p, self.settle);
        let (p, normal, at) = near.or_else(other)?;
        Some(Start {
            p,
            normal: normal * self.sense,
            at,
            beyond,
        })
    }

    /// The side of the cone `from` lies on: `near`, the shape, or the other.
    fn side_of<'a>(&'a self, near: &'a Round, from: &Start) -> &'a Round {
        match &self.beyond {
            Some(other) if from.beyond => other,
            _ => near,
        }
    }

    /// The end of the geodesic `length` long that leaves `from` along `w` (its part along the
    /// surface), where all of it lies in the box and off the apex; else `None`.
    pub(super) fn end(&self, from: &Start, w: Vec3, length: f64) -> Option<End> {
        let (p, along, normal) = match &self.shape {
            Shape::Plate(s) => s.end(from, w, length, self.slack),
            Shape::Round(s) => {
                let clearance = APEX_CLEARANCE * self.settle;
                self.side_of(s, from)
                    .end(from, w, length, self.slack, clearance)
            }
        }?;
        (finite(p) && finite(along)).then_some(End {
            p,
            along,
            normal: normal * self.sense,
        })
    }

    /// The length the geodesic from `from` along `w` runs until it first meets a side of the box
    /// moving out, and how fast it moves out across it there (per unit of length, square to the
    /// side in the surface); `None` where it never does.
    pub(super) fn exit(&self, from: &Start, w: Vec3) -> Option<(f64, f64)> {
        let met = match &self.shape {
            Shape::Plate(s) => s.exits(from, w),
            Shape::Round(s) => self.side_of(s, from).exits(from, w),
        };
        met.into_iter()
            .flatten()
            .filter(|(run, rate)| run.is_finite() && rate.is_finite())
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }
}

impl Shape {
    /// The size of the coordinates its points are made of.
    fn size(&self) -> f64 {
        match self {
            Self::Plate(p) => size_of(p.corner) + p.sides[0].length() + p.sides[1].length(),
            Self::Round(r) => r.size(),
        }
    }
}

impl Plate {
    /// The parallelogram `s` is over `domain`, `middle` its point at the box's middle.
    fn read(k: &Kernel, s: &Surface, domain: &Extent2d, middle: Vec3) -> Result<Option<Self>> {
        let (lo, hi) = (domain.min(), domain.max());
        let corner = s.evaluate_point(k, lo)?;
        let u = s.evaluate_point(k, Point2::new(hi.x, lo.y))? - corner;
        let v = s.evaluate_point(k, Point2::new(lo.x, hi.y))? - corner;
        let far = s.evaluate_point(k, hi)?;
        let size = size_of(corner) + u.length() + v.length();
        let affine = (corner + u + v)
            .distance(far)
            .max((corner + (u + v) * 0.5).distance(middle));
        let area = u.cross(v);
        let Ok(normal) = area.unitize() else {
            return Ok(None);
        };
        let widths = [area.length() / v.length(), area.length() / u.length()];
        let ok = affine <= 1e-9 * size && widths.iter().all(|w| w.is_finite() && *w > 0.0);
        Ok(ok.then_some(Self {
            corner,
            sides: [u, v],
            normal,
            widths,
        }))
    }

    /// `(a, b)` with `v = a sides[0] + b sides[1]`, of a vector of the plane.
    fn parts(&self, v: Vec3) -> [f64; 2] {
        let [e, f] = self.sides;
        let n = self.normal;
        let area = e.cross(f).dot(n);
        [v.cross(f).dot(n) / area, e.cross(v).dot(n) / area]
    }

    fn start(&self, p: Point3, settle: f64) -> Option<(Point3, Vec3, [f64; 2])> {
        let from = p - self.corner;
        let mut at = self.parts(from - self.normal * from.dot(self.normal));
        for (x, width) in at.iter_mut().zip(self.widths) {
            let on = x.clamp(0.0, 1.0);
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !((*x - on).abs() * width <= settle) {
                return None;
            }
            *x = on;
        }
        let [a, b] = at;
        let [e, f] = self.sides;
        Some((self.corner + e * a + f * b, self.normal, at))
    }

    /// `w`'s unit direction in the plane.
    fn along(&self, w: Vec3) -> Option<Vec3> {
        (w - self.normal * w.dot(self.normal)).unitize().ok()
    }

    fn end(&self, from: &Start, w: Vec3, length: f64, slack: f64) -> Option<(Point3, Vec3, Vec3)> {
        let w = self.along(w)?;
        // (a straight line that ends in the box is in it all along)
        let rates = self.parts(w);
        for ((x, rate), width) in from.at.into_iter().zip(rates).zip(self.widths) {
            let end = x + length * rate;
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !(-end * width <= slack && (end - 1.0) * width <= slack) {
                return None;
            }
        }
        Some((from.p + w * length, w, self.normal))
    }

    fn exits(&self, from: &Start, w: Vec3) -> [Option<(f64, f64)>; 4] {
        let Some(w) = self.along(w) else {
            return [None; 4];
        };
        let [ra, rb] = self.parts(w);
        let [a, b] = from.at;
        let [wa, wb] = self.widths;
        let side = |left: f64, rate: f64, width: f64| {
            (rate > 0.0).then(|| (left.max(0.0) / rate, rate * width))
        };
        [
            side(1.0 - a, ra, wa),
            side(a, -ra, wa),
            side(1.0 - b, rb, wb),
            side(b, -rb, wb),
        ]
    }
}

/// A geodesic's start on a [`Round`], its directions there and its own in them.
struct Leaving {
    /// The distance from the axis.
    r: f64,
    /// Unit, away from the axis.
    out: Vec3,
    /// Unit, round the axis.
    round: Vec3,
    /// The geodesic's parts up the ruling and round the axis, of length 1 together.
    up: f64,
    turn: f64,
}

impl Round {
    /// The cylinder or cone `implicit` that `s` is over `domain`: its heights and angles read off
    /// `s` along the lines through the box's middle, whose point and derivatives are `middle`. A
    /// cone's heights can run on past its apex, where its radius here is negative ([`Self::parted`]).
    fn read(
        k: &Kernel,
        s: &Surface,
        domain: &Extent2d,
        (period_u, period_v): (f64, f64),
        implicit: &Implicit,
        middle: [Vec3; 3],
    ) -> Result<Option<Self>> {
        let Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle: tan,
        } = *implicit
        else {
            return Ok(None);
        };
        let [p, su, sv] = middle;
        let Ok(axis) = axis.unitize() else {
            return Ok(None);
        };
        // the unit direction from the axis to a point, and its height
        let about = |p: Vec3| {
            let d = p - origin;
            let h = d.dot(axis);
            (d - axis * h).unitize().ok().map(|out| (out, h))
        };
        let Some((x, h_mid)) = about(p) else {
            return Ok(None);
        };
        let y = axis.cross(x);
        // which parameter runs round, the other along the ruling
        let share = |t: Vec3| t.dot(y).abs() / t.length();
        let round_u = if share(su) >= 1.0 - LEAN && share(sv) <= LEAN {
            true
        } else if share(sv) >= 1.0 - LEAN && share(su) <= LEAN {
            false
        } else {
            return Ok(None);
        };
        let (round_period, ruling_period) = if round_u {
            (period_u, period_v)
        } else {
            (period_v, period_u)
        };
        if ruling_period != 0.0 {
            return Ok(None);
        }
        let mid = domain.mid();
        let (ui, vi) = (domain.u_interval(), domain.v_interval());
        let (round_ivl, ruling_ivl) = if round_u { (ui, vi) } else { (vi, ui) };
        let uv = |round: Option<f64>, ruling: Option<f64>| {
            let (u, v) = if round_u {
                (round, ruling)
            } else {
                (ruling, round)
            };
            Point2::new(u.unwrap_or(mid.x), v.unwrap_or(mid.y))
        };
        let mut heights = [0.0; 2];
        for (h, at) in heights.iter_mut().zip([ruling_ivl.min(), ruling_ivl.max()]) {
            *h = (s.evaluate_point(k, uv(None, Some(at)))? - origin).dot(axis);
        }
        let heights = [heights[0].min(heights[1]), heights[0].max(heights[1])];
        let hyp = (1.0 + tan * tan).sqrt();
        let mut made = Self {
            origin,
            axis,
            x,
            y,
            radius,
            tan,
            sin: tan / hyp,
            cos: 1.0 / hyp,
            heights,
            angles: None,
        };
        // the equation `rho^2 = (radius + tan h)^2` is the same with both numbers negated: the
        // sign that makes the radius positive on the middle's side of the apex
        if made.radius_at(h_mid) < 0.0 {
            made.radius = -made.radius;
            made.tan = -made.tan;
            made.sin = -made.sin;
        }
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(made.radius_at(h_mid) > 0.0 && made.heights[0] < made.heights[1]) {
            return Ok(None);
        }
        if round_period > 0.0 {
            return Ok(Some(made));
        }
        // the angle from the middle to either end, added up over the halves of the knot spans
        let along = if round_u {
            SurfParamType::U
        } else {
            SurfParamType::V
        };
        let knots = s.knots_with_nurb(k, along, None)?.0;
        let middle_of_round = if round_u { mid.x } else { mid.y };
        let mut ends = [0.0; 2];
        for (end, to) in ends.iter_mut().zip([round_ivl.min(), round_ivl.max()]) {
            let (lo, hi) = (middle_of_round.min(to), middle_of_round.max(to));
            let mut stops: Vec<f64> = knots
                .iter()
                .copied()
                .filter(|t| *t > lo && *t < hi)
                .collect();
            stops.push(to);
            stops.sort_by(f64::total_cmp);
            if to < middle_of_round {
                stops.reverse();
            }
            let (mut from, mut out, mut sum) = (middle_of_round, x, 0.0_f64);
            for stop in stops {
                for at in [0.5 * (from + stop), stop] {
                    let Some((next, _)) = about(s.evaluate_point(k, uv(Some(at), None))?) else {
                        return Ok(None);
                    };
                    let step = det::atan2(out.cross(next).dot(axis), out.dot(next));
                    // (all one way round, and never so far that the way is not told; a box
                    // whose middle is a rounding off a knot starts with a step of no way)
                    let back = step * sum < 0.0 && step.abs().min(sum.abs()) > STILL;
                    if step.abs() > LONGEST_STEP || back {
                        return Ok(None);
                    }
                    sum += step;
                    out = next;
                }
                from = stop;
            }
            *end = sum;
        }
        let angles = [ends[0].min(ends[1]), ends[0].max(ends[1])];
        // both ways from the middle, and short of the full turn, so that a point has one angle
        let told = angles[0] < 0.0 && angles[1] > 0.0 && angles[1] - angles[0] <= 2.0 * PI - 1e-6;
        made.angles = Some(angles);
        Ok(told.then_some(made))
    }

    /// The side of the apex the middle of its angles and heights is on, up to the apex, and what
    /// its heights hold of the other; none where they end by the apex.
    ///
    /// Past the apex the ruling at an angle runs on the opposite side of the axis: there `out` is
    /// turned round and the radius and its slope change their signs. The surface's own normal,
    /// `S_u x S_v = r (out - tan axis)` but for a sign that is the same on both, then points away
    /// from the axis on both or towards it on both.
    fn parted(self) -> (Self, Option<Self>) {
        let [low, high] = self.heights;
        let past = [low, high].map(|h| self.radius_at(h) < 0.0);
        if past == [false; 2] {
            return (self, None);
        }
        // (a radius that changes its sign has a slope)
        let apex = -self.radius / self.tan;
        let (near, far) = if past[0] {
            ([apex, high], [low, apex])
        } else {
            ([low, apex], [apex, high])
        };
        let other = Self {
            x: -self.x,
            y: -self.y,
            radius: -self.radius,
            tan: -self.tan,
            sin: -self.sin,
            heights: far,
            ..self
        };
        let near = Self {
            heights: near,
            ..self
        };
        (near, Some(other))
    }

    /// The size of the coordinates its points are made of.
    fn size(&self) -> f64 {
        let [lo, hi] = self.heights;
        size_of(self.origin) + lo.abs().max(hi.abs()) + self.radius_at(lo).max(self.radius_at(hi))
    }

    fn radius_at(&self, h: f64) -> f64 {
        self.radius + self.tan * h
    }

    /// The unit normal away from the axis where `out` points away from it.
    fn normal(&self, out: Vec3) -> Vec3 {
        out * self.cos - self.axis * self.sin
    }

    /// The unit direction up the ruling there.
    fn ruling(&self, out: Vec3) -> Vec3 {
        out * self.sin + self.axis * self.cos
    }

    /// The direction away from the axis at the angle `at`.
    fn out(&self, at: f64) -> Vec3 {
        let (s, c) = det::sin_cos(at);
        self.x * c + self.y * s
    }

    fn start(&self, p: Point3, settle: f64) -> Option<(Point3, Vec3, [f64; 2])> {
        let d = p - self.origin;
        let h = d.dot(self.axis);
        let flat = d - self.axis * h;
        let rho = flat.length();
        // the nearest point of the ruling in the plane through the axis
        let foot = h + self.sin * (self.cos * (rho - self.radius) - self.sin * h);
        let on = foot.max(self.heights[0]).min(self.heights[1]);
        let r = self.radius_at(on);
        // (a point past the apex is on the cone's other side, wherever its foot on this one is)
        let this_side = self.radius_at(h) > 0.0;
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(this_side && (foot - on).abs() / self.cos <= settle && r > 0.0 && rho > 1e-6 * r) {
            return None;
        }
        let mut angle = det::atan2(flat.dot(self.y), flat.dot(self.x));
        if let Some([lo, hi]) = self.angles {
            // the copy of the angle nearest the range
            let past = |a: f64| (lo - a).max(a - hi).max(0.0);
            for copy in [angle - 2.0 * PI, angle + 2.0 * PI] {
                if past(copy) < past(angle) {
                    angle = copy;
                }
            }
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !(past(angle) * r <= settle) {
                return None;
            }
            angle = angle.max(lo).min(hi);
        }
        let out = self.out(angle);
        Some((
            self.origin + self.axis * on + out * r,
            self.normal(out),
            [on, angle],
        ))
    }

    fn leaving(&self, from: &Start, w: Vec3) -> Option<Leaving> {
        let [h, angle] = from.at;
        let out = self.out(angle);
        let round = self.axis.cross(out);
        let (up, turn) = (w.dot(self.ruling(out)), w.dot(round));
        let size = det::hypot(up, turn);
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(size > 0.0) {
            return None;
        }
        Some(Leaving {
            r: self.radius_at(h),
            out,
            round,
            up: up / size,
            turn: turn / size,
        })
    }

    fn end(
        &self,
        from: &Start,
        w: Vec3,
        length: f64,
        slack: f64,
        clearance: f64,
    ) -> Option<(Point3, Vec3, Vec3)> {
        let g = self.leaving(from, w)?;
        let [h, angle] = from.at;
        let inside = |h: f64| h >= self.heights[0] - slack && h <= self.heights[1] + slack;
        // the height, the radius and the angle turned at the end, and the direction there
        let (h, r, turned, up, turn) = if self.sin == 0.0 {
            (h + length * g.up, g.r, length * g.turn / g.r, g.up, g.turn)
        } else {
            let sin = self.sin.abs();
            let sense = self.sin.signum();
            let slant = g.r / sin;
            let away = sense * g.up;
            // what the distance from the apex has grown by `s` along
            let grown = |s: f64| {
                let far = det::hypot(slant + s * away, s * g.turn);
                (far, (s * (2.0 * slant * away + s)) / (far + slant))
            };
            // the point of it nearest the apex (the height's other end: the distance from the
            // apex falls to it and grows from it)
            let (near, dip) = grown((-slant * away).min(length).max(0.0));
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !(near > clearance) || !inside(h + sense * self.cos * dip) {
                return None;
            }
            let (far, more) = grown(length);
            let (c, s) = ((slant + length * away) / far, length * g.turn / far);
            (
                h + sense * self.cos * more,
                g.r + sin * more,
                det::atan2(s, c) / sin,
                sense * (away * c + g.turn * s),
                g.turn * c - away * s,
            )
        };
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(inside(h) && turned.abs() <= MAX_TURNS * 2.0 * PI) {
            return None;
        }
        // (the angle only grows or only falls along a geodesic: its end tells)
        if let Some([lo, hi]) = self.angles {
            let past = (lo - (angle + turned)).max(angle + turned - hi);
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !(past * r <= slack) {
                return None;
            }
        }
        let (s, c) = det::sin_cos(turned);
        let out = g.out * c + g.round * s;
        let round = g.round * c - g.out * s;
        Some((
            self.origin + self.axis * h + out * r,
            self.ruling(out) * up + round * turn,
            self.normal(out),
        ))
    }

    /// Where the geodesic leaves across the low and the high end of the ruling, and across the
    /// side of constant angle it turns towards.
    fn exits(&self, from: &Start, w: Vec3) -> [Option<(f64, f64)>; 4] {
        let Some(g) = self.leaving(from, w) else {
            return [None; 4];
        };
        let [h, angle] = from.at;
        let [low, high] = self.heights;
        // the angle left to the side it turns towards
        let left = self.angles.and_then(|[lo, hi]| {
            if g.turn > 0.0 {
                Some((hi - angle).max(0.0))
            } else if g.turn < 0.0 {
                Some((angle - lo).max(0.0))
            } else {
                None
            }
        });
        if self.sin == 0.0 {
            let end = |left: f64, rate: f64| (rate > 0.0).then(|| (left.max(0.0) / rate, rate));
            return [
                end(h - low, -g.up),
                end(high - h, g.up),
                left.map(|a| (g.r * a / g.turn.abs(), g.turn.abs())),
                None,
            ];
        }
        let sin = self.sin.abs();
        let sense = self.sin.signum();
        let slant = g.r / sin;
        let away = sense * g.up;
        let b = slant * away;
        // the far end from the apex and the near one, as the distance from the apex changes to
        // reach them: |(slant + s away, s turn)| = slant + change
        let (far, near) = if sense > 0.0 {
            ((high - h) / self.cos, (low - h) / self.cos)
        } else {
            ((h - low) / self.cos, (h - high) / self.cos)
        };
        let rate = |s: f64, change: f64| ((b + s) / (slant + change)).abs();
        let far = far.max(0.0);
        let c = far * (2.0 * slant + far);
        let root = (b * b + c).sqrt();
        // (the root that does not cancel)
        let s = if b > 0.0 { c / (b + root) } else { root - b };
        let across_far = Some((s, rate(s, far)));
        let near = near.min(0.0);
        let c = -near * (2.0 * slant + near);
        let across_near = (b < 0.0 && b * b >= c && slant + near > 0.0).then(|| {
            let s = c / ((b * b - c).sqrt() - b);
            (s, rate(s, near))
        });
        // the ruling the angle left turns to, unrolled: the crossing of two lines
        let across_side = left.map(|a| a * sin).filter(|a| *a < PI).and_then(|a| {
            let (s, c) = det::sin_cos(a);
            let across = g.turn.abs() * c - away * s;
            (across > 0.0).then(|| (slant * s / across, across))
        });
        [across_far, across_near, across_side, None]
    }
}
