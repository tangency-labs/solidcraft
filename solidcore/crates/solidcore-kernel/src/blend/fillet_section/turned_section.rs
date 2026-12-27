//! A G^n round of one radius round a whole or partial circle, between two faces of revolution
//! about its axis (planes square to it, cylinders, cones), held as one turned net (not the
//! fork's).
//!
//! There every section is one curve turned about the axis. In the half-plane through the axis
//! the faces are the lines `X + tau e_i` from the rim's point X, `e_i` the step to the contact
//! `rho_i`. The ball of radius `tau r` in the wedge touches them at `F_i(tau) = X + tau e_i`, so
//! the section's jets are `c_i0 = rho_i`, `c_i1 = e_i` and 0 above (a line has no normal part,
//! [`super::station::gn_top_jets`]), and its control points are
//!
//! `W_j (P_j - X) = (g_00j + g_01j) e_0 + (g_10j + g_11j) e_1` ([`super::form`]),
//!
//! with the wedge's own thumbweight, the same at every station. Turned with the leader, a
//! rational circle about the axis whose normal planes are those half-planes, they are a net on
//! the leader's knots: a rational curve moved by an affine map keeps its weights and parameter
//! (Piegl & Tiller, *The NURBS Book*, §4.2). So the net at (s, t) is the definition's point at
//! (s, t), exactly, where a traced round takes a cubic Hermite piece per station.
//!
//! Its certificate ([`closed_form_distance`], what [`super::recertify`] tries on such a net)
//! reads the same form from the definition alone and bounds the net's distance from it.
//!
//! **Along the rim** the net goes on by the same form: [`Turned::along`] gives its pieces over any
//! stretch of the leader, which [`over_a_turn`] turns about the axis, with its faces, so that one
//! definition covers a whole turn from anywhere (`crate::surface::extend::blend`).
//!
//! **Faces not quite about one axis** ([`Turned::of`]). Face i is the closed form's `f_i` moved
//! rigidly: turned by `a_i` about its point on the axis at height `z_i` and shifted by `o_i`, so
//! no point within `size` of the origin moves by more than `m_i = a_i (size + |z_i|) + o_i`, nor
//! does a distance from the face change by more. `M = sum m_i`, `s` the sine between the lines,
//! `r_c` the ball's centre's radius, `h` its distance from the rim, `T = sum a_i + M / r_c`,
//! which bounds how far both unit normals turn together (the second term: the moved point's
//! direction from the axis). In the section's plane, for a ball of the same radius:
//!
//! - the centre is where both distances are r: off by at most `M / s`, so a foot by at most
//!   `d0 = M / s + r T`;
//! - the centre's step per relative radius solves `n_i . c' = r`, `|c'| = h`: off by `h T / s`,
//!   and the foot's, `c' - r n_i - r (Dn_i) c'`, where `Dn_i` (at most `1 / r_c`) sees only what of
//!   `c'` is square to the face's own half-plane, by at most `d1 = h T (1 / s + 1 + r / r_c)`;
//! - the top jet is half the face's curvature (at most one over the foot's radius) along the
//!   foot's step, zero in the closed form: at most `d2 = q^2 / (2 r_foot)`, `q = d1 + setback T`;
//! - over `[0, 1]` a point's jets enter by convex weights times at most 1, so it is off by at
//!   most `d0 + d1 + d2`;
//! - the equal area thumbweight falls as the wedge's half angle `u` rises: a wider ball angle
//!   takes more (`(sin u - u cos u) / sin^3 u` rises, by `3 sin x < x (2 + cos x)`), and a larger
//!   w less (both coordinates of a section's point along the lines fall, so its region shrinks).
//!   Its values at the ends of u's range are therefore its range, `u` within `T / 2`, and a point
//!   moves by at most `setback / (4 (1 - w))` per unit of w (`1 - w + w t >= 2 sqrt((1 - w) t (1 -
//!   t))`).
//!
//! The terms of second order are held by a factor 1.01 where every one of these is at most
//! [`LEAN`] of its scale; a rim that leans more has no closed form here and goes to the sessions.
//!
//! Upstream: none (not upstream; solidcore-native). Deviations: none. No recursion.

