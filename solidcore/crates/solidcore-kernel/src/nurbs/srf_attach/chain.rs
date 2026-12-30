//! A chain of curves as an attached side reads it: a conic edge as an exact spline, which way
//! the side runs along the chain, and where the chain's vertices fall on the side.
//!
//! Not upstream.
//!
//! **A conic as an exact spline** ([`conic_nurbs`]). A circle or an ellipse
//! `C(t) = O + r_1 cos t X + r_2 sin t Y` on an interval of its angle `t` is cut into the fewest
//! equal arcs of at most a quarter turn, and each arc `[t_k, t_(k+1)]` of sweep `Δ` is the
//! rational quadratic with end points `C(t_k)`, `C(t_(k+1))` of weight 1 and middle point
//! `(O + (r_1 cos m X + r_2 sin m Y) / cos(Δ/2))` of weight `cos(Δ/2)`, `m` the arc's middle
//! angle (Piegl and Tiller, *The NURBS Book*, §7.5, for the circle; an ellipse is the affine
//! image of a circle, which keeps a rational curve's weights). The arcs join on a knot of
//! multiplicity 2 at each `t_k`, so the spline's knots are the arcs' end angles and its range is
//! the interval itself. The curve is the conic exactly; its parameter is the angle only at the
//! knots ([`conic_angle`]).
//!
//! **The angle at a parameter** ([`conic_angle`]). On one arc with local parameter
//! `τ = (s - t_k) / Δ`, the rational quadratic above meets the conic at the angle `t` with
//! `tan((t - m) / 2) = tan(Δ/4) (2τ - 1)` (with `u = 2τ - 1` the arc's point is
//! `(cos θ (1 + u^2) + 1 - u^2, 2u sin θ) / D` in the frame of its middle, `θ = Δ/2`, and
//! `tan ψ = 2 k u / (1 - k^2 u^2)` with `k = tan(θ/2)` is the double-angle formula of
//! `tan(ψ/2) = k u`). Its derivatives follow: with `x = tan(Δ/4) (2τ - 1)`,
//! `dt/ds = 4 tan(Δ/4) / ((1 + x^2) Δ)` and `d²t/ds² = -16 tan²(Δ/4) x / ((1 + x^2)^2 Δ^2)`.
//!
//! **Which way the side runs** ([`runs_with_chain`]): the pairing of the side's ends with the
//! chain's ends whose distances add up to less.
//!
//! **Places that are one.** The places an attachment works with (the chain's vertices, the joints
//! of a neighbour's field, the lines of the sheet's grid, the ends of an edge and of a fade) reach
//! it by different computations, so two that are one point differ by rounding, and two that need
//! not differ at all can lie any distance apart. Taken as two, they leave a span as thin as the
//! difference, whose control points coincide and whose derivatives are rounding magnified by its
//! inverse length: a strip on it folds, its weights cannot be made positive, its knots are more
//! copies than its degree allows, or its offset has no normal. So which places are one is decided
//! once, before anything is cut, and every later step takes that one value. There are two kinds:
//! - **A place on a curve of the model** ([`onto_knot`], [`settled_range`]) is fixed in space, so
//!   it moves onto a knot of the curve only where the two are one point to the body: the curve
//!   between them within the tolerance of the place's point (its control points are, by the convex
//!   hull: positive weights). An edge's interval from a split whose cut was computed beside a joint
//!   of the curve's arcs, or the image of a join of the sheet's charts, is such a place. Two
//!   vertices further apart than the tolerance stay two.
//! - **A place on the side** ([`settled`]) is a choice: a chain vertex may meet the side anywhere,
//!   since each stretch between two of them is a change of parameter of its curve and the faces hold
//!   the curve exactly whatever the split; a fade may end anywhere. So such a place goes on the
//!   nearest line of the side's grid where it lies within a fixed fraction of the grid's span of it
//!   ([`SETTLE`]). That moves no point of the model or of the side's curve, and as a fraction of the
//!   span it does the same to a part and to its scaled copy.
//! - **A joint inside an edge** ([`joint_places`]) has one place where the edge's speed does not
//!   jump, and moved off it by a part `δ` of a stretch of the side, the speed jumps by about `δ`
//!   and the sheet creases by a part of that. So it goes on a line only where the two are one to what
//!   the sheet is checked and offset with: within [`ONE_PLACE`] of the line's shorter span, or with
//!   no more of the edge between them than [`ONE_POINT`]. A joint further off keeps its place, and
//!   the faces a span as thin as that: a joint cuts no face, and such spans thicken.
//! - **A vertex the chain runs on through smoothly** ([`vertex_places`]) is a joint of the chain, and
//!   goes on a line by the joints' measure. It also cuts the faces, so beside a line where a face ends
//!   anyway it would leave a face as thin as the distance; there it goes on the line within
//!   [`SLIVER_PLACE`] of the span or [`SLIVER_POINT`] of the chain, and the speed jumps by that much
//!   over the edges' own widths and lengths.
//!
//! **Where the vertices fall** ([`split_points`]): proportional to arc length along the side's
//! range, and then settled on the grid's lines (above). The lengths need only be close: the faces are
//! exact whatever the split. With stops ([`split_points_pinned`]) some vertices are pinned to given
//! parameters of the side and arc length is proportional between consecutive stops.
//!
//! **Where the smooth vertices fall** ([`vertex_places`]). Where two curves of the chain meet with one
//! tangent ([`runs_on`]) the rule of the joints (below) holds through the vertex: from one vertex that
//! is not smooth to the next, the chain is one edge whose joints are its curves' own and the vertices
//! between them. At a corner, a kink of the loop, a pinned vertex, a change of order and a closed
//! chain's start the vertex keeps its place by arc length. A pinned vertex that is smooth, and the
//! start of a closed chain that is smooth all round, so keep a jump of the speed.
//!
//! **Where the joints fall** ([`joint_places`]): inside an edge, where its speed `|dE/du|` along the
//! side is continuous. The strip's rows `T_j` are built from the edge and the rows behind them are
//! the cage's, smooth along the side: a jump of the edge's speed at a joint leaves the surface's
//! normal continuous at the edge and far from it and not in between. With `E` the edge in its own
//! parameter `s`, `d_i` the lengths of its stretches between joints and `w_i` their widths on the
//! side, the speed on stretch `i` is `|E'| d_i / w_i`, so
//!
//! ```text
//! w_(i+1) / w_i = (d_(i+1) |E'(s_i+)|) / (d_i |E'(s_i-)|),   sum of the w_i = the edge's range.
//! ```
//!
//! That has one solution, all widths positive, and a part and its scaled copy have the same. The
//! speed is of the point, not of its homogeneous form, whose factor the strip carries (`strip`, One
//! homogeneous factor). Where the edge is `C1` in `s` the ratio is `d_(i+1) / d_i`, the affine map of
//! the whole edge. The rule reads speeds only, so it holds at a corner of the edge too. At a joint
//! where a speed is 0 no widths make the speeds one, and the map stays affine there. Then the joint
//! goes on the grid's line it is one place with, by a far smaller measure than a vertex (Places
//! that are one, above): moved further, the speed would jump again.
//!
//! **Which way a side runs round a closed chain** ([`runs_with_cycle`]): a
//! closed chain has no ends to pair, its start being the side's anchor; the chain's points at
//! eighths of each edge are paired with the side's points where the split puts them, once for
//! each way round, and the way whose distances add up to less is taken, as [`runs_with_chain`]
//! pairs ends. Its check is the loops' turning ([`cycles_turn_alike`], by vector area):
//! the side's and the chain's sampled loops have vector areas `A = ½ Σ (p_i − p_0) × (p_(i+1) − p_0)`
//! whose dot product is positive when they go round the same way. Either can be fooled by a side
//! far from its loop or turned against it, in different ways, so the caller refuses where they
//! disagree.
//!
//! **Picked curves in order** ([`curve_order`]). Curves a
//! user picks one by one, in any order and either way round, are put end to end: two curves'
//! ends meet when they are within the chain's tolerance (the sketch's own joins, which a solve
//! leaves within rounding). Each end meets at most one other curve's end; the chain is walked from
//! the free end of the lowest-numbered curve that has one. A curve end that meets two others is a
//! branch, curves left over are a gap (named by the two nearest ends across it, with their
//! distance), and a chain whose ends meet, or that has no free end, is closed: each refused with
//! the curves it names ([`ChainBreak`]).
//!
//! **One picked curve's pieces as one spline** ([`join_pieces`]). A sketch curve is read as exact
//! pieces (a fit spline's Béziers, a circle's halves), each a clamped spline on its own parameter
//! range. Each piece after the first is moved onto the parameter where the one before ends (an
//! affine change of parameter: the curve does not change), its homogeneous points scaled by one
//! factor so its first weight is the last weight before (homogeneous scaling changes no point; as
//! `targets` makes its pieces' weights agree), and the two end points, which meet within the
//! tolerance, made one point, their homogeneous mean (as `targets`' `meet_at_vertices` does at a
//! chain's vertices). The pieces are then joined by `field`'s joiner with a knot of multiplicity
//! the degree at each join: one control point shared, so the curve, and a strip along it, is one
//! `C0` spline there, as a converted conic's arcs are ([`conic_nurbs`]). The kernel's
//! `BSplineCurve::create_by_joining` is not used: it joins within its own fixed tolerance
//! (`1000 √ε (1 + max|P|)`), not the chain's, shifts every later knot by an offset (rounding each
//! knot, not only an affine map with exact ends), and keeps the earlier end point without
//! checking that the two are one.
//!
//! Deviations: none (no upstream counterpart). Bounded: at most [`MAX_ARCS`] arcs; [`curve_order`]
//! compares every two curves' ends (quadratic in the curves, which a caller bounds).

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use crate::error::{Result, SolidError};
use crate::geom::tol::{ANG_TOL_RAD, ZONE_TOL_3D};
use crate::math::{det, Vec3};
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_geom::ToleranceKind;
use crate::nurbs::geom::Interval;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{gamma, CPoint, NOW, NOZ};