use super::form::{bern_mul, gn_form_normalized};
use super::recertify::{extrapolate_curve, net_distance, pieces, precision_floor, recertify, Hpt};
use super::section::{gn_area_series, gn_equal_area_w, GnSectionFsg, GN_THUMBWEIGHT_EQUAL_AREA};
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::NOW;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::procedural_blend::convert::{from_record, to_record};
use crate::surface::procedural_blend::{BlendDefinitionInput, ProceduralBlend};
use crate::surface::surface::Surface;
use core::f64::consts::PI;

const OP: &str = "blend::fillet_section::turned_section";

/// The least sine between the faces' lines.
const LEAST_SINE: f64 = 1.0e-6;
/// How far, relative to their size, the seeds' feet may be from the closed form's: they only
/// say which way along its line each foot lies.
const FEET_REL: f64 = 1.0e-6;
/// How far from a circle about the axis the leader may be, relative to its radius: rounding.
const CIRCLE_REL: f64 = 1.0e-8;
/// How far each first-order move of [`Turned::of`]'s bounds may be, relative to its scale.
const LEAN: f64 = 1.0e-3;
/// How much more than a turn [`over_a_turn`]'s definition covers, of the turn: a length is solved
/// between two asks.
const OVERLAP: f64 = 1.0 / 64.0;

// (NaN is neither)
fn at_most(x: f64, most: f64) -> bool {
    x <= most
}

fn positive(x: f64) -> bool {
    x > 0.0
}

/// The control points of the section of order `n` and thumbweight `w` between the lines from
/// `rim` to its contacts at `rim + arms[i]`, in the half-plane through the axis: each point times
/// its weight, and the weight.
#[must_use]
pub fn section_row(n: usize, w: f64, rim: [f64; 2], arms: [[f64; 2]; 2]) -> Vec<([f64; 2], f64)> {
    let form = gn_form_normalized(n, w);
    form.w
        .iter()
        .enumerate()
        .map(|(j, &wj)| {
            let mut p = rim.map(|x| x * wj);
            for (g, arm) in form.g.iter().zip(arms) {
                let along: f64 = g.iter().take(2).filter_map(|gk| gk.get(j)).sum();
                for (x, a) in p.iter_mut().zip(arm) {
                    *x += along * a;
                }
            }
            (p, wj)
        })
        .collect()
}

/// A definition's section in the half-plane through the axis.
pub(crate) struct Turned {
    /// A point of the axis, and its unit direction.
    origin: Vec3,
    axis: Vec3,
    /// The section's control points as [`section_row`] gives them, (radius, height).
    row: Vec<([f64; 2], f64)>,
    /// The farthest the section reaches from `origin`.
    size: f64,
    /// The ball's centre, its distance from the rim, and the feet's least radius.
    centre: [f64; 2],
    reach: f64,
    foot: f64,
    /// How far a point of the section may be from this form, at one thumbweight, for faces not
    /// quite about one axis (module docs).
    lean: f64,
    /// The feet's distance from the rim.
    setback: f64,
    /// The thumbweight, and how far it may be off for the same reason and for rounding.
    w: [f64; 2],
}

/// The circle about the axis a span of the leader runs on.
struct Circle {
    height: f64,
    radius: f64,
    /// How far a point of the section may be from the closed form because the span is not quite
    /// that circle.
    off: f64,
}

/// A piece of a turned net along its rim, `[i along][j across]`, and its length in the leader's
/// parameter.
pub(crate) type AlongPiece = (Vec<Vec<Hpt>>, f64);

impl Turned {
    /// The closed form of `pb`'s definition; `None` where it is none: another section, faces of
    /// another kind or placement.
    pub(crate) fn of(k: &Kernel, pb: &ProceduralBlend) -> Result<Option<Self>> {
        let def = pb.definition();
        let r = def.offsets[0];
        // (the module's bounds are order 2's)
        if def.order != 2 || def.law.is_some() || def.chamfer.is_some() || def.offsets[1] != r {
            return Ok(None);
        }
        let supports = pb.supports();
        // (each proved on its form, which the definition evaluates)
        let [Some(a), Some(b)] =
            supports.map(|s| AnalyticSupport::check(k, s).ok().map(|a| a.implicit()))
        else {
            return Ok(None);
        };
        let Some((origin, axis)) = [a, b].iter().find_map(|f| match *f {
            Implicit::Cone { origin, axis, .. } => Some((origin, axis)),
            _ => None,
        }) else {
            return Ok(None);
        };
        // each face's line (a point and a unit direction, as (radius, height)), how far it turns
        // from the axis, how far off it lies, and the height the turn is about
        let mut lines = [([0.0; 2], [0.0; 2]); 2];
        let mut leans = [[0.0; 3]; 2];
        for ((line, lean), face) in lines.iter_mut().zip(&mut leans).zip([a, b]) {
            match face {
                Implicit::Plane {
                    origin: o,
                    normal: m,
                } => {
                    let square = axis.dot(m);
                    if square.abs() < 0.5 {
                        return Ok(None);
                    }
                    *line = ([0.0, (o - origin).dot(m) / square], [1.0, 0.0]);
                    *lean = [axis.cross(m).length(), 0.0, line.0[1]];
                }
                Implicit::Cone {
                    origin: o,
                    axis: d,
                    radius,
                    tan_angle,
                } => {
                    let slope = tan_angle * axis.dot(d).signum();
                    let shift = o - origin;
                    let z = shift.dot(axis);
                    let long = (1.0 + slope * slope).sqrt();
                    *line = ([radius - slope * z, 0.0], [slope / long, 1.0 / long]);
                    *lean = [axis.cross(d).length(), (shift - axis * z).length(), z];
                }
                Implicit::Sphere { .. } | Implicit::Torus { .. } => return Ok(None),
            }
        }
        let [(p0, d0), (p1, d1)] = lines;
        let cross = |u: [f64; 2], v: [f64; 2]| u[0] * v[1] - u[1] * v[0];
        let dot = |u: [f64; 2], v: [f64; 2]| u[0] * v[0] + u[1] * v[1];
        let sine = cross(d0, d1);
        if !positive(sine.abs() - LEAST_SINE) {
            return Ok(None);
        }
        let along = cross([p1[0] - p0[0], p1[1] - p0[1]], d1) / sine;
        let rim = [p0[0] + along * d0[0], p0[1] + along * d0[1]];
        // the way to each foot: the seed's
        let s = def.leader.natural_interval().min();
        let mut feet = [[0.0; 2]; 2];
        for ((foot, seed), support) in feet.iter_mut().zip(&def.seeds).zip(supports) {
            let uv = seed.evaluate_point(s)?;
            let v = support.evaluate_point(k, Point2::new(uv.x, uv.y))? - origin;
            let z = v.dot(axis);
            *foot = [(v - axis * z).length(), z];
        }
        let step = |foot: [f64; 2]| [foot[0] - rim[0], foot[1] - rim[1]];
        let ways = [(d0, feet[0]), (d1, feet[1])].map(|(d, foot)| {
            let sign = dot(d, step(foot)).signum();
            [d[0] * sign, d[1] * sign]
        });
        let wedge = det::atan2(cross(ways[0], ways[1]).abs(), dot(ways[0], ways[1]));
        let setback = r / det::tan(wedge / 2.0);
        let arms = ways.map(|d| [d[0] * setback, d[1] * setback]);
        let size = det::hypot(rim[0], rim[1]) + setback + r;
        for (foot, arm) in feet.iter().zip(&arms) {
            let off = step(*foot);
            if !at_most(
                det::hypot(off[0] - arm[0], off[1] - arm[1]),
                FEET_REL * size,
            ) || !positive(foot[0])
            {
                return Ok(None);
            }
        }
        // the module's bounds for faces not quite about one axis
        let sine = sine.abs();
        let across = 2.0 * det::cos(0.5 * wedge);
        let reach = det::hypot(setback, r);
        let [w0, w1] = ways;
        let along = reach / across;
        let centre = [
            rim[0] + (w0[0] + w1[0]) * along,
            rim[1] + (w0[1] + w1[1]) * along,
        ];
        let foot = feet.iter().fold(f64::INFINITY, |m, f| m.min(f[0]));
        if !positive(centre[0]) {
            return Ok(None);
        }
        let turn: f64 = leans.iter().map(|[turn, ..]| turn).sum();
        let moved = 1.01
            * leans
                .iter()
                .map(|[turn, off, z]| turn * (size + z.abs()) + off)
                .sum::<f64>();
        let tilt = 1.01 * (turn + moved / centre[0]);
        let least = centre[0].min(foot).min(setback).min(r);
        if !(at_most(moved / sine, LEAN * least) && at_most(tilt / sine, LEAN)) {
            return Ok(None);
        }
        let d1 = 1.01 * reach * tilt * (1.0 / sine + 1.0 + r / centre[0]);
        let q = d1 + 1.01 * setback * tilt;
        let lean = moved / sine + r * tilt + d1 + 0.51 * q * q / foot;
        let w = if def.thumbweight == GN_THUMBWEIGHT_EQUAL_AREA {
            let u = 0.5 * (PI - wedge);
            let near = 0.51 * tilt + 8.0 * f64::EPSILON;
            let w = gn_equal_area_w(k, 2, u)?;
            let ends = [
                gn_equal_area_w(k, 2, u - near)?,
                gn_equal_area_w(k, 2, u + near)?,
            ];
            // and the root's own rounding: the sum's (2^-41 of it, `area_sides`) and the
            // target's, whose terms cancel at small u
            let area = gn_area_series(k, 2, w);
            let rounding = det::powi(2.0, -38) + 32.0 * f64::EPSILON / (u * u);
            let solved = rounding * area.at(0).abs() / area.at(1).abs();
            [
                w,
                ends.iter().fold(0.0_f64, |m, x| m.max((x - w).abs())) + solved,
            ]
        } else {
            [def.thumbweight, 0.0]
        };
        if !(w[1].is_finite() && positive(1.0 - w[0] - w[1])) {
            return Ok(None);
        }
        Ok(Some(Self {
            origin,
            axis,
            row: section_row(2, w[0], rim, arms),
            size,
            centre,
            reach,
            foot,
            lean,
            setback,
            w,
        }))
    }