use super::field::ops;
use super::strip::KNOT_REACH;

const OP: &str = "nurbs::srf_attach::chain";

/// The most arcs of a quarter turn [`conic_nurbs`] makes: two whole turns. No edge turns
/// further round its conic.
pub const MAX_ARCS: usize = 8;

/// The part of a grid span within which a place on a side that may lie anywhere (a chain's vertex)
/// is put on the grid's line ([`settled`]). It bounds two things from either side: a place left off
/// the line cuts no face narrower than this part of the grid's own, and a place moved changes the
/// parameter's speed along its stretch by at most this part of a span over the stretch's length.
pub const SETTLE: f64 = 1.0 / 64.0;

/// The part of a grid span within which a joint or a knot of an edge is one place with a line
/// ([`joint_places`]).
pub const ONE_PLACE: f64 = 1e-6;

/// The distance below which the kernel's checks take two control points for one (a curve's or a
/// surface's internal pole): so much of an edge between a joint and a line, or less, is no span
/// ([`joint_places`]).
pub const ONE_POINT: f64 = ZONE_TOL_3D / 10.0;

/// [`ONE_PLACE`] where a face would be cut as thin as that: a smooth vertex beside a line where a face
/// along the side ends ([`vertex_places`]). Measured on a line and an arc beside a corner face, on
/// parts of 1 to 1000 mm: faces up to 1.8e-5 of a span wide are sheets that check but may not
/// thicken, and from 3e-5 they thicken.
pub const SLIVER_PLACE: f64 = 1e-4;

/// [`ONE_POINT`] where a face would be cut as thin as that ([`SLIVER_PLACE`]): a face 1.7e-5 mm wide
/// is no face to the body's checks, or is healed away, and from 5e-5 mm it is one.
pub const SLIVER_POINT: f64 = ZONE_TOL_3D * 10.0;