    /// The number of its control points across.
    pub(crate) fn width(&self) -> usize {
        self.row.len()
    }

    /// Over the section's `t`, the most a point's jets enter it by, and how far a point may be
    /// from this form ([`Self::lean`], and the thumbweight's); `None` where the section's weight
    /// vanishes. Past `[0, 1]` each factor grows outward, so the ends say.
    fn lean_over(&self, t: [f64; 2]) -> Option<(f64, f64)> {
        let [w, off] = self.w;
        let (mut jets, mut weight) = (1.0_f64, 0.25 / (1.0 - w - off));
        for t in t.into_iter().filter(|t| !(0.0..=1.0).contains(t)) {
            let s = 1.0 - t;
            let (a, b) = (s * s * s, t * t * t);
            let parts = (a.abs() + b.abs()) / (a + b);
            for w in [w - off, w + off] {
                let (d, e) = (1.0 - w + w * t, 1.0 - w * t);
                if !(positive(d) && positive(e)) {
                    return None;
                }
                let most = (t / d).abs().max((s / e).abs()).max(1.0);
                jets = jets.max(parts * most * most);
                weight = weight.max(parts * (t * s).abs() / (d.min(e) * d.min(e)));
            }
        }
        Some((jets, self.lean * jets + self.setback * off * weight))
    }

    /// The circle about the axis through the first of the points of a span of the leader, and
    /// how far the span is from it. With `E` the largest Bernstein coefficient of `|q|^2 - R^2 w^2`
    /// and `F` that of the height, both times the weight, the span is within `E / (w^2 R) + F / w`
    /// of it, and its direction within `tilt` of the circle's: the derivatives of these, by their
    /// control points' differences, over that of the angle, whose numerator is `q x q'`. A section
    /// plane so turned holds the ball's centre that much of its distance from the leader further
    /// round, and the jets turn with it.
    fn circle_of(&self, points: &[Hpt]) -> Option<Circle> {
        let split = |&(p, w): &Hpt| {
            let v = p - self.origin * w;
            let z = v.dot(self.axis);
            (v - self.axis * z, z / w, w)
        };
        let points: Vec<(Vec3, f64, f64)> = points.iter().map(split).collect();
        let &(q0, height, w0) = points.first()?;
        let radius = q0.length() / w0;
        let (least, most) = points.iter().fold((f64::INFINITY, 0.0_f64), |(a, b), p| {
            (a.min(p.2), b.max(p.2))
        });
        if !(positive(least) && positive(radius) && most.is_finite()) {
            return None;
        }
        let ex = q0 * (1.0 / q0.length());
        let ey = self.axis.cross(ex);
        let of = |f: &dyn Fn(&(Vec3, f64, f64)) -> f64| points.iter().map(f).collect::<Vec<f64>>();
        let (x, y, w) = (of(&|p| p.0.dot(ex)), of(&|p| p.0.dot(ey)), of(&|p| p.2));
        let square = bern_mul(&x, &x)
            .into_iter()
            .zip(bern_mul(&y, &y))
            .zip(bern_mul(&w, &w))
            .fold(0.0_f64, |m, ((a, b), c)| {
                m.max((a + b - radius * radius * c).abs())
            })
            + 64.0 * f64::EPSILON * radius * radius * most * most;
        let flat = points
            .iter()
            .fold(0.0_f64, |m, p| m.max((p.1 - height).abs()));
        let steps = |v: &[f64]| -> Vec<f64> {
            v.windows(2)
                .map(|s| s.iter().rev().copied().reduce(|b, a| b - a).unwrap_or(0.0))
                .collect()
        };
        // (the degree's factor of `q'` is left out here and below)
        let angle = bern_mul(&x, &steps(&y))
            .into_iter()
            .zip(bern_mul(&y, &steps(&x)))
            .map(|(a, b)| a - b);
        let turning = angle.clone().fold(f64::INFINITY, f64::min);
        let turning = turning.max(-angle.fold(f64::NEG_INFINITY, f64::max));
        let ratio = most / least;
        let tilt = 3.1 * ratio * ratio * ratio * (square + most * most * radius * flat) / turning;
        let apart = square / (least * least * radius) + flat;
        let [rc, zc] = self.centre;
        if !(positive(turning)
            && at_most(apart, CIRCLE_REL * (radius + self.size))
            && at_most(tilt * (1.0 + self.reach / self.foot), LEAN))
        {
            return None;
        }
        let away = det::hypot(radius - rc, height - zc) + apart;
        let off =
            apart * self.size / radius + tilt * (1.01 * away * self.size / rc + 2.1 * self.reach);
        Some(Circle {
            height,
            radius,
            off,
        })
    }

    /// The section turned along `points`, a stretch of the leader on `circle` with the rounding
    /// `err` of its coordinates, over the section's `t`: its control points and their rounding.
    fn rows(
        &self,
        circle: &Circle,
        (points, err): (&[Hpt], f64),
        t: [f64; 2],
    ) -> Result<(Vec<Vec<Hpt>>, f64)> {
        let mut net = Vec::with_capacity(points.len());
        let far = 2.0 + self.origin.length() + circle.height.abs();
        let grows = self.row.iter().fold(0.0_f64, |m, &([rho, z], wj)| {
            m.max(wj * far + z.abs() + rho.abs() / circle.radius * far)
        });
        let mut rounding = err * grows;
        for &(p, w) in points {
            let out = p - self.origin * w - self.axis * (circle.height * w);
            let row: Vec<Hpt> = self
                .row
                .iter()
                .map(|&([rho, z], wj)| {
                    let x =
                        self.origin * (w * wj) + self.axis * (w * z) + out * (rho / circle.radius);
                    (x, w * wj)
                })
                .collect();
            let (row, e) = cut(&row, t)?;
            rounding = rounding.max(err * grows + e);
            net.push(row);
        }
        Ok((net, rounding))
    }