/// The relative accuracy the chain's arc lengths are integrated to ([`split_points`]): the
/// split points need only be close, since the faces are exact whatever the split.
pub const ARC_TOL: f64 = 1e-9;

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// The circle or ellipse `O + r_1 cos t X + r_2 sin t Y` on `interval` of its angle `t`
/// (radians) as an exact rational quadratic spline on the same interval: arcs of at most a
/// quarter turn, joined at knots of multiplicity 2 at their end angles (module notes). A circle
/// has `radii = [r, r]`. `X` and `Y` are used as given (a record's frame is orthonormal).
///
/// Refused: an interval that is empty, not finite or longer than [`MAX_ARCS`] quarter turns,
/// a radius that is not positive, and a point or axis that is not finite.
pub fn conic_nurbs(
    origin: Vec3,
    x: Vec3,
    y: Vec3,
    radii: [f64; 2],
    interval: [f64; 2],
) -> Result<Curve> {
    let [a, b] = interval;
    let [r1, r2] = radii;
    if !(a.is_finite() && b.is_finite() && a < b) {
        return Err(invalid("an empty or unbounded interval of a conic"));
    }
    if !(r1 > 0.0 && r2 > 0.0 && r1.is_finite() && r2.is_finite()) {
        return Err(invalid("a conic whose radius is not positive"));
    }
    if !(finite(origin) && finite(x) && finite(y)) {
        return Err(invalid("a conic whose centre or axes are not finite"));
    }
    let len = b - a;
    let quarter = std::f64::consts::FRAC_PI_2;
    let mut n = 1usize;
    while (n as f64) * quarter < len {
        if n >= MAX_ARCS {
            return Err(invalid(
                "an edge that turns more than twice round its conic",
            ));
        }
        n += 1;
    }
    // the point at angle `t` with weight `w`, homogeneous: `(w O + r_1 cos t X + r_2 sin t Y, w)`
    let at = |t: f64, w: f64| -> CPoint {
        let (s, c) = det::sin_cos(t);
        let p = origin * w + x * (r1 * c) + y * (r2 * s);
        CPoint::new(p.x, p.y, p.z, w)
    };
    let joint = |k: usize| -> f64 {
        if k == 0 {
            a
        } else if k == n {
            b
        } else {
            a + len * (k as f64 / n as f64)
        }
    };
    let mut pts = vec![at(a, 1.0)];
    let mut knots = vec![a, a, a];
    for k in 0..n {
        let (t0, t1) = (joint(k), joint(k + 1));
        let half = (t1 - t0) / 2.0;
        let w = det::cos(half);
        pts.push(at(t0 + half, w));
        pts.push(at(t1, 1.0));
        if k + 1 < n {
            knots.extend([t1, t1]);
        }
    }
    knots.extend([b, b, b]);
    Curve::new(pts, 2, knots)
}

/// The conic's angle `t` at the parameter `s` of its exact spline from [`conic_nurbs`], with
/// `dt/ds` and `d²t/ds²` (module notes): `[t, t', t'']`. At a knot, the arc before it is read
/// (they agree there in `t`). The angle is exact at the knots and kept within the arc.
///
/// Refused: a parameter outside the curve's knots, and an arc of no length.
pub fn conic_angle(c: &Curve, s: f64) -> Result<[f64; 3]> {
    let mut ends: Vec<f64> = c.knots().to_vec();
    ends.dedup();
    let arc = ends
        .windows(2)
        .find(|w| matches!(w, [lo, hi] if *lo <= s && s <= *hi));
    let Some([lo, hi]) = arc else {
        return Err(invalid("a parameter outside the conic"));
    };
    let (lo, hi) = (*lo, *hi);
    let d = hi - lo;
    if !(d > 0.0 && d.is_finite()) {
        return Err(invalid("a conic's arc of no length"));
    }
    let tau = (s - lo) / d;
    let q = det::tan(d / 4.0);
    let x = q * (2.0 * tau - 1.0);
    let g = 1.0 + x * x;
    let t = if s == lo {
        lo
    } else if s == hi {
        hi
    } else {
        (lo + d / 2.0 + 2.0 * det::atan(x)).max(lo).min(hi)
    };
    let dt = 4.0 * q / (g * d);
    let ddt = -16.0 * q * q * x / (g * g * d * d);
    Ok([t, dt, ddt])
}

/// The parameter `s` of `c` moved onto the nearest of `c`'s knots strictly inside its range when
/// the curve between the two lies within `tol` of its point at `s` (module notes): every control
/// point of that segment is within `tol` of its end at `s`. `s` itself when it is such a knot
/// already, when no knot is that near, when `s` lies outside the curve, and when `tol` is not a
/// positive finite number. Where a knot on each side is that near, the one whose segment reaches
/// less far is taken.
///
/// Refused: the segment's extraction's own refusals.
pub fn onto_knot(c: &Curve, s: f64, tol: f64) -> Result<f64> {
    let (lo, hi) = c.param_bounds();
    if !((lo..=hi).contains(&s) && tol.is_finite() && tol > 0.0) {
        return Ok(s);
    }
    let inner = || c.knots().iter().copied().filter(move |&k| lo < k && k < hi);
    if inner().any(|k| k == s) {
        return Ok(s);
    }
    let below = inner().filter(|&k| k < s).reduce(f64::max);
    let above = inner().filter(|&k| k > s).reduce(f64::min);
    let mut best: Option<(f64, f64)> = None;
    for k in [below, above].into_iter().flatten() {
        let reach = segment_reach(c, s, k)?;
        let nearer = |r: &f64| *r <= tol && best.is_none_or(|(b, _)| *r < b);
        if let Some(r) = reach.filter(nearer) {
            best = Some((r, k));
        }
    }
    Ok(best.map_or(s, |(_, k)| k))
}

/// How far the segment of `c` between `s` and `k` reaches from its point at `s`: the largest distance
/// of its control points from it, which bounds the curve's by the convex hull. `None` where a control
/// point has no place.
///
/// Refused: the segment's extraction's own refusals.
fn segment_reach(c: &Curve, s: f64, k: f64) -> Result<Option<f64>> {
    let at_start = k > s;
    let segment = if at_start {
        c.extract_seg(s, k)?
    } else {
        c.extract_seg(k, s)?
    };
    let pts = segment.cpts();
    let end = if at_start { pts.first() } else { pts.last() };
    let Some(o) = end.copied().and_then(euclidean) else {
        return Ok(None);
    };
    let mut reach = Some(0.0f64);
    for &p in pts {
        reach = match (reach, euclidean(p)) {
            (Some(r), Some(q)) => Some(r.max((q - o).length())),
            _ => None,
        };
    }
    Ok(reach)
}

/// The interval `range` of `c` with each end moved onto the knot of `c` it is one point with
/// within `tol` ([`onto_knot`]). An end past the curve's own by the rounding that brought it there
/// ([`KNOT_REACH`]: an edge's end read through its pcurve) is the curve's end. Both ends stay as they
/// are where moving them would leave nothing between them: a curve as short as the tolerance.
///
/// Refused: [`onto_knot`]'s refusals.
pub fn settled_range(c: &Curve, [a, b]: [f64; 2], tol: f64) -> Result<[f64; 2]> {
    let (lo, hi) = c.param_bounds();
    let reach = KNOT_REACH * (lo.abs() + hi.abs());
    let inside = |s: f64| {
        if s < lo && lo - s <= reach {
            lo
        } else if s > hi && s - hi <= reach {
            hi
        } else {
            s
        }
    };
    let [a, b] = [inside(a), inside(b)];
    let (x, y) = (onto_knot(c, a, tol)?, onto_knot(c, b, tol)?);
    Ok(if x < y { [x, y] } else { [a, b] })
}

/// The places `places` on a side (increasing), each on the line of `lines` (increasing) it is
/// taken as: the first and the last are the side's ends and stay; an inner place goes on the
/// nearest line strictly between the ends that lies within [`SETTLE`] of the shorter of the
/// line's two spans of it. Each line takes one place, the nearest (the lower on a tie), so distinct
/// places stay distinct and in order: a place between another and the line it goes to would be the
/// nearer one. Two places that near one line end no closer than half their distance.
#[must_use]
pub fn settled(places: &[f64], lines: &[f64]) -> Vec<f64> {
    let mut out = places.to_vec();
    for (k, line, _) in beside(places, lines) {
        if let Some(slot) = out.get_mut(k) {
            *slot = line;
        }
    }
    out
}

/// The inner places that lie beside a line ([`settled`]): each by its index, with the line and the
/// shorter of the line's two spans.
fn beside(places: &[f64], lines: &[f64]) -> Vec<(usize, f64, f64)> {
    let mut out = Vec::new();
    let (Some(&lo), Some(&hi)) = (places.first(), places.last()) else {
        return out;
    };
    let last = places.len().saturating_sub(1);
    for w in lines.windows(3) {
        let [before, line, after] = w else { continue };
        if !(lo < *line && *line < hi) {
            continue;
        }
        let span = (line - before).min(after - line);
        let near = places
            .iter()
            .enumerate()
            .filter(|&(k, x)| k > 0 && k < last && (x - line).abs() <= SETTLE * span)
            .min_by(|(_, a), (_, b)| (*a - line).abs().total_cmp(&(*b - line).abs()));
        if let Some((k, _)) = near {
            out.push((k, *line, span));
        }
    }
    out
}

/// A control point's place: its coordinates over its weight (a polynomial curve's points carry
/// no weight, a 2D curve's no `z`); `None` for a weight that is not positive or a place that is
/// not finite.
fn euclidean(p: CPoint) -> Option<Vec3> {
    let w = if p.w == NOW { 1.0 } else { p.w };
    if !(w > 0.0 && w.is_finite()) {
        return None;
    }
    let z = if p.z == NOZ { 0.0 } else { p.z };
    let v = Vec3::new(p.x / w, p.y / w, z / w);
    finite(v).then_some(v)
}

/// Whether a side runs along a chain: its start `side[0]` paired with the chain's start
/// `chain[0]` and its end with the chain's end, when those distances add up to no more than the
/// crossed pairing's.
#[must_use]
pub fn runs_with_chain(side: [Vec3; 2], chain: [Vec3; 2]) -> bool {
    let [p0, p1] = side;
    let [c0, c1] = chain;
    let d = |a: Vec3, b: Vec3| (a - b).length();
    d(p0, c0) + d(p1, c1) <= d(p0, c1) + d(p1, c0)
}

/// Where the inner knots `at` of the curve `c` meet the side, the curve's stretch `[from, to]` on the
/// side's `range` (module notes, Where the joints fall): each with whether the affine map between
/// curve and side changes there. `at` runs from `from` to `to`, up or down the curve's parameter as
/// the side does. A place that is one with a line of `lines` is that line.
///
/// Refused: a range or a stretch that is empty or not finite, and a curve that cannot be evaluated
/// or measured.
pub fn joint_places(
    c: &Curve,
    at: &[f64],
    [from, to]: [f64; 2],
    [lo, hi]: [f64; 2],
    lines: &[f64],
) -> Result<Vec<(f64, bool)>> {
    if !(lo < hi && (hi - lo).is_finite() && from != to && (to - from).is_finite()) {
        return Err(invalid("an empty or unbounded stretch of a side"));
    }
    let mut knots = vec![from];
    knots.extend(at);
    knots.push(to);
    // the curve's places by one affine map between every two of `turns`
    let through = |turns: &[(f64, f64)]| -> Vec<f64> {
        let mut out = vec![lo];
        for &s in at {
            let after = turns.partition_point(|&(x, _)| (x < s) == (from < to) && x != s);
            let end = |i: usize| turns.get(i).copied().unwrap_or((to, hi));
            let (s0, u0) = after.checked_sub(1).map_or((from, lo), end);
            let (s1, u1) = end(after);
            out.push(if s == s1 {
                u1
            } else {
                (u0 + (s - s0) / (s1 - s0) * (u1 - u0)).max(u0).min(u1)
            });
        }
        out.push(hi);
        out
    };
    let turns = speed_turns(c, at, [from, to], [lo, hi])?;
    let mut places = through(&turns);
    let mapped = places.clone();
    for (k, line, span) in beside(&mapped, lines) {
        if one_place(c, &knots, &mapped, k, line, span)? {
            if let Some(slot) = places.get_mut(k) {
                *slot = line;
            }
        }
    }
    let rounding = KNOT_REACH * (lo.abs() + hi.abs());
    let changes = |s: f64| turns.iter().any(|&(x, _)| x == s);
    Ok(at
        .iter()
        .zip(places.into_iter().zip(mapped).skip(1))
        .map(|(&s, (u, was))| (u, changes(s) || (u - was).abs() > rounding))
        .collect())
}

/// Whether the place `k` of `places`, those of `knots` on a side, is one with the line `line` beside
/// it, whose shorter span is `span` (module notes, Where the joints fall): within [`ONE_PLACE`] of
/// that span, or with no more of the curve between the two than the kernel takes for one point.
fn one_place(
    c: &Curve,
    knots: &[f64],
    places: &[f64],
    k: usize,
    line: f64,
    span: f64,
) -> Result<bool> {
    let next = if places.get(k).is_some_and(|&u| line < u) {
        k.checked_sub(1)
    } else {
        k.checked_add(1)
    };
    let (Some(&u), Some(&s)) = (places.get(k), knots.get(k)) else {
        return Ok(false);
    };
    if (line - u).abs() <= ONE_PLACE * span {
        return Ok(true);
    }
    let Some((&v, &t)) = next.and_then(|n| places.get(n).zip(knots.get(n))) else {
        return Ok(false);
    };
    // a place next to it nearer than the line: the line lies past that one
    if !((v - u).abs() > (line - u).abs()) {
        return Ok(false);
    }
    let on_line = s + (line - u) / (v - u) * (t - s);
    if on_line == s {
        return Ok(true);
    }
    Ok(segment_reach(c, s, on_line)?.is_some_and(|r| r <= ONE_POINT))
}