    /// The net over the stretch from `from` to `to` (either way round) of `leader`'s parameter
    /// and the section's `t` (either way), in that order: a piece for each span of the leader it
    /// crosses, and the largest rounding of their homogeneous coordinates. `None` where the leader
    /// ends before `to`, is no circle about the axis, or a piece would be shorter than `least`.
    pub(crate) fn along(
        &self,
        leader: &BSplineCurve,
        [from, to]: [f64; 2],
        t: [f64; 2],
        least: f64,
    ) -> Result<Option<(Vec<AlongPiece>, f64)>> {
        let (lo, hi) = (from.min(to), from.max(to));
        let span = leader.natural_interval();
        let room = span_room(span.min(), span.max());
        if lo < span.min() - room || hi > span.max() + room {
            return Ok(None);
        }
        let mut pieces = Vec::new();
        let mut rounding = 0.0_f64;
        for (points, a, b) in spans_of(leader)? {
            let (x, y) = (lo.max(a), hi.min(b));
            // (within the rounding of a knot the stretch is the next span's)
            if y - x <= room {
                continue;
            }
            if y - x < least {
                return Ok(None);
            }
            let Some(circle) = self.circle_of(&points) else {
                return Ok(None);
            };
            let mut at = [(x - a) / (b - a), (y - a) / (b - a)];
            if to < from {
                at.reverse();
            }
            let (stretch, err) = cut(&points, at)?;
            let (net, e) = self.rows(&circle, (&stretch, err), t)?;
            rounding = rounding.max(e);
            pieces.push((net, y - x));
        }
        if to < from {
            pieces.reverse();
        }
        Ok((!pieces.is_empty()).then_some((pieces, rounding)))
    }
}

/// How far two parameters of a leader over `[a, b]` may be and still be one: the rounding of a
/// face's map.
fn span_room(a: f64, b: f64) -> f64 {
    1.0e3 * f64::EPSILON * (a.abs() + b.abs()).max(1.0)
}

/// The leader's spans: their homogeneous control points and ends.
fn spans_of(leader: &BSplineCurve) -> Result<Vec<(Vec<Hpt>, f64, f64)>> {
    let spans = leader.nurb_ref()?.decompose_bez()?;
    Ok(spans
        .iter()
        .filter_map(|c| {
            let points = c
                .cpts()
                .iter()
                .map(|c| (Vec3::new(c.x, c.y, c.z), if c.w == NOW { 1.0 } else { c.w }))
                .collect();
            Some((points, *c.knots().first()?, *c.knots().last()?))
        })
        .collect())
}

/// A turned round's definition over a whole turn ([`over_a_turn`]).
pub(crate) struct WholeTurn {
    /// The definition (its net is not of it).
    pub(crate) blend: ProceduralBlend,
    /// What of its leader's parameter is the round's own: that plus this.
    pub(crate) shift: f64,
    /// The turn, in the leader's parameter.
    pub(crate) turn: f64,
    /// How far its leader has to run ([`OVERLAP`]), up or down; the leader may end up to a span
    /// and the overlap before.
    pub(crate) end: f64,
}