/// The knots of `at` where the speed of `c` jumps, each with the place on `[lo, hi]` that makes it
/// continuous (module notes, Where the joints fall). None where the speeds lie so far apart that
/// two of those places would be one number: the map then stays affine, as at a speed of 0.
fn speed_turns(
    c: &Curve,
    at: &[f64],
    [from, to]: [f64; 2],
    [lo, hi]: [f64; 2],
) -> Result<Vec<(f64, f64)>> {
    let w = widths(c, at, [from, to])?;
    let turns: Vec<(f64, f64)> = w
        .jumps
        .into_iter()
        .map(|(s, run)| (s, lo + (hi - lo) * (run / w.whole)))
        .collect();
    let places: Vec<f64> = turns.iter().map(|t| t.1).collect();
    Ok(if in_order(lo, &places, hi) {
        turns
    } else {
        Vec::new()
    })
}

/// Whether `lo`, `places` and `hi` increase, no two of them one number.
fn in_order(lo: f64, places: &[f64], hi: f64) -> bool {
    let mut before = lo;
    places
        .iter()
        .chain([&hi])
        .all(|&u| u > std::mem::replace(&mut before, u))
}

/// How wide the parts of a curve's stretch lie on a side where its speed along the side is continuous
/// at each of its knots, as wide as the curve's own parameter up to the first.
struct Widths {
    /// The knots where the speed jumps, each with the width before it.
    jumps: Vec<(f64, f64)>,
    /// The width of the whole stretch.
    whole: f64,
    /// The width of the last part over the curve's own.
    rate: f64,
}

/// The [`Widths`] of `c` from `from` to `to` through the inner knots `at`, which run the same way.
fn widths(c: &Curve, at: &[f64], [from, to]: [f64; 2]) -> Result<Widths> {
    let mut jumps: Vec<(f64, f64)> = Vec::new();
    let (mut start, mut rate, mut run) = (from, 1.0, 0.0);
    for &s in at {
        let jump = speed_jump(c, s, from < to)?;
        if jump != 1.0 {
            run += (s - start).abs() * rate;
            jumps.push((s, run));
            start = s;
            rate *= jump;
        }
    }
    Ok(Widths {
        jumps,
        whole: run + (to - start).abs() * rate,
        rate,
    })
}

/// How many times as fast `c` leaves its knot `s` as it reaches it, along its parameter or
/// (`forward` false) against it: exactly 1 at a smooth knot and where the two speeds are one to
/// their rounding, and where one of them is 0 or not finite, as no change of parameter joins those.
///
/// A speed is `p |P_1 - P_0| / h` of the two control points at the knot (for a rational curve
/// times their weights over the joint's), `h` the span there. So it is known to `γ_n` times
/// `p (|P_0| + |P_1|) / h`, plus its own size times `|s| / h` for the span's rounding.
fn speed_jump(c: &Curve, s: f64, forward: bool) -> Result<f64> {
    let (p, knots) = (c.degree(), c.knots());
    let below = knots.iter().take_while(|&&k| k < s).count();
    let copies = knots.iter().filter(|&&k| k == s).count();
    if copies < p {
        return Ok(1.0);
    }
    let speed = |side: Side| -> Result<f64> {
        let d = c.derivs(s, side, 1)?;
        Ok(d.get(1).map_or(0.0, |v| v.length()))
    };
    let (before, after) = (speed(Side::Right)?, speed(Side::Left)?);
    if !(before > 0.0 && after > 0.0 && (after / before).is_normal()) {
        return Ok(1.0);
    }
    let (Some(k0), Some(k1)) = (
        below.checked_sub(1).and_then(|i| knots.get(i)),
        knots.get(below + copies),
    ) else {
        return Ok(1.0);
    };
    // the control points at the knot: its own, `below - 1`, and the ones beside it
    let near = c.cpts().iter().skip(below.saturating_sub(2)).take(4);
    let (mut reach, mut most, mut least) = (0.0f64, 0.0f64, f64::INFINITY);
    for &q in near {
        let w = if q.w == NOW { 1.0 } else { q.w };
        let at = euclidean(q).ok_or_else(|| invalid("a curve whose weights are not positive"))?;
        reach = reach.max(at.length());
        (most, least) = (most.max(w), least.min(w));
    }
    let size = 2.0 * p as f64 * reach * most / least;
    let known = |v: f64, h: f64| (size + v * s.abs()) / h;
    let bound = gamma(ops(p, 0, 1)) * (known(before, s - k0) + known(after, k1 - s));
    if (after - before).abs() <= bound {
        return Ok(1.0);
    }
    Ok(if forward {
        after / before
    } else {
        before / after
    })
}

/// The side's parameters at the chain's vertices, its ends included (`curves.len() + 1`
/// values, from exactly `range[0]` to exactly `range[1]`): each curve, on its own parameter
/// range, gets a share of `range` proportional to its arc length (integrated to [`ARC_TOL`]).
///
/// Refused: no curve, a range that is empty or not finite, a total length that is not positive
/// and finite; the arc length's own refusals.
pub fn split_points(curves: &[&Curve], range: [f64; 2]) -> Result<Vec<f64>> {
    let [lo, hi] = range;
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return Err(invalid("an empty or unbounded range for a side"));
    }
    if curves.is_empty() {
        return Err(invalid("a chain with no curve"));
    }
    let mut lengths = Vec::new();
    for c in curves {
        let (a, b) = c.param_bounds();
        lengths.push(c.arc_length(a, b, ARC_TOL, ToleranceKind::Relative)?);
    }
    let total: f64 = lengths.iter().sum();
    if !(total > 0.0 && total.is_finite()) {
        return Err(invalid("a chain of no length"));
    }
    let count = lengths.len();
    let mut out = vec![lo];
    let mut run = 0.0;
    for (i, l) in lengths.iter().enumerate() {
        run += l;
        out.push(if i + 1 == count {
            hi
        } else {
            lo + (hi - lo) * (run / total)
        });
    }
    Ok(out)
}

/// [`split_points`] with stops: `pins` are `(k, u)`, the chain's vertex `k` (0 its start, the
/// curves' count its end) pinned to the side's parameter `u`, and each curve between two
/// consecutive stops (the side's ends among them) gets a share of their interval proportional to
/// its arc length. With no pin it is [`split_points`]. A pin at a vertex of the side's ends must be
/// at that end's parameter.
///
/// Refused: [`split_points`]' refusals; a pin past the chain's vertices, pins not increasing in
/// both the vertex and the parameter, a pin outside the range or at an end vertex other than its
/// end, and a stretch between stops of no length.
pub fn split_points_pinned(
    curves: &[&Curve],
    range: [f64; 2],
    pins: &[(usize, f64)],
) -> Result<Vec<f64>> {
    if pins.is_empty() {
        return split_points(curves, range);
    }
    let [lo, hi] = range;
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return Err(invalid("an empty or unbounded range for a side"));
    }
    if curves.is_empty() {
        return Err(invalid("a chain with no curve"));
    }
    let count = curves.len();
    let mut lengths = Vec::new();
    for c in curves {
        let (a, b) = c.param_bounds();
        lengths.push(c.arc_length(a, b, ARC_TOL, ToleranceKind::Relative)?);
    }
    let mut stops: Vec<(usize, f64)> = vec![(0, lo)];
    for &(k, u) in pins {
        if k > count {
            return Err(invalid("a stop at a vertex past the chain"));
        }
        if (k == 0 && u != lo) || (k == count && u != hi) {
            return Err(invalid(
                "a stop at an end of the chain away from the side's end",
            ));
        }
        if k == 0 || k == count {
            continue;
        }
        if !(lo < u && u < hi) {
            return Err(invalid("a stop outside the side's range"));
        }
        stops.push((k, u));
    }
    stops.push((count, hi));
    if stops
        .windows(2)
        .any(|w| matches!(w, [(ka, ua), (kb, ub)] if !(ka < kb && ua < ub)))
    {
        return Err(invalid("stops out of order along the chain"));
    }
    let mut out = vec![lo];
    for w in stops.windows(2) {
        let [(ka, ua), (kb, ub)] = w else {
            continue;
        };
        let (ka, kb, ua, ub) = (*ka, *kb, *ua, *ub);
        let stretch = lengths.get(ka..kb).unwrap_or_default();
        let total: f64 = stretch.iter().sum();
        if !(total > 0.0 && total.is_finite()) {
            return Err(invalid("a stretch of the chain between stops of no length"));
        }
        let mut run = 0.0;
        for (i, l) in stretch.iter().enumerate() {
            run += l;
            out.push(if ka + i + 1 == kb {
                ub
            } else {
                ua + (ub - ua) * (run / total)
            });
        }
    }
    Ok(out)
}

/// One curve of a chain as a side runs along it ([`vertex_places`]).
#[derive(Clone, Copy, Debug)]
pub struct Along<'a> {
    /// The curve.
    pub curve: &'a Curve,
    /// Its parameters where the side's stretch along it starts and ends.
    pub ends: [f64; 2],
}

impl Along<'_> {
    /// The curve's derivative at the stretch's start or (`end`) its end, along the side.
    fn leaves(&self, end: bool) -> Result<Vec3> {
        let [from, to] = self.ends;
        let forward = from < to;
        // from inside the stretch
        let side = if end == forward {
            Side::Right
        } else {
            Side::Left
        };
        let d = self.curve.derivs(if end { to } else { from }, side, 1)?;
        let v = d.get(1).copied().unwrap_or(Vec3::ZERO);
        Ok(if forward { v } else { -v })
    }

    /// The curve's inner knots on the stretch, each once, the way the side runs.
    fn knots(&self) -> Vec<f64> {
        let [from, to] = self.ends;
        let mut at: Vec<f64> = self
            .curve
            .knots()
            .iter()
            .copied()
            .filter(|&s| from.min(to) < s && s < from.max(to))
            .collect();
        at.dedup();
        if from > to {
            at.reverse();
        }
        at
    }
}

/// Whether a chain runs on smoothly from `a` into `b`: their tangents at the vertex are one direction
/// within the kernel's angle floor ([`ANG_TOL_RAD`]), as `targets` tells a smooth vertex. Not where one
/// of them stands still.
///
/// Refused: a curve that cannot be evaluated.
pub fn runs_on(a: &Along<'_>, b: &Along<'_>) -> Result<bool> {
    let (x, y) = (a.leaves(true)?, b.leaves(false)?);
    if !((x.length() / y.length()).is_normal()) {
        return Ok(false);
    }
    let angle = det::atan2(x.cross(y).length(), x.dot(y));
    Ok(angle <= ANG_TOL_RAD)
}