/// The definition of `pb`, whose leader is a whole circle, turned about the axis by whole spans of
/// the leader so that its first span holds the start of a turn from `far`, or, with `up` false, its
/// last span the end of a turn down from there. A round between `far` and the leader's other end is
/// then on the leader's own spans: only what is new may lie past them, where a leader carried on
/// has another parameter. Faces of revolution turned about their axis are the same
/// faces, and a leader of equal arcs is itself again, so both are definitions of one round; a
/// leader of others gives another parameter, which the net's certificate refuses. `None` where
/// `pb` is not such a round.
pub(crate) fn over_a_turn(
    k: &Kernel,
    pb: &ProceduralBlend,
    far: f64,
    up: bool,
) -> Result<Option<WholeTurn>> {
    let Some(form) = Turned::of(k, pb)? else {
        return Ok(None);
    };
    let leader = &pb.definition().leader;
    let span = leader.natural_interval();
    let (first, last) = (span.min(), span.max());
    let turn = last - first;
    let arm = |s: f64| -> Result<Vec3> {
        let v = leader.evaluate_point(s)? - form.origin;
        Ok(v - form.axis * v.dot(form.axis))
    };
    let begin = arm(first)?;
    if !(positive(turn) && at_most((arm(last)? - begin).length(), CIRCLE_REL * begin.length())) {
        return Ok(None);
    }
    let room = span_room(first, last);
    let mut into = (far - first) - ((far - first) / turn).floor() * turn;
    if up && turn - into <= room {
        into = 0.0;
    } else if !up && into <= room {
        into = turn;
    }
    let spans = spans_of(leader)?;
    // the leader's knot that comes to its start and end, and where `far` is then
    let (knot, start) = if up {
        let knots = spans.iter().map(|&(_, a, _)| a);
        let knot = knots
            .filter(|a| a - first <= into + room)
            .fold(first, f64::max);
        (knot, first + into - (knot - first))
    } else {
        let knots = spans.iter().map(|&(_, _, b)| b);
        let knot = knots
            .filter(|b| b - first >= into - room)
            .fold(last, f64::min);
        (knot, last - (knot - first - into))
    };
    let whole = turn * (1.0 + OVERLAP);
    let blend = if knot == first || knot == last {
        pb.clone()
    } else {
        let frame = |x: Vec3| Axis2Placement::new(form.origin, x, form.axis.cross(x));
        pb.placed_by(
            k,
            &Axis2Placement::from_to(&frame(begin), &frame(arm(knot)?)),
        )?
    };
    Ok(Some(WholeTurn {
        blend,
        shift: start - far,
        turn,
        end: if up { start + whole } else { start - whole },
    }))
}

/// Whether `round`'s record is proved again when it is read. A support whose record does not keep
/// its kind (its own form is off it) has no closed form then, and a turned net no other proof.
///
/// # Errors
///
/// A cancel and an empty fuel tank; any other failure is a record that is not.
pub(crate) fn reads_back(k: &Kernel, round: &ProceduralBlend) -> Result<bool> {
    let read = to_record(k, round).and_then(|rec| from_record(k, &rec));
    match read.and_then(|read| recertify(k, &read)) {
        Err(e) if e.is_cancelled() || e.is_out_of_fuel() => Err(e),
        proved => Ok(proved.is_ok()),
    }
}

/// `points` re-expressed over `[lo, hi]` of their parameter, and its rounding.
fn cut(points: &[Hpt], [lo, hi]: [f64; 2]) -> Result<(Vec<Hpt>, f64)> {
    if lo == 0.0 && hi == 1.0 {
        return Ok((points.to_vec(), 0.0));
    }
    extrapolate_curve(points, lo, hi)
}