/// Where the vertices of `chain` meet the side (module notes, Where the vertices fall): `placed` their
/// places by arc length ([`split_points_pinned`]), `smooth` whether each is one the chain runs on
/// through ([`runs_on`]) and that may move, `lines` the lines of the side's grid and `ends` the ones
/// among them where a face along the side ends, all increasing. Between two vertices that are not
/// smooth the smooth ones lie where the speed is continuous; then each vertex goes on the line it is one
/// place with.
///
/// Refused: lists that do not fit one another, and a curve that cannot be evaluated or measured.
pub fn vertex_places(
    placed: &[f64],
    chain: &[Along<'_>],
    smooth: &[bool],
    (lines, ends): (&[f64], &[f64]),
) -> Result<Vec<f64>> {
    let n = chain.len();
    if n == 0 || placed.len() != n + 1 || smooth.len() != n + 1 {
        return Err(invalid("a chain whose vertices are not its curves' ends"));
    }
    let mut out = placed.to_vec();
    // per curve, the side's width over the curve's own at its start and its end
    let mut rates: Vec<[f64; 2]> = vec![[f64::NAN; 2]; n];
    let mut first = 0;
    for last in 1..=n {
        if last < n && smooth.get(last) == Some(&true) {
            continue;
        }
        if last - first > 1 {
            run_through(&mut out, &mut rates, chain, [first, last])?;
        }
        first = last;
    }
    let own = out.clone();
    let settled = settled(&own, lines);
    let near = beside(&own, lines);
    let mut before = f64::NEG_INFINITY;
    for k in 0..=n {
        let (Some(&u), Some(&on)) = (own.get(k), settled.get(k)) else {
            continue;
        };
        let line = near.iter().find(|x| x.0 == k);
        let place = match (smooth.get(k), line) {
            (Some(true), Some(&(_, line, span))) => {
                let (part, reach) = if ends.contains(&line) {
                    (SLIVER_PLACE, SLIVER_POINT)
                } else {
                    (ONE_PLACE, ONE_POINT)
                };
                if vertex_on(chain, &rates, k, [u, line], (part * span, reach))? {
                    line
                } else {
                    u
                }
            }
            _ => on,
        };
        // a vertex past another that keeps its place beside the same line keeps its own
        let next = own.get(k + 1).copied().unwrap_or(f64::INFINITY);
        let place = if before < place && place < next {
            place
        } else {
            u
        };
        if let Some(slot) = out.get_mut(k) {
            *slot = place;
        }
        before = place;
    }
    Ok(out)
}

/// The inner vertices of `chain` between `first` and `last` placed where its speed along the side is
/// continuous, and those curves' `rates` with them ([`vertex_places`]). They keep their places where
/// two of them would be one number.
fn run_through(
    out: &mut [f64],
    rates: &mut [[f64; 2]],
    chain: &[Along<'_>],
    [first, last]: [usize; 2],
) -> Result<()> {
    let (Some(&lo), Some(&hi)) = (out.get(first), out.get(last)) else {
        return Ok(());
    };
    // each curve's width, its first part as wide as `rate` times its own parameter
    let mut runs = Vec::new();
    let (mut run, mut rate, mut left) = (0.0, 1.0, None);
    for a in chain.iter().take(last).skip(first) {
        if let Some(speed) = left {
            rate *= a.leaves(false)?.length() / speed;
        }
        let w = widths(a.curve, &a.knots(), a.ends)?;
        run += rate * w.whole;
        runs.push((run, [rate, rate * w.rate]));
        rate *= w.rate;
        left = Some(a.leaves(true)?.length());
    }
    let scale = (hi - lo) / run;
    let places: Vec<f64> = runs
        .iter()
        .take(runs.len().saturating_sub(1))
        .map(|(run, _)| lo + scale * run)
        .collect();
    if !in_order(lo, &places, hi) {
        return Ok(());
    }
    for (slot, u) in out.iter_mut().skip(first + 1).zip(places) {
        *slot = u;
    }
    for (slot, (_, r)) in rates.iter_mut().skip(first).zip(runs) {
        *slot = r.map(|x| x * scale);
    }
    Ok(())
}

/// Whether the smooth vertex `k` at `u` is one with the line `line` beside it: no further from it than
/// `width` on the side, or with no more of the chain between them than `reach`.
fn vertex_on(
    chain: &[Along<'_>],
    rates: &[[f64; 2]],
    k: usize,
    [u, line]: [f64; 2],
    (width, reach): (f64, f64),
) -> Result<bool> {
    if (u - line).abs() <= width {
        return Ok(true);
    }
    let i = if line < u { k.checked_sub(1) } else { Some(k) };
    let Some((a, r)) = i.and_then(|i| chain.get(i).zip(rates.get(i))) else {
        return Ok(false);
    };
    let ([from, to], [first, last]) = (a.ends, r);
    let (s, rate) = if line < u { (to, last) } else { (from, first) };
    let on_line = s + (line - u) / rate * (to - from).signum();
    if !(from.min(to) <= on_line && on_line <= from.max(to)) {
        return Ok(false);
    }
    Ok(on_line == s || segment_reach(a.curve, s, on_line)?.is_some_and(|r| r <= reach))
}

/// Whether a side runs round a closed chain its own way (module notes): `side_forward[i]` is the
/// side's point where the chain's point `chain_forward[i]` falls when the side runs with the chain,
/// and `side_backward`, `chain_backward` the same when it runs against it. True when the forward
/// distances add up to no more than the backward ones.
#[must_use]
pub fn runs_with_cycle(
    side_forward: &[Vec3],
    chain_forward: &[Vec3],
    side_backward: &[Vec3],
    chain_backward: &[Vec3],
) -> bool {
    let sum =
        |a: &[Vec3], b: &[Vec3]| -> f64 { a.iter().zip(b).map(|(p, q)| (*p - *q).length()).sum() };
    sum(side_forward, chain_forward) <= sum(side_backward, chain_backward)
}

/// Whether two sampled closed loops go round the same way (module notes): the dot product of their
/// polygons' vector areas, `Some(true)` positive, `Some(false)` negative, `None` when it is 0 or
/// not finite (a loop with no area, such as a figure of eight, says nothing).
#[must_use]
pub fn cycles_turn_alike(side: &[Vec3], chain: &[Vec3]) -> Option<bool> {
    let area = |p: &[Vec3]| -> Vec3 {
        let Some(&o) = p.first() else {
            return Vec3::ZERO;
        };
        let mut sum = Vec3::ZERO;
        for w in p.windows(2) {
            if let [a, b] = w {
                sum += (*a - o).cross(*b - o);
            }
        }
        sum * 0.5
    };
    let d = area(side).dot(area(chain));
    if !d.is_finite() || d == 0.0 {
        None
    } else {
        Some(d > 0.0)
    }
}

/// Why picked curves do not make one open chain ([`curve_order`]). Curves are named by their
/// places in the list given.
#[derive(Clone, Debug, PartialEq)]
pub enum ChainBreak {
    /// No curve, a curve's end that is not finite, or a tolerance that is not a finite number
    /// `≥ 0`.
    Unreadable,
    /// The curves do not all run end to end: the chain from the first free end stops, and the
    /// nearest two ends across the break are those of `curves`, `distance` apart.
    Gap {
        /// A curve of the chain walked, and the nearest curve left over.
        curves: [usize; 2],
        /// The distance between their nearest ends.
        distance: f64,
    },
    /// Three or more curves' ends meet at one point: those curves, the first being the one whose
    /// end meets the others.
    Branch {
        /// The curves that meet there.
        curves: Vec<usize>,
    },
    /// The chain's two ends meet, or it has no free end: it closes on itself.
    Closed,
}

/// The picked curves, each by its ends `[start, end]`, put end to end (module notes): each curve's
/// place in `ends` and whether the chain runs along its own direction, from the chain's start, the
/// free end of the lowest-numbered curve that has one. Two ends meet within `tol`.
///
/// Refused, naming the curves ([`ChainBreak`]): no curve, an end not finite, a tolerance that is
/// not a finite number `≥ 0`, a branch, a gap and a closed chain.
pub fn curve_order(
    ends: &[[Vec3; 2]],
    tol: f64,
) -> std::result::Result<Vec<(usize, bool)>, ChainBreak> {
    if ends.is_empty()
        || !(tol.is_finite() && tol >= 0.0)
        || ends.iter().flatten().any(|&p| !finite(p))
    {
        return Err(ChainBreak::Unreadable);
    }
    let n = ends.len();
    let at = |c: usize, e: usize| ends.get(c).and_then(|x| x.get(e)).copied();
    let d = |a: Vec3, b: Vec3| (a - b).length();
    // each end's partner: the other curves' ends within `tol`
    let mut partner = vec![[None::<(usize, usize)>, None]; n];
    for (c, slot) in partner.iter_mut().enumerate() {
        for (e, mine) in slot.iter_mut().enumerate() {
            let Some(p) = at(c, e) else {
                return Err(ChainBreak::Unreadable);
            };
            let mut meets = Vec::new();
            for (o, other) in ends.iter().enumerate() {
                if o == c {
                    continue;
                }
                for (f, &q) in other.iter().enumerate() {
                    if d(p, q) <= tol {
                        meets.push((o, f));
                    }
                }
            }
            match meets.as_slice() {
                [] => {}
                [one] => *mine = Some(*one),
                more => {
                    let mut curves = vec![c];
                    curves.extend(more.iter().map(|&(o, _)| o));
                    return Err(ChainBreak::Branch { curves });
                }
            }
        }
    }
    // the walk from the first free end
    let Some((first, from)) = partner
        .iter()
        .enumerate()
        .find_map(|(c, p)| p.iter().position(Option::is_none).map(|e| (c, e)))
    else {
        return Err(ChainBreak::Closed);
    };
    let mut order = Vec::new();
    let mut seen = vec![false; n];
    let (mut c, mut e) = (first, from);
    loop {
        let Some(s) = seen.get_mut(c) else {
            return Err(ChainBreak::Unreadable);
        };
        if *s {
            return Err(ChainBreak::Closed);
        }
        *s = true;
        order.push((c, e == 0));
        let out = usize::from(e == 0);
        let Some((o, f)) = partner.get(c).and_then(|p| p.get(out)).copied().flatten() else {
            break;
        };
        c = o;
        e = f;
    }
    if order.len() < n {
        // the nearest two ends across the break
        let mut best: Option<([usize; 2], f64)> = None;
        for &(a, _) in &order {
            for (b, other) in ends.iter().enumerate() {
                if seen.get(b).copied().unwrap_or(true) {
                    continue;
                }
                for p in ends.get(a).into_iter().flatten() {
                    for &q in other {
                        let x = d(*p, q);
                        if best.is_none_or(|(_, y)| x < y) {
                            best = Some(([a, b], x));
                        }
                    }
                }
            }
        }
        let Some((curves, distance)) = best else {
            return Err(ChainBreak::Unreadable);
        };
        return Err(ChainBreak::Gap { curves, distance });
    }
    // a lone curve, or a chain, whose two ends meet
    let (Some(&(c0, f0)), Some(&(c1, f1))) = (order.first(), order.last()) else {
        return Err(ChainBreak::Unreadable);
    };
    let start = at(c0, usize::from(!f0));
    let end = at(c1, usize::from(f1));
    if let (Some(p), Some(q)) = (start, end) {
        if d(p, q) <= tol {
            return Err(ChainBreak::Closed);
        }
    }
    Ok(order)
}

/// Whether `c`'s knots are clamped: its first `p + 1` knots one value, and its last `p + 1`.
fn clamped(c: &Curve) -> bool {
    let (u, p) = (c.knots(), c.degree());
    let (Some(&a), Some(&b)) = (u.first(), u.last()) else {
        return false;
    };
    u.iter().take(p + 1).all(|&x| x == a) && u.iter().rev().take(p + 1).all(|&x| x == b)
}

/// `c` as a clamped spline on its domain: itself when clamped, else its segment from knot `p` to
/// knot `m − p` (knot insertion, exact).
fn as_clamped(c: Curve) -> Result<Curve> {
    if clamped(&c) {
        return Ok(c);
    }
    let (u, p) = (c.knots(), c.degree());
    let lo = u.get(p).copied();
    let hi = u.len().checked_sub(p + 1).and_then(|i| u.get(i)).copied();
    let (Some(lo), Some(hi)) = (lo, hi) else {
        return Err(invalid("a curve with fewer knots than its degree needs"));
    };
    c.extract_seg(lo, hi)
}

/// A homogeneous point's place.
fn place(p: CPoint) -> Vec3 {
    Vec3::new(p.x / p.w, p.y / p.w, p.z / p.w)
}

/// One picked curve's pieces (in order along it, each running on from where the one before ends,
/// each with positive weights) as one exact spline (module notes): each moved onto the parameter
/// where the one before ends, scaled so its first weight is the last before, its first point and
/// the last before made their homogeneous mean, and joined with a knot of multiplicity the degree
/// at each join. One piece is given back as it is (clamped first, if it is not).
///
/// Refused: no piece, a tolerance that is not a finite number `≥ 0`, a piece of no length or not
/// finite, an end weight that is not positive, and two pieces whose ends are further apart than
/// `tol`.
pub fn join_pieces(pieces: Vec<Curve>, tol: f64) -> Result<Curve> {
    if !(tol.is_finite() && tol >= 0.0) {
        return Err(invalid(
            "a join tolerance that is not a finite number of at least 0",
        ));
    }
    let mut list: Vec<Curve> = Vec::new();
    for piece in pieces {
        let mut p = as_clamped(piece)?;
        let (a, b) = p.param_bounds();
        if !(a.is_finite() && b.is_finite() && a < b) {
            return Err(invalid("a piece of a curve of no length"));
        }
        if let Some(before) = list.last_mut() {
            let (_, c) = before.param_bounds();
            if a != c {
                let to = c + (b - a);
                if !(to.is_finite() && to > c) {
                    return Err(invalid("a piece of a curve that cannot follow on"));
                }
                p.reparam_to_interval(Interval::new(c, to))?;
            }
            let (Some(&last), Some(&first)) = (before.cpts().last(), p.cpts().first()) else {
                return Err(invalid("a piece of a curve with no points"));
            };
            if !(last.w > 0.0 && first.w > 0.0) {
                return Err(invalid(
                    "a piece of a curve whose end weight is not positive",
                ));
            }
            if first.w != last.w {
                let k = last.w / first.w;
                for q in p.cpts_mut() {
                    *q = CPoint::new(q.x * k, q.y * k, q.z * k, q.w * k);
                }
            }
            let first = p.cpts().first().copied().unwrap_or(first);
            let gap = (place(last) - place(first)).length();
            if !(gap <= tol) {
                return Err(invalid("pieces of one curve that do not meet end to end"));
            }
            let mean = CPoint::new(
                (last.x + first.x) * 0.5,
                (last.y + first.y) * 0.5,
                (last.z + first.z) * 0.5,
                (last.w + first.w) * 0.5,
            );
            if let Some(q) = before.cpts_mut().last_mut() {
                *q = mean;
            }
            if let Some(q) = p.cpts_mut().first_mut() {
                *q = mean;
            }
        }
        list.push(p);
    }
    match list.len() {
        0 => Err(invalid("a curve of no pieces")),
        1 => list.pop().ok_or_else(|| invalid("a curve of no pieces")),
        _ => super::field::join(list, false),
    }
}

#[cfg(test)]
mod tests;