/// The distance of `pb`'s net from its definition where it is this closed form, at most `bound`,
/// with `shift` added, and the thumbweight's range; `None` for any other net, or one not proved
/// within `bound`.
///
/// # Errors
///
/// Those of the evaluations; a net that is not this form is `None`, never an error.
pub(super) fn closed_form_distance(
    k: &Kernel,
    pb: &ProceduralBlend,
    bound: f64,
    shift: f64,
) -> Result<Option<(f64, [f64; 2])>> {
    let def = pb.definition();
    // (a traced round's leader is a polynomial)
    if def.order != 2 || !def.leader.is_rational()? {
        return Ok(None);
    }
    let Some(form) = Turned::of(k, pb)? else {
        return Ok(None);
    };
    let Ok(net) = pieces(pb, form.width(), def.leader.degree()?) else {
        return Ok(None);
    };
    let spans = spans_of(&def.leader)?;
    let mut worst = 0.0_f64;
    for piece in &net {
        k.check_cancelled(OP)?;
        let mid = 0.5 * (piece.s[0] + piece.s[1]);
        let Some((points, a, b)) = spans.iter().find(|(_, a, b)| *a <= mid && mid <= *b) else {
            return Ok(None);
        };
        let room = span_room(*a, *b);
        if piece.s[0] < a - room || piece.s[1] > b + room {
            return Ok(None);
        }
        let Some((circle, (jets, lean))) = form.circle_of(points).zip(form.lean_over(piece.t))
        else {
            return Ok(None);
        };
        let at = piece.s.map(|s| ((s - a) / (b - a)).clamp(0.0, 1.0));
        let (stretch, err) = cut(points, at)?;
        let (turned, rounding) = form.rows(&circle, (&stretch, err), piece.t)?;
        let mut distance = net_distance(&piece.net, &turned)?;
        if rounding > 0.0 {
            // (as `recertify` counts a re-expression's rounding)
            let flat = turned.iter().flatten();
            let least = flat.clone().fold(f64::INFINITY, |m, q| m.min(q.1)) - rounding;
            let reach = flat.fold(0.0_f64, |m, q| m.max(q.0.length() / q.1));
            if !positive(least) {
                return Ok(None);
            }
            distance += rounding * (2.0 + reach) / least;
        }
        worst = worst.max(distance + lean + jets * circle.off);
    }
    let floor = precision_floor(k, pb.supports(), def.order, pb.net())?;
    let total = worst + shift + floor;
    if !at_most(total, bound) {
        return Ok(None);
    }
    // (the closed form read as the definition reads it, at one point: a check of which side the
    // ball is on, not the proof)
    let Some(piece) = net.first() else {
        return Ok(None);
    };
    let half = |points: &[Hpt]| -> Result<Option<Hpt>> {
        Ok(extrapolate_curve(points, 0.5, 0.5)?.0.first().copied())
    };
    let mut middle = Vec::new();
    for row in &piece.net {
        middle.extend(half(row)?);
    }
    let Some((p, w)) = half(&middle)? else {
        return Ok(None);
    };
    let (s, t) = (
        0.5 * (piece.s[0] + piece.s[1]),
        0.5 * (piece.t[0] + piece.t[1]),
    );
    let at = super::definition::evaluate_definition(k, pb, s, t, 0, 0, false)?;
    let same = at
        .first()
        .and_then(|row| row.first())
        .is_some_and(|x| at_most((*x - p * (1.0 / w)).length(), bound));
    let [w, off] = form.w;
    Ok(same.then_some((total, [w - off, w + off])))
}

/// The round of `input` on `net`, its section turned with the leader, by its definition: the net
/// is proved within a tenth of `tol` of it, and the bound kept is that distance and
/// [`precision_floor`]'s room on top, as `Build`'s (`input`'s is not read). `None` where the net
/// is not that definition's, or its record would not prove again.
///
/// # Errors
///
/// Those of [`ProceduralBlend::create`] and of the evaluations.
pub fn turned_round(
    k: &Kernel,
    net: &BSplineSurface,
    input: &BlendDefinitionInput<'_>,
    tol: f64,
) -> Result<Option<Surface>> {
    let most = 0.1 * tol;
    let input = BlendDefinitionInput {
        bound: most,
        ..*input
    };
    let mut round =
        ProceduralBlend::create(k, net, &input, |n, w| GnSectionFsg::is_valid(n as usize, w))?;
    // (the floor grows with the rim's radius and says nothing of the net: past a tenth of a small
    // tolerance on a rim of some 100 mm, it is on top of what is asked of the net, not in it)
    let floor = precision_floor(k, round.supports(), input.order, net)?;
    let Some((proved, _)) = closed_form_distance(k, &round, most + floor, 0.0)? else {
        return Ok(None);
    };
    // (room for the floor of a proof in another frame, as `Build` leaves it)
    round.def.bound = proved + 3.0 * floor;
    // (one that would not be is left to the traced build)
    Ok(reads_back(k, &round)?.then(|| Surface::from(round)))
}
