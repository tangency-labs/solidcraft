//! Seam edges for faces that wind around a periodic surface without one. STEP lets a face on a
//! cylinder, cone or sphere be bounded by loops that go once around the axis (a band between
//! two circles, a cap bounded by one circle, a cone bounded by its base and a vertex loop at its
//! apex); schema 4 keeps every loop closed in the surface's (u, v), so such a face gets a seam:
//! a ruling line on a cylinder or cone, a meridian arc on a sphere, from a vertex of one loop to
//! the other loop (split there when it has no vertex at that angle) or to the pole the face
//! covers; on a surface of revolution, its profile turned to a quarter line (a multiple of a
//! quarter turn from the profile), where the revolution's form starts, the loops split there.
//! The loops merge into one: the first, the seam out, the second (or nothing at a pole), the seam
//! back. On a cylinder or cone whose other loops reach every angle, the seam runs along one ruling
//! through the loops it crosses, a seam edge for each stretch inside the face, and those loops
//! merge into the one as well ([`Assembly::seam_through_loops`]). A face on a B-spline surface that closes on itself around u (its first and
//! last control columns the same) gets a seam the same way, along the surface's own boundary
//! column (u at the start of its knots), the loops split there where they have no vertex on it;
//! the period is the width of its knots. Where a loop, a hole's too, only touches that column, the
//! surface is started on another one first ([`Assembly::started_clear_of_touches`]). One closed around v only
//! gets it along its boundary row (v at the start of its knots). A torus face winding around its axis (a band between two
//! circles about it, a half torus bounded by its rims) gets a seam round the tube at a vertex's
//! angle, on the face's side of the tube; one winding round its tube (an elbow's wall) a circle
//! about the axis. A spline closed both ways is refused for now.
//! Two loops alone on a surface closed in the direction they wind in only, written winding the
//! same way, bound the band between them: one is turned round ([`Assembly::band_rims`]).
//!
//! A face bounded by a slit alone (a loop out along edges and straight back, of no (u, v) area)
//! on a closed surface is all of that surface less a cut of none: its slit is made its seams
//! ([`Assembly::complete_slits`]), so the loop bounds the surface's whole (u, v) domain. A slit
//! beside other loops that runs from pole to pole along a meridian is the surface's seam too: it
//! is the face's outer bound, and the other loops are holes. Any other slit that is only one bound
//! of a face encloses nothing of it, and is left out of the face ([`Assembly::drop_inner_slits`]).
//! Before that, on a sphere, it says which side of its loops the face is, since the slit lies on
//! the face ([`Assembly::complete_sphere_round_slit`]).
//!
//! A sphere face bounded by a vertex loop at a pole and by loops that each enclose a patch (a
//! ball with holes that all miss its seam, as OpenCASCADE writes it) has no loop round its axis:
//! it gets the sphere's own seam, the meridian from pole to pole out and back, as its outer
//! bound, clear of its loops, which are its holes ([`Assembly::complete_outsides`]).
//!
//! A face on a sphere, a torus or a revolution closed at both poles that is bounded by such loops
//! alone (its file writes no seam) says which side of them it is only by the way they run, and a
//! file may have that wrong. It is completed where the way they run is proved right: by a face
//! beside it whose own loops are ([`Assembly::patch_beside`]), or on a sphere by the loops
//! themselves, each having the others on its left ([`Assembly::complete_sphere_outside`]).

use crate::vec::Vec3Geom as _;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::geom::{BSplineCurve, Curve, CurveForm, KnotSpec, Logical};
use crate::kernel::{CurveEval, Starts, SurfaceEval};
use crate::topology::swept::spline_circle;
use solidcore::blend::fillet_section::interval::Ivl;
use solidcore::nurbs::math::gamma;
use solidcore_ops::pcurve::{self, LoopArea};
use solidcore_record::Vec3;
use solidcore_record::brep::{Curve as BCurve, Curve2, Frame, Surface as BSurface, Vertex};

use super::{Assembly, Bound, EdgeB, MAX_NAMED_FAILURES, R, extend, index, natural_box, unsupported, v3};
use solidcore::math::det;

/// Samples per edge when following a loop around the axis.
const SAMPLES: usize = 16;

/// Parameters, ascending, at which an edge's angle about a periodic surface is followed from one
/// sample to the next: [`SAMPLES`] even steps over the interval, and the start and middle of each
/// piece of a spline within it. A step is taken the shorter way round, so it must stay under half a
/// period: a helix of 24 turns sampled 16 times stepped a turn and a half each time and was counted
/// as winding the other way. Knots may be bunched, so the pieces are sampled where they are.
fn angle_samples(curve: &BCurve, [lo, hi]: [f64; 2]) -> Vec<f64> {
    let joints: Vec<f64> = match curve {
        BCurve::Spline { knots, .. } | BCurve::RationalSpline { knots, .. } => knots.clone(),
        BCurve::Polyline { .. } => (lo.floor() as i64..=hi.ceil() as i64).map(|i| i as f64).collect(),
        BCurve::SurfaceIntersection { leader, .. } => return angle_samples(leader, [lo, hi]),
        BCurve::Line { .. } | BCurve::Circle { .. } | BCurve::Ellipse { .. } => Vec::new(),
    };
    let mut at: Vec<f64> = (0..=SAMPLES).map(|k| lo + (hi - lo) * k as f64 / SAMPLES as f64).collect();
    let mut from = lo;
    for to in joints.into_iter().filter(|k| *k > lo && *k < hi).chain([hi]) {
        if to > from {
            at.extend([from, 0.5 * (from + to)]);
            from = to;
        }
    }
    at.sort_by(f64::total_cmp);
    at.dedup();
    at
}
/// How often a Bézier piece that reaches half a turn about an axis is halved for its parts'
/// arcs before its edge is taken to reach every angle.
const MAX_HALVINGS: u32 = 4;
/// Points along a face's slits tried to settle which side of its loops the face is.
const MAX_SLIT_POINTS: usize = 12;
/// A sphere face's rims tried for the one its sphere's upper pole is put in.
const MAX_SEATS: usize = 12;
/// How far (of the period) a seam edge may wander across a line of its surface and be looked at as
/// lying along it; whether it does is for the tolerance to say ([`Assembly::seam_line`]).
const SEAM_SPREAD: f64 = 1e-3;
/// Edges split to place seams, per solid.
const MAX_SPLITS: usize = 10_000;

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn wrap(x: f64) -> f64 {
    wrap_by(x, TAU)
}

/// `x` wrapped into (−period/2, period/2].
fn wrap_by(x: f64, period: f64) -> f64 {
    x - (x / period).round() * period
}

/// What a loop sweeps about an axis, followed once round ([`Assembly::sweep`]).
struct Sweep {
    /// Whole turns about the axis, counter-clockwise.
    turns: i64,
    /// The area it encloses in the angle about the axis and the height along it.
    area: f64,
    /// The most `area` is off by.
    error: f64,
}

/// One meeting of a band's rim and its spline's boundary line. `order` keeps the old
/// preference for vertices, then edges in loop order, when that preference is a clear seam.
#[derive(Clone, Copy)]
struct SplineMeeting {
    across: f64,
    rim: usize,
    edge: u32,
    parameter: f64,
    vertex: Option<u32>,
    order: usize,
}

/// A closed spline's boundary line, for telling which side of it a rim is on.
struct SeamLine<'a> {
    eval: &'a SurfaceEval,
    line: CurveEval,
    start: f64,
    /// The parameter the spline closes in (0: u, 1: v).
    dir: usize,
    period: f64,
}

impl<'a> SeamLine<'a> {
    /// An edge within half a degree of the line runs along it: the kernel's own limit where it
    /// looks for a missing seam between two edges at a vertex (`compute_uv_sector`).
    const ALONG: f64 = 0.5 / 180.0 * PI;

    /// The boundary line `ax` of the closed spline `eval`; `None` for another surface's axis.
    fn new(ax: &Axis, eval: &'a SurfaceEval) -> R<Option<Self>> {
        let Kind::Iso { start, line, dir } = &ax.kind else { return Ok(None) };
        let line = CurveEval::new(line).map_err(|m| m.to_string())?;
        Ok(Some(SeamLine { eval, line, start: *start, dir: *dir, period: ax.period }))
    }

    /// How far round the surface the curve's point at `t` is from the line, by its foot on the
    /// surface.
    fn offset(&self, c: &CurveEval, t: f64) -> Option<f64> {
        let q = self.eval.project(c.point(t)?, None, f64::INFINITY)?;
        q.get(self.dir).map(|x| wrap_by(x - self.start, self.period)).filter(|x| x.is_finite())
    }

    /// Whether an offset is on the line: to the billionth of a period by which a trim may leave
    /// the base period (`leaves_base_period`), its parameter's rounding.
    fn on(&self, offset: f64) -> bool {
        offset.abs() <= 1e-9 * self.period
    }

    /// The side of the line the curve is on between `from`, where it meets the line, and `to`,
    /// where it next does or ends (`true`: past the line). The curve is followed out to halfway,
    /// or until it is so far round that the offset may wrap. `None` where it is on the line there.
    fn side(&self, c: &CurveEval, from: f64, to: f64) -> Option<bool> {
        let mut side = None;
        let mut part = 0.5 / 1_048_576.0;
        for _ in 0..20 {
            part *= 2.0;
            let Some(x) = self.offset(c, from + (to - from) * part) else { continue };
            let far = x.abs() >= self.period / TAU;
            if far && side.is_some() {
                break;
            }
            side = (!self.on(x)).then_some(x > 0.0);
            if far {
                break;
            }
        }
        side
    }

    /// The side the curve leaves the line on, from its meeting at `from` towards its `end`.
    /// `stops` are the meetings found on it: one place can be found more than once, and where a
    /// curve only touches the line, both ends of the stretch within the tolerance are. Those are
    /// passed over. `None` where the curve runs along the line instead.
    fn leaves(&self, c: &CurveEval, from: f64, end: f64, stops: &[f64], tol: f64) -> R<Option<bool>> {
        let mut at = from;
        loop {
            super::go_on()?;
            let next = stops
                .iter()
                .copied()
                .filter(|&s| if end > at { s > at && s < end } else { s < at && s > end })
                .min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()))
                .unwrap_or(end);
            if let Some(side) = self.side(c, at, next) {
                return Ok(Some(side));
            }
            let long = c.point(at).zip(c.point(next)).is_none_or(|(p, q)| p.dist(q) > tol);
            let along = [0.25, 0.75].iter().all(|part| self.offset(c, at + (next - at) * part).is_none_or(|x| self.on(x)));
            if next == end || (long && along) {
                return Ok(None);
            }
            at = next;
        }
    }

    /// Whether the curve runs along the line at `t`, `across` along the line.
    fn along(&self, c: &CurveEval, t: f64, across: f64) -> bool {
        let Some(((_, a), (_, b))) = c.derivs(t).zip(self.line.derivs(across)) else { return false };
        let lengths = a.len() * b.len();
        lengths > 0.0 && a.cross(b).len() <= det::sin(Self::ALONG) * lengths
    }
}

/// A closed spline started on another of its lines, which each of a face's `N` rims (a band's
/// two, a cap's one) crosses once ([`Assembly::started_clear_of_touches`]).
struct Restart<const N: usize> {
    surface: BSurface,
    eval: SurfaceEval,
    ax: Axis,
    /// Where each rim crosses that line, in the order the rims were given.
    at: [SplineMeeting; N],
}

/// Where along its period a closed spline is tried to start instead: the line across from its
/// start first, then nearer it on either side.
const OTHER_STARTS: [f64; 7] = [0.5, 0.375, 0.625, 0.25, 0.75, 0.125, 0.875];

/// The turns a loop makes round a surface periodic in u, v or both, counted sample by sample.
pub(crate) struct Turns {
    periods: [Option<f64>; 2],
    /// The first and the last sample's parameters.
    first: Option<[f64; 2]>,
    last: Option<[f64; 2]>,
    /// Turns so far in each direction, a fraction of a period per step.
    total: [f64; 2],
}

impl Turns {
    pub(crate) fn new(periods: [Option<f64>; 2]) -> Self {
        Self { periods, first: None, last: None, total: [0.0; 2] }
    }

    /// The step from `l` to `q` as a fraction of each period, wrapped to the nearer way round.
    fn steps(&self, l: [f64; 2], q: [f64; 2]) -> [f64; 2] {
        let mut out = [0.0; 2];
        for (((o, period), q), l) in out.iter_mut().zip(self.periods).zip(q).zip(l) {
            if let Some(p) = period {
                *o = wrap_by(q - l, p) / p;
            }
        }
        out
    }

    /// Takes the next sample on the surface from `candidates`, each its parameters and its
    /// distance from the sample. Of those within `reach` (the edge's tolerance) of it, the loop
    /// continues on the one whose parameters step least round the surface from the last sample's,
    /// so a point within the tolerance of two parts of the surface (a profile folding back
    /// within the tolerance of itself) stays on the part the loop is on and the count cannot
    /// change by a period where the nearer of the two changes. Only where none is within reach,
    /// the loop having left the part it was on, does it take the nearest. A sample with no
    /// candidate is passed over (returns whether the sample was taken).
    pub(crate) fn step(&mut self, candidates: &[([f64; 2], f64)], reach: f64) -> bool {
        let size = |d: [f64; 2]| d[0].abs().max(d[1].abs());
        let within = candidates.iter().filter(|c| c.1 <= reach);
        let pick = match self.last {
            Some(l) => within.min_by(|a, b| size(self.steps(l, a.0)).total_cmp(&size(self.steps(l, b.0)))),
            None => within.min_by(|a, b| a.1.total_cmp(&b.1)),
        }
        .or_else(|| candidates.iter().min_by(|a, b| a.1.total_cmp(&b.1)));
        let Some(&(q, _)) = pick else { return false };
        self.add(q);
        self.first.get_or_insert(q);
        self.last = Some(q);
        true
    }

    fn add(&mut self, q: [f64; 2]) {
        if let Some(l) = self.last {
            let steps = self.steps(l, q);
            for (t, s) in self.total.iter_mut().zip(steps) {
                *t += s;
            }
        }
    }

    /// Closes a loop whose first and last samples are the same point (its start): steps from
    /// the last sample's parameters back to the first's. Round a closed path of parameters the
    /// steps add to whole turns, so a loop that started on one part of the surface within the
    /// tolerance of its point and ended on another is not left a fraction of a turn short.
    pub(crate) fn close(&mut self) {
        if let Some(f) = self.first {
            self.add(f);
            self.last = Some(f);
        }
    }

    /// Whole turns in u and in v.
    pub(crate) fn count(&self) -> [i64; 2] {
        self.total.map(|x| x.round() as i64)
    }
}

/// The middle of the widest stretch of angle `k` (0: longitude, 1: tube angle) that no sample
/// of `samples` lies in, when it is clear of them by more than four times `tol` at `radius`
/// (the smallest radius that angle is measured at); `None` otherwise.
fn widest_free(samples: &[[f64; 2]], k: usize, radius: f64, tol: f64) -> Option<f64> {
    let mut angles: Vec<f64> = samples.iter().filter_map(|q| q.get(k)).map(|a| a.rem_euclid(TAU)).collect();
    angles.sort_by(f64::total_cmp);
    let (first, last) = (*angles.first()?, *angles.last()?);
    let mut best = (first + TAU - last, last);
    for pair in angles.windows(2) {
        if let [a, b] = pair
            && b - a > best.0
        {
            best = (b - a, *a);
        }
    }
    let (gap, from) = best;
    (0.5 * gap * radius > 4.0 * tol).then(|| wrap(from + 0.5 * gap))
}

/// An edge's interval in [`SAMPLES`] equal parts, whose pieces' hulls lie close to its curve.
pub(crate) fn parts([lo, hi]: [f64; 2]) -> impl Iterator<Item = [f64; 2]> {
    let at = move |k: usize| lo + (hi - lo) * k as f64 / SAMPLES as f64;
    (0..SAMPLES).map(move |k| [at(k), at(k + 1)])
}

/// The edge bounds of a face with no vertex or empty bounds, including separate seams.
fn edge_bounds(face: &super::FaceB) -> Option<Vec<Vec<(u32, bool)>>> {
    let loops = face.loops.iter().map(|l| match l {
        Bound::Edges(es) if !es.is_empty() => Some(es.clone()),
        _ => None,
    });
    loops.collect::<Option<Vec<_>>>().filter(|l| !l.is_empty())
}

/// The edges a loop uses exactly twice, once each way.
fn both_ways(es: &[(u32, bool)]) -> Vec<u32> {
    let mut ways: BTreeMap<u32, [u32; 2]> = BTreeMap::new();
    for &(e, forward) in es {
        if let Some(n) = ways.entry(e).or_default().get_mut(usize::from(forward)) {
            *n += 1;
        }
    }
    ways.into_iter().filter(|(_, n)| *n == [1, 1]).map(|(e, _)| e).collect()
}

/// The loops left of the loop `es` when the edges `seams`, each used once each way in it, are
/// taken out. The face is on both sides of such an edge, so without it the boundary goes on from
/// where the edge starts with whatever follows its other use. A loop of such edges alone leaves
/// none. `None` where an edge's other use is missing.
fn rings_without(es: &[(u32, bool)], seams: &HashSet<u32>) -> Option<Vec<Vec<(u32, bool)>>> {
    let n = es.len();
    let at: HashMap<(u32, bool), usize> = es.iter().enumerate().filter(|(_, u)| seams.contains(&u.0)).map(|(i, u)| (*u, i)).collect();
    let after = |i: usize| if i + 1 < n { i + 1 } else { 0 };
    let mut taken = vec![false; n];
    let mut rings = Vec::new();
    for first in 0..n {
        if *taken.get(first)? || seams.contains(&es.get(first)?.0) {
            continue;
        }
        let mut ring = Vec::new();
        let mut i = first;
        while !std::mem::replace(taken.get_mut(i)?, true) {
            ring.push(*es.get(i)?);
            i = after(i);
            // Past at most every seam use at this vertex.
            for _ in 0..n {
                let &(e, forward) = es.get(i)?;
                if !seams.contains(&e) {
                    break;
                }
                i = after(*at.get(&(e, !forward))?);
            }
            if seams.contains(&es.get(i)?.0) {
                return None;
            }
        }
        if i != first {
            return None;
        }
        rings.push(ring);
    }
    Some(rings)
}

/// The edge loops of a face that has no other bounds and no seam or slit among them; `None` for any
/// other face.
fn rims(face: &super::FaceB) -> Option<Vec<Vec<(u32, bool)>>> {
    let loops = edge_bounds(face)?;
    loops.iter().all(|l| !super::seam_only(l)).then_some(loops)
}

/// Whether a revolution's `profile` about `ax`, from pole to pole, is the inner sheet of a
/// spindle torus: an arc of a circle whose centre lies on the far side of the axis. The whole
/// profile is proved to be that circle on its control points (`spline_circle`): an ellipse can
/// pass for one at any few points of it.
fn spindle_inner_sheet(profile: &BCurve, ax: &Axis, tol: f64) -> bool {
    // Only a rational spline can be an arc of a circle here.
    let BCurve::RationalSpline { knots, homogeneous } = profile else { return false };
    let (true, Some(degree)) = (ax.poles.iter().all(Option::is_some), knots.len().checked_sub(homogeneous.len() + 1)) else { return false };
    let spline = BSplineCurve {
        degree,
        points: homogeneous.iter().map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]).collect(),
        weights: Some(homogeneous.iter().map(|h| h[3]).collect()),
        knots: knots.clone(),
        multiplicities: knots.iter().map(|_| 1).collect(),
        form: CurveForm::Unspecified,
        closed: Logical::Unknown,
        self_intersect: Logical::Unknown,
        knot_spec: KnotSpec::Unspecified,
    };
    let Some((Curve::Circle { position, .. }, _)) = spline_circle(&spline) else { return false };
    let (Ok(c), solidcore_record::brep::Natural::Range(a, b)) = (CurveEval::new(profile), profile.natural()) else { return false };
    // The arc runs from the axis to the axis, all on one side of it: any point between says which.
    let Some(d) = c.point(0.5 * (a + b)).map(|p| p - ax.origin) else { return false };
    let Some(side) = (d - ax.z * d.dot(ax.z)).normalized() else { return false };
    (Vec3::from(position.origin) - ax.origin).dot(side) < -tol
}

/// The closed rings a loop is made of where edges it uses once each way join them, seams across the
/// face from ring to ring, and those edges. What the loop runs between a seam's two uses is a
/// ring, or several, and it goes on after them with the ring the seam left. A seam can be several
/// edges end to end, with no ring where they meet, and can go on from a ring to a dead end and
/// back, as a sphere's own does to its pole. `None` for a loop with no such edge or of them alone,
/// and for one whose seams cross.
fn rings_joined(es: &[(u32, bool)]) -> Option<(Vec<Vec<(u32, bool)>>, Vec<u32>)> {
    let ways: HashSet<(u32, bool)> = es.iter().copied().collect();
    let (mut rings, mut seams) = (Vec::new(), Vec::new());
    let mut ring = Vec::new();
    // Each seam run once so far, and the ring it left.
    let mut left: Vec<(u32, Vec<(u32, bool)>)> = Vec::new();
    for &(e, forward) in es {
        if !ways.contains(&(e, !forward)) {
            ring.push((e, forward));
        } else if left.last().is_none_or(|(seam, _)| *seam != e) {
            left.push((e, std::mem::take(&mut ring)));
        } else {
            let (seam, outer) = left.pop()?;
            seams.push(seam);
            rings.push(std::mem::replace(&mut ring, outer));
        }
    }
    rings.push(ring);
    rings.retain(|r| !r.is_empty());
    (left.is_empty() && !seams.is_empty() && !rings.is_empty()).then_some((rings, seams))
}

/// The path a slit runs out along: a loop that runs out along a chain of edges and straight back
/// along it, each edge used once each way, started at one of its two turns; `None` for any
/// other loop.
pub(crate) fn slit_path(es: &[(u32, bool)]) -> Option<Vec<(u32, bool)>> {
    let n = es.len();
    if n < 2 || !n.is_multiple_of(2) || !super::seam_only(es) {
        return None;
    }
    // A turn: a use followed by its edge the other way.
    let k = (0..n).find(|&k| matches!((es.get((k + n - 1) % n), es.get(k)), (Some(a), Some(b)) if a.0 == b.0))?;
    let ring: Vec<(u32, bool)> = es.iter().skip(k).chain(es.iter().take(k)).copied().collect();
    let (out, back) = ring.split_at(n / 2);
    back.iter().rev().zip(out).all(|(b, o)| b.0 == o.0 && b.1 != o.1).then(|| out.to_vec())
}

/// The axis frame of a surface of revolution: origin, unit axis, and the pole points at the
/// ends of its v range that have one (min v, max v).
struct Axis {
    origin: Vec3,
    z: Vec3,
    kind: Kind,
    poles: [Option<Vec3>; 2],
    /// The period around (2π, or a closed spline's knot width).
    period: f64,
}

/// How an edge of a seam-only loop sits on a pole-closed surface of revolution.
enum SeamEdgeKind {
    /// Runs monotonically in `v` along a meridian at longitude `u` (measured at its sample
    /// farthest from the axis, at squared radial distance `radial2`; `forward` = increasing `v`).
    Meridian { u: f64, radial2: f64, forward: bool, v_mid: f64 },
    /// Runs along a constant interior `v` strictly off both poles.
    Parallel,
    /// Neither a meridian nor an interior parallel.
    Other,
}

#[derive(Clone, PartialEq)]
enum Kind {
    Ruled,
    Sphere(f64),
    /// A torus, its ring's and tube's radii: a face winding around its axis (a band between two
    /// circles about it) gets a seam round the tube.
    Torus {
        major: f64,
        minor: f64,
    },
    /// A torus face winding round its tube (a band between two circles round the tube, an elbow's
    /// wall): its seam a circle about the axis, at a vertex's angle round the tube.
    TorusTube,
    /// A placed revolution with u the angle: its profile.
    Revolved(BCurve),
    /// A B-spline surface closed on itself in one parameter, `dir` (0: u, 1: v): its boundary
    /// line where that parameter's knots start (`start`), a curve in the other parameter, along
    /// which every seam runs (the column at the first u knot, or the row at the first v knot).
    Iso {
        start: f64,
        line: BCurve,
        dir: usize,
    },
}

impl Kind {
    /// The parameter a face's loops wind in around this frame (0: u, 1: v): v round a torus's
    /// tube and round a spline closed in v, u everywhere else.
    fn winds_in(&self) -> usize {
        usize::from(matches!(self, Kind::TorusTube | Kind::Iso { dir: 1, .. }))
    }
}

fn axis(s: &BSurface) -> Option<Axis> {
    let frame = |f: &Frame| {
        let (o, x, y) = (Vec3::from(f.origin), Vec3::from(f.x_axis), Vec3::from(f.y_axis));
        (o, x.cross(y))
    };
    match s {
        BSurface::Cylinder { frame: f, .. } => {
            let (origin, z) = frame(f);
            Some(Axis { origin, z, kind: Kind::Ruled, poles: [None, None], period: TAU })
        }
        BSurface::Cone { frame: f, radius_at_origin, half_angle } => {
            let (origin, z) = frame(f);
            let apex = origin + z * (-radius_at_origin / det::tan(*half_angle));
            let poles = if *half_angle > 0.0 { [Some(apex), None] } else { [None, Some(apex)] };
            Some(Axis { origin, z, kind: Kind::Ruled, poles, period: TAU })
        }
        BSurface::Sphere { frame: f, radius } => {
            let (origin, z) = frame(f);
            Some(Axis { origin, z, kind: Kind::Sphere(*radius), poles: [Some(origin - z * *radius), Some(origin + z * *radius)], period: TAU })
        }
        BSurface::Torus { frame: f, major_radius, minor_radius, .. } => {
            let (origin, z) = frame(f);
            Some(Axis { origin, z, kind: Kind::Torus { major: *major_radius, minor: *minor_radius }, poles: [None, None], period: TAU })
        }
        BSurface::PlacedRevolution { profile, origin, axis, matrix, forward: false } if *matrix == IDENTITY => {
            let (origin, z) = (Vec3::from(*origin), Vec3::from(*axis));
            let c = CurveEval::new(profile).ok()?;
            let solidcore_record::brep::Natural::Range(a, b) = profile.natural() else { return None };
            // A profile end on the axis is a pole.
            let pole = |t: f64| {
                c.point(t).filter(|p| {
                    let d = *p - origin;
                    (d - z * d.dot(z)).len() <= 1e-9 * (1.0 + d.len())
                })
            };
            Some(Axis { origin, z, kind: Kind::Revolved((**profile).clone()), poles: [pole(a), pole(b)], period: TAU })
        }
        _ => None,
    }
}

/// Whether `s` is a surface of revolution whose meridians run from a pole to a pole (a sphere, a
/// revolution whose profile ends on its axis at both ends).
fn closed_at_both_poles(s: &BSurface) -> R<bool> {
    let eval = SurfaceEval::new(s).map_err(|e| e.to_string())?;
    let axis = axis(s).map_or_else(|| spline_axis(s, &eval), |ax| Ok(Some(ax)))?;
    Ok(axis.is_some_and(|ax| ax.poles.iter().all(Option::is_some)))
}

/// The seam frame of a B-spline surface closed in one parameter only ([`Kind::Iso`]): its line at
/// the start of that parameter's knots (the column at the first u knot for a surface closed
/// around u, the row at the first v knot for one closed around v), and the points the other
/// parameter's ends collapse to (a pole), if they do.
fn spline_axis(s: &BSurface, eval: &SurfaceEval) -> R<Option<Axis>> {
    let dom = eval.domain();
    let dir = match dom.period {
        [Some(_), None] => 0,
        [None, Some(_)] => 1,
        _ => return Ok(None),
    };
    spline_axis_in(s, eval, dir)
}

/// The spline's seam frame for a loop winding in `dir`.
fn spline_axis_in(s: &BSurface, eval: &SurfaceEval, dir: usize) -> R<Option<Axis>> {
    let dom = eval.domain();
    let (Some(period), [Some(u), Some(v)]) = (dom.period.get(dir).copied().flatten(), dom.range) else { return Ok(None) };
    let ((s0, s1), (o0, o1)) = if dir == 0 { (u, v) } else { (v, u) };
    // The control points at the start of the closed parameter, the knots clamped: the first
    // column (u index 0) or the first entry of every row (v index 0).
    let line = match (s, dir) {
        (BSurface::Spline { v_knots, points, .. }, 0) => points.first().cloned().map(|points| BCurve::Spline { knots: v_knots.clone(), points }),
        (BSurface::Spline { u_knots, points, .. }, _) => {
            points.iter().map(|r| r.first().copied()).collect::<Option<_>>().map(|points| BCurve::Spline { knots: u_knots.clone(), points })
        }
        (BSurface::RationalSpline { v_knots, homogeneous, .. }, 0) => {
            homogeneous.first().cloned().map(|homogeneous| BCurve::RationalSpline { knots: v_knots.clone(), homogeneous })
        }
        (BSurface::RationalSpline { u_knots, homogeneous, .. }, _) => homogeneous
            .iter()
            .map(|r| r.first().copied())
            .collect::<Option<_>>()
            .map(|homogeneous| BCurve::RationalSpline { knots: u_knots.clone(), homogeneous }),
        _ => None,
    };
    let Some(line) = line else { return Ok(None) };
    let at = |s: f64, o: f64| if dir == 0 { [s, o] } else { [o, s] };
    let pole = |o: f64| -> R<Option<Vec3>> {
        let uv = at(s0, o);
        let Some(p) = eval.point(uv) else { return Ok(None) };
        let reach = 1e-9 * (1.0 + p.len());
        let certified = eval.iso_reach(uv, dir, (s0, s1), p, reach).map_err(|why| format!("spline pole at {uv:?}: {why}"))?;
        // A hull can extend beyond the rim. Keep the existing STEP classification
        // where the enclosure leaves the decision open.
        let within = certified.unwrap_or_else(|| {
            (1..8).filter_map(|k| eval.point(at(s0 + (s1 - s0) * k as f64 / 8.0, o))).map(|q| q.dist(p)).fold(0.0, f64::max) <= reach
        });
        Ok(within.then_some(p))
    };
    Ok(Some(Axis {
        origin: Vec3::new(0.0, 0.0, 0.0),
        z: Vec3::new(0.0, 0.0, 1.0),
        kind: Kind::Iso { start: s0, line, dir },
        poles: [pole(o0)?, pole(o1)?],
        period,
    }))
}

const IDENTITY: [[f64; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// `p` turned by `angle` about the axis through `o` along unit `k` (right-handed).
fn turned(p: Vec3, o: Vec3, k: Vec3, angle: f64) -> Vec3 {
    let (s, c) = det::sin_cos(angle);
    let x = p - o;
    o + x * c + k.cross(x) * s + k * (k.dot(x) * (1.0 - c))
}

/// A revolution's profile turned by `angle`: the meridian there, with the profile's parameter.
fn meridian(profile: &BCurve, o: Vec3, k: Vec3, angle: f64) -> R<BCurve> {
    let turn = |h: &[f64; 4]| {
        let w = h[3];
        let p = turned(Vec3::new(h[0] / w, h[1] / w, h[2] / w), o, k, angle);
        [p.x * w, p.y * w, p.z * w, w]
    };
    Ok(match profile {
        BCurve::Spline { knots, points } => {
            BCurve::Spline { knots: knots.clone(), points: points.iter().map(|p| arr(turned(Vec3::from(*p), o, k, angle))).collect() }
        }
        BCurve::RationalSpline { knots, homogeneous } => {
            BCurve::RationalSpline { knots: knots.clone(), homogeneous: homogeneous.iter().map(turn).collect() }
        }
        BCurve::Line { start, end } => {
            BCurve::Line { start: arr(turned(Vec3::from(*start), o, k, angle)), end: arr(turned(Vec3::from(*end), o, k, angle)) }
        }
        _ => return Err(unsupported("a revolution of this profile")),
    })
}

/// A B-spline surface closed around u (its first and last control columns the same, `period`
/// its knot width) started at `s` instead, exactly: `s` inserted to full multiplicity, then the
/// piece from `s` to the end followed by the piece from the start to `s`, moved on by a period.
/// The same points at parameters a period apart before `s`; `None` for another surface or an `s`
/// outside the open domain.
fn restarted(surface: &BSurface, s: f64, period: f64, require_exact: bool) -> Option<BSurface> {
    use solidcore::eval::pcurve::segment;
    let (u_knots, v_knots, rows): (&Vec<f64>, &Vec<f64>, Vec<Vec<[f64; 4]>>) = match surface {
        BSurface::Spline { u_knots, v_knots, points } => {
            (u_knots, v_knots, points.iter().map(|r| r.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()).collect())
        }
        BSurface::RationalSpline { u_knots, v_knots, homogeneous } => (u_knots, v_knots, homogeneous.clone()),
        _ => return None,
    };
    let n = rows.len();
    let p = u_knots.len().checked_sub(n + 1)?;
    let (u0, u1) = (*u_knots.get(p)?, *u_knots.get(n)?);
    if !(u0 < s && s < u1) || !((u1 - u0 - period).abs() <= 1e-9 * period.max(1.0)) {
        return None;
    }
    // Each v column of control points across u is a curve along u.
    let columns = rows.first()?.len();
    let column = |j: usize| rows.iter().map(|r| r.get(j).copied()).collect::<Option<Vec<[f64; 4]>>>();
    let mut knots: Option<Vec<f64>> = None;
    let mut out: Vec<Vec<[f64; 4]>> = Vec::with_capacity(columns);
    for j in 0..columns {
        let c = column(j)?;
        let (ka, a) = segment(p, u_knots, &c, s, u1).ok()?;
        let (kb, b) = segment(p, u_knots, &c, u0, s).ok()?;
        // The piece after the seam starts where the one before it ends (the closed surface's
        // last column is its first): joined there with multiplicity p.
        let mut k = ka.get(..ka.len() - 1)?.to_vec();
        k.extend(kb.get(p + 1..)?.iter().map(|x| x + period));
        let mut pts = a;
        if require_exact && pts.last()? != b.first()? {
            return None;
        }
        pts.extend(b.get(1..)?.iter().copied());
        // Translation by a period can round distinct knots to the same value: for
        // example (pi + one ULP) + 2*pi == pi + 2*pi. Remove the resulting
        // zero-support basis functions and their controls before storing the patch.
        // This changes no point of the translated spline, including its weights.
        solidcore_ops::pcurve::drop_unsupported_knots(p, &mut k, &mut pts);
        if k.len() != pts.len() + p + 1 || knots.as_ref().is_some_and(|x| *x != k) {
            return None;
        }
        knots = Some(k);
        out.push(pts);
    }
    let u_knots = knots?;
    // Back to rows along u.
    let rows: Vec<Vec<[f64; 4]>> =
        (0..out.first()?.len()).map(|i| out.iter().map(|c| c.get(i).copied()).collect::<Option<Vec<_>>>()).collect::<Option<_>>()?;
    Some(match surface {
        BSurface::Spline { .. } => BSurface::Spline {
            u_knots,
            v_knots: v_knots.clone(),
            points: rows.iter().map(|r| r.iter().map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]).collect()).collect(),
        },
        _ => BSurface::RationalSpline { u_knots, v_knots: v_knots.clone(), homogeneous: rows },
    })
}

/// What [`Assembly::settle_lunes`] asks of the faces beside a lune.
struct Beside {
    /// [`Assembly::edge_users`].
    users: HashMap<u32, Vec<(usize, bool)>>,
    /// The plane of each face asked so far that is flat ([`flat`]).
    flats: HashMap<usize, Option<BSurface>>,
    /// [`Assembly::plane_settled`] of each flat asked so far: one flat can lie beside many lunes.
    settled: HashMap<usize, bool>,
}

/// The plane `surface` lies in, its natural normal the surface's own: a plane itself, or a spline
/// whose control points all lie within `tol` of one, as a writer of splines alone, or a scale with
/// a factor for each axis, makes of a flat side. `None` for any other surface, and for a flat
/// spline whose normal is not one way at its corners and its middle.
fn flat(surface: &BSurface, tol: f64) -> R<Option<BSurface>> {
    let points: Vec<Vec3> = match surface {
        BSurface::Plane { .. } | BSurface::PlaneThrough { .. } => return Ok(Some(surface.clone())),
        BSurface::Spline { points, .. } => points.iter().flatten().map(|p| Vec3::from(*p)).collect(),
        BSurface::RationalSpline { homogeneous, .. } => {
            homogeneous.iter().flatten().map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])).collect()
        }
        _ => return Ok(None),
    };
    let Some([[u0, u1], [v0, v1]]) = natural_box(surface) else { return Ok(None) };
    let eval = SurfaceEval::new(surface)?;
    let normal = |u: f64, v: f64| eval.derivs(u, v).and_then(|(p, du, dv)| Some((p, du.normalized()?, du.cross(dv).normalized()?)));
    let Some((origin, x, z)) = normal(0.5 * (u0 + u1), 0.5 * (v0 + v1)) else { return Ok(None) };
    if points.iter().any(|p| !((*p - origin).dot(z).abs() <= tol)) {
        return Ok(None);
    }
    let one_way = [(u0, v0), (u1, v0), (u0, v1), (u1, v1)].into_iter().all(|(u, v)| normal(u, v).is_none_or(|(_, _, n)| n.dot(z) > 0.0));
    Ok(one_way.then(|| BSurface::Plane { origin: arr(origin), u_axis: arr(x), v_axis: arr(z.cross(x)) }))
}

impl Assembly<'_> {
    /// On each face whose spline surface was closed on itself as it was added, put the seam edges
    /// (each used twice by that face, by no other) on the closed surface: the surface started
    /// along the edge, and the edge's curve that line of the surface itself, its vertices at the
    /// line's ends. The file's curve is one of the surface's ends as they were before they were
    /// made one, up to the tolerance from the line they are now, and a kernel takes an edge that
    /// close to a seam and not on it for a face with a sliver there (#38635). An edge farther than
    /// the tolerance from every such line, or not along one, stays as it is.
    pub(crate) fn put_seams_on_closed_splines(&mut self) {
        let mut users: HashMap<u32, Vec<usize>> = HashMap::new();
        if self.faces.iter().any(|f| f.closed) {
            for (fi, face) in self.faces.iter().enumerate() {
                for l in &face.loops {
                    let Bound::Edges(es) = l else { continue };
                    for (e, _) in es {
                        users.entry(*e).or_default().push(fi);
                    }
                }
            }
        }
        let mut seams: Vec<(usize, u32)> = users
            .iter()
            .filter_map(|(e, faces)| match faces.as_slice() {
                [a, b] if a == b && self.faces.get(*a).is_some_and(|f| f.closed) => Some((*a, *e)),
                _ => None,
            })
            .collect();
        seams.sort_unstable();
        // The vertices put on a line so far. A seam that starts or ends at one is next: faces side
        // by side on one surface are started on one line, not each a hair from the next one's.
        let mut settled: HashSet<u32> = HashSet::new();
        while !seams.is_empty() {
            let meets = |(_, e): &(usize, u32)| self.edges.get(*e as usize).is_some_and(|x| x.vertices.iter().any(|v| settled.contains(v)));
            let next = seams.iter().position(meets).unwrap_or(0);
            let Some(&(fi, e)) = seams.get(next) else { break };
            seams.retain(|s| *s != (fi, e));
            let Some((surface, curve, interval)) = self.seam_line(fi, e, &settled) else { continue };
            let Some(ends) = CurveEval::new(&curve).ok().and_then(|c| Some([c.point(interval[0])?, c.point(interval[1])?])) else { continue };
            let (Some(face), Some(edge)) = (self.faces.get_mut(fi), self.edges.get_mut(e as usize)) else { continue };
            face.surface = surface;
            face.extent = None;
            // A producer's pcurves are on the parameter the edge had.
            face.given = None;
            edge.curve = curve;
            edge.interval = interval;
            edge.form = None;
            for (v, p) in edge.vertices.into_iter().zip(ends) {
                if let Some(x) = self.vertices.get_mut(v as usize) {
                    x.point = arr(p);
                    settled.insert(v);
                }
            }
        }
    }

    /// The line of face `fi`'s spline surface that its seam edge `e` lies along within the
    /// tolerance: the surface started on it, the line as a curve running the way the edge does,
    /// and the edge's interval there. It runs through an end of the edge that is in `settled`.
    fn seam_line(&self, fi: usize, e: u32, settled: &HashSet<u32>) -> Option<(BSurface, BCurve, [f64; 2])> {
        let (face, edge) = (self.faces.get(fi)?, self.edges.get(e as usize)?);
        let eval = SurfaceEval::new(&face.surface).ok()?;
        let dom = eval.domain();
        let c = CurveEval::new(&edge.curve).ok()?;
        let [a, b] = edge.interval;
        // The edge on the surface, followed across the ends of its range.
        let mut along: Vec<(Vec3, [f64; 2])> = Vec::new();
        for k in 0..=SAMPLES {
            let p = c.point(a + (b - a) * k as f64 / SAMPLES as f64)?;
            let mut q = eval.project(p, None, f64::INFINITY)?;
            if let Some((_, last)) = along.last() {
                for ((x, l), period) in q.iter_mut().zip(last).zip(dom.period) {
                    if let Some(period) = period {
                        *x = l + wrap_by(*x - l, period);
                    }
                }
            }
            along.push((p, q));
        }
        // The settled ends' own parameters, each beside where the edge's curve ends.
        let mut placed: [Option<[f64; 2]>; 2] = [None, None];
        for ((v, at), sample) in edge.vertices.iter().zip(&mut placed).zip([along.first(), along.last()]) {
            let (true, Some((_, near))) = (settled.contains(v), sample) else { continue };
            let mut q = eval.project(v3(self.vertices.get(*v as usize)?.point), Some(*near), f64::INFINITY)?;
            for ((x, l), period) in q.iter_mut().zip(near).zip(dom.period) {
                if let Some(period) = period {
                    *x = l + wrap_by(*x - l, period);
                }
            }
            *at = Some(q);
        }
        let reach = |d: usize| -> Option<[f64; 2]> {
            let xs = || along.iter().filter_map(|(_, q)| q.get(d).copied());
            Some([xs().min_by(f64::total_cmp)?, xs().max_by(f64::total_cmp)?])
        };
        for d in 0..2 {
            let (Some(Some(period)), Some(Some((lo, hi)))) = (dom.period.get(d).copied(), dom.range.get(d).copied()) else { continue };
            let [least, most] = reach(d)?;
            if !(most - least <= SEAM_SPREAD * period) {
                continue;
            }
            let across = |x: f64, y: f64| if d == 0 { [x, y] } else { [y, x] };
            let on = |x: f64, points: &[(Vec3, [f64; 2])]| {
                points.iter().all(|(p, q)| q.get(1 - d).and_then(|y| eval.point(across(x, *y))).is_some_and(|s| s.dist(*p) <= self.tol))
            };
            // At a knot where that is as near as the tolerance: started beside one, the surface
            // has a span of no width to speak of.
            let (_, u_knots, v_knots, _) = extend::grid(&face.surface)?;
            let knots = [u_knots, v_knots];
            let nearest = |d: usize, x: f64| {
                knots.get(d)?.iter().copied().min_by(|k, l| (k - x).abs().total_cmp(&(l - x).abs())).filter(|k| (k - x).abs() <= SEAM_SPREAD * period)
            };
            let base = |x: f64| lo + (x - lo).rem_euclid(period);
            let x = base(0.5 * (least + most));
            // A settled end's, or a knot's a rounding from it; else a knot's; else the edge's own.
            let rounding = |x: f64| nearest(d, x).filter(|k| (k - x).abs() <= 1e-9 * period).unwrap_or(x);
            let through = placed.iter().flatten().filter_map(|q| q.get(d)).map(|x| rounding(base(*x))).find(|x| on(*x, &along));
            let line = through.or_else(|| nearest(d, x).filter(|k| on(*k, &along))).unwrap_or(x);
            if !on(line, &along) {
                continue;
            }
            // How the edge runs along it, its ends at a knot by the same rule.
            let end = |i: usize, placed: Option<[f64; 2]>| -> Option<f64> {
                let &(p, q) = along.get(i)?;
                let q = placed.unwrap_or(q);
                let y = *q.get(1 - d)?;
                let shift = match (dom.period.get(1 - d).copied().flatten(), dom.range.get(1 - d).copied().flatten()) {
                    (Some(turn), Some((from, _))) => ((y - from) / turn).floor() * turn,
                    _ => 0.0,
                };
                let at = nearest(1 - d, y - shift).filter(|k| eval.point(across(line, *k)).is_some_and(|s| s.dist(p) <= self.tol));
                Some(at.map_or(y, |k| k + shift))
            };
            let (mut from, mut to) = (end(0, placed[0])?, end(SAMPLES, placed[1])?);
            if edge.vertices[0] == edge.vertices[1] {
                let turn = dom.period.get(1 - d).copied().flatten()?;
                to = if to > from { from + turn } else { from - turn };
            }
            let surface = if line > lo && line < hi { super::reseam::reseamed(&face.surface, d, line)? } else { face.surface.clone() };
            let mut curve = super::reseam::first_line(&surface, d)?;
            if to < from {
                curve = super::reseam::reversed(&curve)?;
                (from, to) = (-from, -to);
            }
            if !(from < to) {
                return None;
            }
            let (curve, interval) =
                if dom.period.get(1 - d).copied().flatten().is_some() { super::periodic_edge(curve, [from, to]).ok()? } else { (curve, [from, to]) };
            return Some((surface, curve, interval));
        }
        None
    }

    /// Start every B-spline surface closed around u that a face lies across the start of, without
    /// winding round it, in the middle of the widest stretch of u the face leaves free, or at the
    /// face's own seam where it goes once round bounded by one: the face's pcurves then run inside
    /// the surface's knots, as a kernel's trims have to (one crossing the start had its pcurve
    /// clamped there, mm off its edge). Exact ([`restarted`]). Returns how many surfaces were
    /// started anew.
    pub(crate) fn start_splines_clear_of_faces(&mut self) -> R<usize> {
        let mut turned = 0;
        for fi in 0..self.faces.len() {
            let Some(face) = self.faces.get(fi) else { continue };
            if !matches!(face.surface, BSurface::Spline { .. } | BSurface::RationalSpline { .. }) {
                continue;
            }
            let eval = SurfaceEval::new(&face.surface).map_err(|e| e.to_string())?;
            let dom = eval.domain();
            let (Some(period), None, Some((u0, _))) = (dom.period[0], dom.period[1], dom.range[0]) else { continue };
            let ax = spline_axis(&face.surface, &eval).map_err(|why| format!("face #{}: {why}", face.origin))?;
            let poles: Vec<Vec3> = ax.iter().flat_map(|ax| ax.poles.iter().flatten().copied()).collect();
            // How far along u each loop of the face reaches, followed round from its first point
            // (unwrapped across the start); a face winding round is the seams' to handle. The
            // widest loop bounds the face, with the seam it has: an edge it uses twice.
            let mut widest: Option<(f64, f64, Option<u32>)> = None;
            let mut winds = false;
            for l in &face.loops {
                let Bound::Edges(es) = l else { continue };
                winds |= self.winding(&eval, es, [Some(period), None], &poles)?[0] != 0;
                let seam = es.iter().enumerate().find_map(|(i, &(e, _))| es.get(i + 1..)?.iter().any(|&(f, _)| f == e).then_some(e));
                let mut last: Option<f64> = None;
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                for &(e, _) in es {
                    let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                    let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                    for t in angle_samples(&edge.curve, edge.interval) {
                        let Some(q) = c.point(t).and_then(|p| eval.project(p, None, f64::INFINITY)) else { continue };
                        let u = last.map_or(q[0], |x| x + wrap_by(q[0] - x, period));
                        (lo, hi) = (lo.min(u), hi.max(u));
                        last = Some(u);
                    }
                }
                if hi - lo > widest.map_or(f64::NEG_INFINITY, |(a, b, _)| b - a) {
                    widest = Some((lo, hi, seam));
                }
            }
            let Some((lo, hi, seam)) = widest else { continue };
            // Across the start: a whole number of periods from it lies inside the reach, clear of
            // its ends (a face that only meets the start there runs inside the knots already), or
            // a near-miss boundary sits just clear of `u0` while a wide free gap remains.
            let start = u0 + ((hi - u0) / period).floor() * period;
            let clear = 1e-9 * period;
            let crossing = hi - start > clear && start - lo > clear;
            let near = 0.02 * period;
            let near_miss = !crossing
                && (period - (hi - lo)) > 4.0 * near
                && [lo, hi].into_iter().any(|u| {
                    let d = (u - u0).rem_euclid(period);
                    let dist = d.min(period - d);
                    dist > clear && dist < near
                });
            if winds {
                continue;
            }
            let at = if hi - lo < period {
                if !crossing && !near_miss {
                    continue;
                }
                // The middle of the stretch the face leaves free.
                let free = hi + 0.5 * (period - (hi - lo));
                u0 + (free - u0).rem_euclid(period)
            } else if let Some(e) = seam {
                // A whole turn bounded by its own seam (the edges are followed along their
                // curves, so a band's reach is two turns): started at the seam where that is off
                // the start (a band round a hole as a general placement writes it, #18779), so
                // the seam's two uses are the knots' two ends, a period apart. Off the start,
                // both were given the seam's one u inside the knots, and the band enclosed no
                // (u, v) area.
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                let [a, b] = edge.interval;
                let Some(q) = c.point(0.5 * (a + b)).and_then(|p| eval.project(p, None, f64::INFINITY)) else { continue };
                let at = u0 + (q[0] - u0).rem_euclid(period);
                if at - u0 <= clear || u0 + period - at <= clear {
                    continue;
                }
                at
            } else {
                continue;
            };
            let Some(surface) = restarted(&face.surface, at, period, !crossing) else { continue };
            let mut remapped_given: Option<Vec<Vec<Option<Curve2>>>> = None;
            if let Some(g) = face.given.as_ref().filter(|g| g.surface == face.surface) {
                let round = 1e-9 * period;
                remapped_given = g
                    .pcurves
                    .iter()
                    .map(|lp| {
                        lp.iter()
                            .map(|opt_pc| match opt_pc {
                                None => Some(None),
                                Some(pc) => {
                                    let [lo, hi] = super::pcurve_span(pc, 0)?;
                                    let shift =
                                        [0.0, period, -period].into_iter().find(|&sh| lo + sh >= at - round && hi + sh <= at + period + round)?;
                                    let mut moved = pc.clone();
                                    if shift != 0.0 {
                                        super::shift_pcurve(&mut moved, 0, shift);
                                    }
                                    Some(Some(moved))
                                }
                            })
                            .collect::<Option<Vec<_>>>()
                    })
                    .collect::<Option<Vec<_>>>();
                if remapped_given.is_none() && !crossing {
                    continue;
                }
            }
            if let Some(f) = self.faces.get_mut(fi) {
                if let (Some(pcs), Some(g)) = (remapped_given, f.given.as_mut()) {
                    g.pcurves = pcs;
                    g.surface = surface.clone();
                }
                f.surface = surface;
                f.extent = None;
            }
            turned += 1;
        }
        Ok(turned)
    }

    /// Give every face that winds around its surface without a seam one. A face whose winding
    /// loops bound several disjoint bands (or bands and pole caps) on the same periodic surface
    /// is split into one face per band in `self.faces` and `shells` before each piece gets its
    /// seam. Returns `(seams_added, faces_split)`.
    ///
    /// A face with one bound around an open surface has no pole to close at and is refused. The
    /// refusal names every such face (up to [`MAX_NAMED_FAILURES`]), the first first, so a reader
    /// that leaves out the faces a refusal names leaves them out together.
    pub(crate) fn add_seams(&mut self, shells: &mut [Vec<(u32, bool)>]) -> R<(usize, usize)> {
        let mut unclosed = Vec::new();
        let done = self.seam_faces(shells, &mut unclosed);
        let Some(first) = unclosed.first() else { return done };
        let mut why = format!("face #{first}: a face around an open surface of revolution with one bound");
        if unclosed.len() > 1 {
            let named: Vec<String> = unclosed.iter().take(MAX_NAMED_FAILURES).map(|f| format!("face #{f}")).collect();
            why.push_str(&format!(" ({} such faces: {})", unclosed.len(), named.join(", ")));
        }
        Err(why)
    }

    /// [`Self::add_seams`], going on past each face with one bound around an open surface: its
    /// file face is added to `unclosed`.
    fn seam_faces(&mut self, shells: &mut [Vec<(u32, bool)>], unclosed: &mut Vec<u64>) -> R<(usize, usize)> {
        let mut added = 0;
        let mut split_faces = 0;
        let mut splits = 0;
        let mut fi = 0;
        while fi < self.faces.len() {
            super::go_on()?;
            let Some(face) = self.faces.get(fi) else {
                fi += 1;
                continue;
            };
            let surface = face.surface.clone();
            // A sphere's face with a vertex among its bounds states what it is, as a whole sphere
            // bounded by one does: its seam is no repair to tell of.
            let stated = matches!(surface, BSurface::Sphere { .. }) && face.loops.iter().any(|l| matches!(l, Bound::Vertex(_)));
            let natural = super::natural_periods(&surface);
            let eval = SurfaceEval::new(&surface).map_err(|e| e.to_string())?;
            // Periodic as the surface is, or as a spline closed on itself is (its knot width).
            let dom = eval.domain().period;
            let periods = [(natural[0], dom[0]), (natural[1], dom[1])].map(|(n, p)| if n { Some(TAU) } else { p });
            if periods.iter().all(Option::is_none) {
                fi += 1;
                continue;
            }
            let with_face = |why| format!("face #{}: {why}", face.origin);
            let mut found = axis(&surface).map_or_else(|| spline_axis(&surface, &eval).map_err(with_face), |ax| Ok(Some(ax)))?;
            let poles: Vec<Vec3> = found.iter().flat_map(|ax| ax.poles.iter().flatten().copied()).collect();
            let mut up = Vec::new();
            let mut down = Vec::new();
            // On a torus a face may wind round its tube instead, and on a spline closed in v it
            // can only wind that way: its loops turn in v, not u. Counted as turns about the frame.
            let mut tube = false;
            let mut axis_turns = false;
            for (li, l) in face.loops.iter().enumerate() {
                let Bound::Edges(es) = l else { continue };
                let mut w = self.winding(&eval, es, periods, &poles)?;
                // A spline closed in both directions has two possible seam curves. The rims of
                // the band tell us which parameter wraps. Both rims must wrap the same way.
                if dom.iter().all(Option::is_some)
                    && face.loops.len() == 2
                    && matches!(surface, BSurface::Spline { .. } | BSurface::RationalSpline { .. })
                {
                    let dir = match w {
                        [1 | -1, 0] => Some(0),
                        [0, 1 | -1] => Some(1),
                        _ => None,
                    };
                    if let Some(dir) = dir {
                        if found.as_ref().is_some_and(|ax| ax.kind.winds_in() != dir) {
                            return Err(format!("face #{}: {}", face.origin, unsupported("bounds winding in different spline parameters")));
                        }
                        if found.is_none() {
                            found = spline_axis_in(&surface, &eval, dir).map_err(with_face)?;
                        }
                    }
                }
                let v_turns = matches!(surface, BSurface::Torus { .. }) || found.as_ref().is_some_and(|ax| ax.kind.winds_in() == 1);
                if v_turns && w[0] == 0 && w[1].abs() == 1 {
                    tube = true;
                    w = [w[1], 0];
                } else if w[0].abs() == 1 && w[1] == 0 {
                    axis_turns = true;
                }
                if w[1] != 0 || w[0].abs() > 1 {
                    return Err(format!("face #{}: {}", face.origin, unsupported("a loop winding around a surface more than once or in v")));
                }
                // A loop through a pole turns once round the axis and closes there, where every
                // angle is one point: a cone's base circle with its seam out to the apex and
                // back. It has its seam; another one doubled it, a sliver the face crossed.
                if w[0] != 0 && found.as_ref().is_some_and(|ax| self.through_pole(es, ax)) {
                    continue;
                }
                match w[0] {
                    1 => up.push(li),
                    -1 => down.push(li),
                    _ => {}
                }
            }
            if up.is_empty() && down.is_empty() {
                fi += 1;
                continue;
            }
            let step = face.origin;
            if tube && axis_turns {
                return Err(format!("face #{step}: {}", unsupported("a face with several loops around its axis")));
            }
            let found = match found {
                Some(ax) if tube && matches!(ax.kind, Kind::Torus { .. }) => Some(Axis { kind: Kind::TorusTube, ..ax }),
                f => f,
            };
            let Some(ax) = found else {
                return Err(format!("face #{step}: {}", unsupported("a face winding around a surface with no seam frame")));
            };
            if let ([a, b], []) | ([], [a, b]) = (up.as_slice(), down.as_slice())
                && let Some([lower, upper]) = self.band_rims(face, &ax, [*a, *b], periods, &eval)?
            {
                // The face is between the rims. It lies above a loop running +u and on the side
                // of lower u of one running +v, so the rim that runs the other way is turned.
                let (runs_up, runs_down) = if ax.kind.winds_in() == 1 { (upper, lower) } else { (lower, upper) };
                let reverse = if up.is_empty() { runs_up } else { runs_down };
                let Some(Bound::Edges(rim)) = self.faces.get_mut(fi).and_then(|f| f.loops.get_mut(reverse)) else {
                    return Err("loop reference".into());
                };
                super::reverse(rim);
                self.inner_loops_turned += 1;
                up = vec![runs_up];
                down = vec![runs_down];
            }
            // The face lies to the left of its loops in (u, v): above a loop running +u, and on
            // the side of lower u of a loop running +v.
            let (left_of_up, left_of_down) = if ax.kind.winds_in() == 1 { (ax.poles[0], ax.poles[1]) } else { (ax.poles[1], ax.poles[0]) };
            if let ([_], [], None) | ([], [_], None) = (up.as_slice(), down.as_slice(), if down.is_empty() { left_of_up } else { left_of_down }) {
                unclosed.push(step);
                fi += 1;
                continue;
            }
            match (up.as_slice(), down.as_slice()) {
                ([l], []) => self.pole_seam(fi, *l, &ax, left_of_up, &eval)?,
                ([], [l]) => self.pole_seam(fi, *l, &ax, left_of_down, &eval)?,
                ([a], [b]) => self.band_seam(fi, *a, *b, &ax, &eval, &mut splits)?,
                _ => {
                    self.split_multi_band(fi, &up, &down, &ax, periods, &eval, shells)?;
                    split_faces += 1;
                    // Re-process `fi` (now a single band or cap); the newly pushed faces are visited later.
                    continue;
                }
            }
            added += 1;
            self.stated_seams += usize::from(stated);
            fi += 1;
        }
        Ok((added, split_faces))
    }

    /// The rims of the one band that two loops winding alike can bound, the one at the lower
    /// across-seam parameter first: `None` unless they are the face's only loops, the surface
    /// closes in the direction they wind in alone (on a torus two rims bound a band on either
    /// side), and they are apart. The winding walk has already counted one turn over each complete
    /// bound, so rims that nowhere meet have one region between them, and one of the two is
    /// written the wrong way round.
    ///
    /// On a cylinder, cone or sphere the rims are ordered by their certified height ranges along
    /// the axis, the whole span of every edge with its tolerance. On a revolution or a spline
    /// they are ordered by their sampled ranges ([`Self::loop_across_range`]), and what lies
    /// between the samples is held off by a proof that no edges of the two come within their
    /// tolerances of each other.
    fn band_rims(&self, face: &super::FaceB, ax: &Axis, [a, b]: [usize; 2], periods: [Option<f64>; 2], eval: &SurfaceEval) -> R<Option<[usize; 2]>> {
        let across = 1 - ax.kind.winds_in();
        if face.loops.len() != 2 || periods.get(across).copied().flatten().is_some() {
            return Ok(None);
        }
        let (Some(a_bound @ Bound::Edges(a_uses)), Some(b_bound @ Bound::Edges(b_uses))) = (face.loops.get(a), face.loops.get(b)) else {
            return Ok(None);
        };
        let edges = |uses: &[(u32, bool)]| -> Option<Vec<(&BCurve, [f64; 2], f64)>> {
            uses.iter()
                .map(|&(edge, _)| {
                    let edge = self.edges.get(edge as usize)?;
                    Some((&edge.curve, edge.interval, self.tol.max(edge.tolerance).max(edge.pcurve_tolerance)))
                })
                .collect()
        };
        let (Some(a_edges), Some(b_edges)) = (edges(a_uses), edges(b_uses)) else { return Ok(None) };
        let (a_range, b_range) = if matches!(face.surface, BSurface::Cylinder { .. } | BSurface::Cone { .. } | BSurface::Sphere { .. }) {
            let height = |edges: &[(&BCurve, [f64; 2], f64)]| -> Option<[f64; 2]> {
                let mut height: Option<Ivl> = None;
                for &(curve, interval, reach) in edges {
                    let range = crate::kernel::curve_axis_range(curve, interval, ax.origin, ax.z)? + Ivl::new(-reach, reach);
                    if !range.is_finite() {
                        return None;
                    }
                    height = Some(height.map_or(range, |h| h.hull(range)));
                }
                height.map(|h| [h.lo, h.hi])
            };
            (height(&a_edges), height(&b_edges))
        } else {
            let poles: Vec<Vec3> = ax.poles.iter().flatten().copied().collect();
            let range = |bound: &Bound| self.loop_across_range(bound, ax, across, periods, eval, &poles);
            let ranges = (range(a_bound)?, range(b_bound)?);
            if !crate::kernel::curves_apart(&a_edges, &b_edges)? {
                return Ok(None);
            }
            ranges
        };
        Ok(match (a_range, b_range) {
            (Some([_, a_hi]), Some([b_lo, _])) if a_hi < b_lo => Some([a, b]),
            (Some([a_lo, _]), Some([_, b_hi])) if b_hi < a_lo => Some([b, a]),
            _ => None,
        })
    }

    /// Split face `fi`, whose loops wind around its periodic surface more than once (e.g. both
    /// lands of a grooved shaft written as one cylinder face with four full-turn circle loops),
    /// into one face per disjoint band or pole cap. Each winding loop is measured in the
    /// across-seam parameter (`v` when loops wind in `u`, `u` when they wind in `v`), sorted, and
    /// paired with the loop bounding the same band on the face's interior side; non-winding loops
    /// (cutouts, pole vertex loops) are assigned to the unique piece whose parameter range
    /// strictly contains them. Overlapping, mis-ordered, unpaired, or ambiguous layouts are
    /// refused.
    fn split_multi_band(
        &mut self,
        fi: usize,
        up: &[usize],
        down: &[usize],
        ax: &Axis,
        periods: [Option<f64>; 2],
        eval: &SurfaceEval,
        shells: &mut [Vec<(u32, bool)>],
    ) -> R<()> {
        let face = self.faces.get(fi).ok_or("face reference")?;
        let step = face.origin;
        let refuse = || format!("face #{step}: {}", unsupported("a face with several loops around its axis"));
        let d = ax.kind.winds_in();
        let across = 1 - d;
        let period_across = periods.get(across).copied().flatten();
        let poles: Vec<Vec3> = ax.poles.iter().flatten().copied().collect();

        struct WindingLoop {
            li: usize,
            /// +1 when the face lies toward higher `across`, −1 when toward lower `across`.
            side: i8,
            lo: f64,
            hi: f64,
        }
        struct BandPiece {
            winding: Vec<usize>,
            lo: f64,
            hi: f64,
            other: Vec<usize>,
        }

        let mut is_winding = vec![false; face.loops.len()];
        let mut wloops = Vec::new();
        let (up_side, down_side): (i8, i8) = if d == 0 { (1, -1) } else { (-1, 1) };
        for (list, side) in [(up, up_side), (down, down_side)] {
            for &li in list {
                let bound = face.loops.get(li).ok_or("loop reference")?;
                let Some([lo, hi]) = self.loop_across_range(bound, ax, across, periods, eval, &poles)? else {
                    return Err(refuse());
                };
                if let Some(slot) = is_winding.get_mut(li) {
                    *slot = true;
                }
                wloops.push(WindingLoop { li, side, lo, hi });
            }
        }
        wloops.sort_by(|a, b| a.lo.total_cmp(&b.lo).then(a.hi.total_cmp(&b.hi)).then(a.li.cmp(&b.li)));

        let mut pieces: Vec<BandPiece> = Vec::new();
        if let Some(per) = period_across {
            let n = wloops.len();
            if n < 4 || !n.is_multiple_of(2) {
                return Err(refuse());
            }
            for w in wloops.windows(2) {
                if let [a, b] = w
                    && !(a.hi < b.lo)
                {
                    return Err(refuse());
                }
            }
            let (Some(first), Some(last)) = (wloops.first(), wloops.last()) else {
                return Err(refuse());
            };
            if !(last.hi < first.lo + per) {
                return Err(refuse());
            }
            // Each positive-side rim starts a band whose other rim is its next neighbour.
            // The final rim's neighbour is the first rim lifted by one period.
            for (a, b) in wloops.iter().zip(wloops.iter().cycle().skip(1)) {
                if a.side != -b.side {
                    return Err(refuse());
                }
                if a.side == 1 {
                    let band_hi = if b.lo < a.lo { b.hi + per } else { b.hi };
                    pieces.push(BandPiece { winding: vec![a.li, b.li], lo: a.lo, hi: band_hi, other: Vec::new() });
                }
            }
        } else {
            for w in wloops.windows(2) {
                if let [a, b] = w
                    && !(a.hi < b.lo)
                {
                    return Err(refuse());
                }
            }
            let mut i = 0;
            if let Some(first) = wloops.first()
                && first.side == -1
            {
                if ax.poles[0].is_none() {
                    return Err(refuse());
                }
                pieces.push(BandPiece { winding: vec![first.li], lo: f64::NEG_INFINITY, hi: first.hi, other: Vec::new() });
                i = 1;
            }
            while let Some(a) = wloops.get(i) {
                if a.side != 1 {
                    return Err(refuse());
                }
                if let Some(b) = wloops.get(i + 1) {
                    if b.side != -1 {
                        return Err(refuse());
                    }
                    pieces.push(BandPiece { winding: vec![a.li, b.li], lo: a.lo, hi: b.hi, other: Vec::new() });
                    i += 2;
                } else {
                    if ax.poles[1].is_none() {
                        return Err(refuse());
                    }
                    pieces.push(BandPiece { winding: vec![a.li], lo: a.lo, hi: f64::INFINITY, other: Vec::new() });
                    i += 1;
                }
            }
        }

        if pieces.len() < 2 {
            return Err(refuse());
        }

        // Assign each non-winding loop (inner hole or pole vertex) to the unique piece containing it.
        for (li, bound) in face.loops.iter().enumerate() {
            if is_winding.get(li).copied().unwrap_or(false) {
                continue;
            }
            let Some([h_lo, h_hi]) = self.loop_across_range(bound, ax, across, periods, eval, &poles)? else {
                return Err(refuse());
            };
            let mut matched: Option<usize> = None;
            for (pi, piece) in pieces.iter().enumerate() {
                let inside = if h_lo == f64::NEG_INFINITY && h_hi == f64::NEG_INFINITY {
                    piece.lo == f64::NEG_INFINITY
                } else if h_lo == f64::INFINITY && h_hi == f64::INFINITY {
                    piece.hi == f64::INFINITY
                } else if let Some(per) = period_across {
                    (piece.lo < h_lo && h_hi < piece.hi) || (piece.lo < h_lo + per && h_hi + per < piece.hi)
                } else {
                    piece.lo < h_lo && h_hi < piece.hi
                };
                if inside {
                    if matched.is_some() {
                        return Err(refuse());
                    }
                    matched = Some(pi);
                }
            }
            let Some(pi) = matched else {
                return Err(refuse());
            };
            if let Some(piece) = pieces.get_mut(pi) {
                piece.other.push(li);
            }
        }

        let (origin, surface, forward, orig_loops) = (face.origin, face.surface.clone(), face.forward, face.loops.clone());
        let mut built: Vec<super::FaceB> = Vec::new();
        for piece in pieces {
            let mut loops = Vec::new();
            for &li in piece.winding.iter().chain(&piece.other) {
                loops.push(orig_loops.get(li).cloned().ok_or("loop reference")?);
            }
            built.push(super::FaceB {
                origin,
                surface: surface.clone(),
                loops,
                outer: Some(0),
                forward,
                extent: None,
                sided: false,
                given: None,
                closed: false,
                one_way: None,
            });
        }
        let mut iter = built.into_iter();
        let Some(first_face) = iter.next() else {
            return Err(refuse());
        };
        if let Some(slot) = self.faces.get_mut(fi) {
            *slot = first_face;
        }
        let mut new_faces: Vec<u32> = Vec::new();
        for extra in iter {
            let nf = index(self.faces.len())?;
            self.faces.push(extra);
            new_faces.push(nf);
        }
        let target = index(fi)?;
        for shell in shells.iter_mut() {
            if !shell.iter().any(|&(f, _)| f == target) {
                continue;
            }
            let mut out = Vec::new();
            for &(f, fwd) in shell.iter() {
                out.push((f, fwd));
                if f == target {
                    for &nf in &new_faces {
                        out.push((nf, fwd));
                    }
                }
            }
            *shell = out;
        }
        Ok(())
    }

    /// The `[lo, hi]` range of `bound` in the surface's across-seam parameter `across` (`1` for
    /// loops winding in `u`, `0` for loops winding in `v`). For a periodic `across` parameter
    /// (`periods[across] = Some(p)`), samples are unwrapped along the loop and shifted so `lo`
    /// lies in `[0, p)` (returning `None` if the loop spans a full period or more). A vertex loop
    /// at `ax.poles[0]` returns `(-∞, -∞)` and one at `ax.poles[1]` returns `(+∞, +∞)`.
    fn loop_across_range(
        &self,
        bound: &Bound,
        ax: &Axis,
        across: usize,
        periods: [Option<f64>; 2],
        eval: &SurfaceEval,
        poles: &[Vec3],
    ) -> R<Option<[f64; 2]>> {
        let period_across = periods.get(across).copied().flatten();
        match bound {
            Bound::Vertex(v) => {
                let x = self.vertices.get(*v as usize).ok_or("vertex reference")?;
                let p = Vec3::from(x.point);
                let reach = self.tol.max(x.tolerance);
                if period_across.is_none() {
                    if ax.poles[0].is_some_and(|q| p.dist(q) <= reach) {
                        return Ok(Some([f64::NEG_INFINITY, f64::NEG_INFINITY]));
                    }
                    if ax.poles[1].is_some_and(|q| p.dist(q) <= reach) {
                        return Ok(Some([f64::INFINITY, f64::INFINITY]));
                    }
                }
                let Some(q) = eval.project(p, None, f64::INFINITY) else { return Ok(None) };
                let Some(&val) = q.get(across) else { return Ok(None) };
                if !val.is_finite() {
                    return Ok(None);
                }
                let val = period_across.map_or(val, |per| val.rem_euclid(per));
                Ok(Some([val, val]))
            }
            Bound::Edges(es) => {
                if es.is_empty() {
                    return Ok(None);
                }
                let starts = Starts::default();
                let mut last: Option<[f64; 2]> = None;
                let mut last_across: Option<f64> = None;
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                let step_size = |a: [f64; 2], b: [f64; 2]| -> f64 {
                    let mut best = 0.0f64;
                    for ((&x, &y), per) in a.iter().zip(b.iter()).zip(periods) {
                        let d = match per {
                            Some(p) => (wrap_by(y - x, p) / p).abs(),
                            None => (y - x).abs(),
                        };
                        best = best.max(d);
                    }
                    best
                };
                for &(e, forward) in es {
                    let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                    let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                    let reach = self.tol.max(edge.tolerance);
                    let mut at = angle_samples(&edge.curve, edge.interval);
                    if !forward {
                        at.reverse();
                    }
                    for t in at {
                        let p = c.point(t).ok_or("edge point")?;
                        if poles.iter().any(|q| p.dist(*q) <= reach) {
                            continue;
                        }
                        let off = |q: Option<[f64; 2]>| q.and_then(|q| eval.point(q).map(|pt| (q, pt.dist(p))));
                        let candidates: Vec<([f64; 2], f64)> =
                            [off(eval.project(p, last, f64::INFINITY)), off(eval.project_with(&starts, p, None, f64::INFINITY))]
                                .into_iter()
                                .flatten()
                                .collect();
                        let within = candidates.iter().filter(|c| c.1 <= reach);
                        let pick = match last {
                            Some(l) => within.min_by(|x, y| step_size(l, x.0).total_cmp(&step_size(l, y.0))),
                            None => within.min_by(|x, y| x.1.total_cmp(&y.1)),
                        }
                        .or_else(|| candidates.iter().min_by(|x, y| x.1.total_cmp(&y.1)));
                        let Some(&(q, _)) = pick else { return Ok(None) };
                        let Some(&raw) = q.get(across) else { return Ok(None) };
                        if !raw.is_finite() {
                            return Ok(None);
                        }
                        let val = match period_across {
                            Some(per) => last_across.map_or_else(|| raw.rem_euclid(per), |prev| prev + wrap_by(raw - prev, per)),
                            None => raw,
                        };
                        lo = lo.min(val);
                        hi = hi.max(val);
                        last = Some(q);
                        last_across = Some(val);
                    }
                }
                if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
                    return Ok(None);
                }
                if let Some(per) = period_across {
                    if !(hi - lo < per) {
                        return Ok(None);
                    }
                    let lo_mod = lo.rem_euclid(per);
                    return Ok(Some([lo_mod, lo_mod + (hi - lo)]));
                }
                Ok(Some([lo, hi]))
            }
        }
    }

    /// Split every edge that passes through a pole of a face it bounds (a sphere's, a revolved
    /// face's on its axis) inside its interval: a great circle from the equator over the pole to a
    /// vertex just past it. On the face's parameters the pole is a line, along which the edge's
    /// pcurve would have to jump half a turn; split there, the jump is at a vertex on the pole,
    /// where a loop may run along the pole's line. Both pieces of a split edge are looked at again:
    /// a great circle through both poles (a hemisphere's rim on a sphere whose axis lies in the
    /// rim's plane) is split at each, the second pole lying on the piece the first split made.
    /// Returns how many splits were made.
    pub(crate) fn split_at_poles(&mut self) -> R<usize> {
        let mut splits = 0;
        for fi in 0..self.faces.len() {
            let Some(face) = self.faces.get(fi) else { continue };
            let Some(ax) = axis(&face.surface) else { continue };
            let poles: Vec<Vec3> = ax.poles.iter().flatten().copied().collect();
            if poles.is_empty() {
                continue;
            }
            let mut edges: Vec<u32> =
                face.loops.iter().filter_map(|l| if let Bound::Edges(es) = l { Some(es) } else { None }).flatten().map(|u| u.0).collect();
            edges.sort_unstable();
            edges.dedup();
            for e in edges {
                // The pieces still to look at: the edge, then each piece a split leaves.
                let mut pieces = vec![e];
                while let Some(piece) = pieces.pop() {
                    for pole in &poles {
                        let Some(t) = self.through_at(piece, *pole)? else { continue };
                        splits += 1;
                        if splits > MAX_SPLITS {
                            return Err(format!("more than {MAX_SPLITS} edges split at poles"));
                        }
                        // `split_edge` keeps the part before `t` as `piece` and appends the rest.
                        let rest = index(self.edges.len())?;
                        let v = self.split_edge(piece, t)?;
                        // The new vertex is the pole, as the face's parameters have it.
                        if let Some(x) = self.vertices.get_mut(v as usize) {
                            let gap = Vec3::from(x.point).dist(*pole);
                            if !(gap <= super::MAX_TOLERANCE) {
                                return Err(format!("a vertex lies {gap} mm off a pole"));
                            }
                            x.point = arr(*pole);
                            x.tolerance = x.tolerance.max(super::vertex_cover(gap, 0.0));
                        }
                        // Either piece may pass through another pole; neither through this one,
                        // which is now an end of both (`through_at` takes no pole at an end).
                        pieces.extend([rest, piece]);
                        break;
                    }
                }
            }
        }
        Ok(splits)
    }

    /// Where edge `e` passes through `pole` inside its interval (within the tolerance, away from
    /// its ends), if it does: its nearest point to the pole, refined by golden-section search.
    fn through_at(&self, e: u32, pole: Vec3) -> R<Option<f64>> {
        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
        let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
        let [lo, hi] = edge.interval;
        let reach = self.tol.max(edge.tolerance);
        let d = |t: f64| c.point(t).map_or(f64::INFINITY, |p| p.dist(pole));
        let step = (hi - lo) / SAMPLES as f64;
        let k = (0..=SAMPLES).min_by(|&i, &j| d(lo + step * i as f64).total_cmp(&d(lo + step * j as f64))).unwrap_or(0);
        let (mut a, mut b) = (lo + step * k.saturating_sub(1) as f64, (lo + step * (k + 1) as f64).min(hi));
        let g = 0.5 * (5f64.sqrt() - 1.0);
        for _ in 0..100 {
            let (x, y) = (b - g * (b - a), a + g * (b - a));
            if d(x) < d(y) {
                b = y;
            } else {
                a = x;
            }
        }
        let t = 0.5 * (a + b);
        let ends = [lo, hi].map(|s| c.point(s).map_or(0.0, |p| p.dist(pole)));
        Ok((d(t) <= reach && ends.iter().all(|x| *x > reach) && t > lo && t < hi).then_some(t))
    }

    /// Turns (in u, in v) a loop makes around a periodic surface. Points on one of the surface's
    /// `poles` are passed over: every angle round the axis is the pole, so the parameter found
    /// there is any, and a loop running in to the pole and out again turned as the points either
    /// side of it say (a cap split along a meridian, one half's loop from the rim to the pole and
    /// back, does not wind round the axis).
    ///
    /// Each point is taken on the surface by [`Turns::step`], from two candidates: the point found
    /// from the last point's parameters and the one found by searching the whole surface. A
    /// search from the last point alone can settle on another part of the surface, near the
    /// point but not under it (a fit-point spline's wiggles millimetres away), and a loop with its
    /// seam would count a turn it does not make.
    fn winding(&self, eval: &SurfaceEval, es: &[(u32, bool)], periods: [Option<f64>; 2], poles: &[Vec3]) -> R<[i64; 2]> {
        let mut turns = Turns::new(periods);
        let starts = Starts::default();
        // Whether the loop's start was taken both as its first sample and as its last.
        let mut closed = true;
        for (i, &(e, forward)) in es.iter().enumerate() {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
            let reach = self.tol.max(edge.tolerance);
            let mut at = angle_samples(&edge.curve, edge.interval);
            if !forward {
                at.reverse();
            }
            let n = at.len() - 1;
            for (k, t) in at.into_iter().enumerate() {
                let end = (i == 0 && k == 0) || (i + 1 == es.len() && k == n);
                let p = c.point(t).ok_or("edge point")?;
                if poles.iter().any(|q| p.dist(*q) <= reach) {
                    closed &= !end;
                    continue;
                }
                let off = |q: Option<[f64; 2]>| q.and_then(|q| eval.point(q).map(|s| (q, s.dist(p))));
                let from_last = off(eval.project(p, turns.last, f64::INFINITY));
                let searched = off(eval.project_with(&starts, p, None, f64::INFINITY));
                let taken = turns.step(&[from_last, searched].into_iter().flatten().collect::<Vec<_>>(), reach);
                closed &= taken || !end;
            }
        }
        if closed {
            turns.close();
        }
        Ok(turns.count())
    }

    /// A vertex of the loop is on one of the axis's poles (within its tolerance).
    fn through_pole(&self, es: &[(u32, bool)], ax: &Axis) -> bool {
        es.iter().any(|&u| {
            self.start(u)
                .ok()
                .and_then(|v| self.vertices.get(v as usize))
                .is_some_and(|x| ax.poles.iter().flatten().any(|p| Vec3::from(x.point).dist(*p) <= self.tol.max(x.tolerance)))
        })
    }

    /// The vertex where use `k` of a loop starts.
    fn start(&self, (e, forward): (u32, bool)) -> R<u32> {
        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
        Ok(if forward { edge.vertices[0] } else { edge.vertices[1] })
    }

    fn vpoint(&self, v: u32) -> R<Vec3> {
        self.vertices.get(v as usize).map(|v| Vec3::from(v.point)).ok_or_else(|| "vertex reference".to_string())
    }

    /// Edge loop `li` of face `fi`, rotated to start at its use `k`.
    fn rotated(&self, fi: usize, li: usize, k: usize) -> R<Vec<(u32, bool)>> {
        let Some(Bound::Edges(es)) = self.faces.get(fi).and_then(|f| f.loops.get(li)) else { return Err("loop reference".into()) };
        Ok(es.iter().skip(k).chain(es.iter().take(k)).copied().collect())
    }

    /// A seam edge from vertex `a` to vertex `b` on the surface: a ruling line, a meridian arc
    /// of a sphere, or a revolution's profile turned to their angle. Returns the edge and
    /// whether it runs from `a` to `b`. With `pole`, `b` is the surface's pole there (a vertex
    /// within its tolerance of it): the seam ends on the pole itself, where every ruling or
    /// meridian meets, and [`Self::new_edge`] raises `b`'s tolerance to cover its gap. A seam to
    /// the point as written, a hair off the pole, would leave the surface there and swing round
    /// the axis as it neared it.
    fn seam_edge(&mut self, a: u32, b: u32, ax: &Axis, eval: &SurfaceEval, check: bool, pole: Option<Vec3>) -> R<(u32, bool)> {
        let pa = self.vpoint(a)?;
        let pb = match pole {
            Some(p) => p,
            None => self.vpoint(b)?,
        };
        if pa.dist(pb) <= self.tol {
            return Err("a seam of no length".into());
        }
        let (curve, interval, along) = match &ax.kind {
            Kind::Ruled => (BCurve::Line { start: arr(pa), end: arr(pb) }, [0.0, 1.0], true),
            Kind::Sphere(r) => {
                // The sphere's own meridian through the end further from the axis: angle 0 on the
                // equator, π/2 at the upper pole, so its angle is the surface's latitude and its
                // quarters the surface's. Its frame is unit and square to rounding, as the
                // record's check asks ([`crate::kernel::square_frame`]): one projection off the
                // axis leaves along it the rounding of the whole offset, which a short remainder
                // (an end near a pole) makes many ulps of its direction.
                let (da, db) = (pa - ax.origin, pb - ax.origin);
                let (ra, rb) = (da - ax.z * da.dot(ax.z), db - ax.z * db.dot(ax.z));
                let (z, x) = crate::kernel::square_frame(ax.z, if ra.len() >= rb.len() { da } else { db }).ok_or("a seam along the sphere's axis")?;
                let latitude = |d: Vec3| det::atan2(d.dot(z), d.dot(x));
                let (ta, tb) = (latitude(da), latitude(db));
                if !(ta.abs() <= 0.5 * PI + 1e-9 && tb.abs() <= 0.5 * PI + 1e-9) {
                    return Err(unsupported("a seam between loops at opposite angles"));
                }
                let along = ta < tb;
                (
                    BCurve::Circle { frame: Frame { origin: arr(ax.origin), x_axis: arr(x), y_axis: arr(z) }, radius: *r },
                    if along { [ta, tb] } else { [tb, ta] },
                    along,
                )
            }
            Kind::Torus { major, minor } => {
                // The tube circle at `a`'s angle about the axis: centred on the ring there, angle
                // 0 outward and π/2 up the axis, so its angle is the surface's tube angle. The
                // seam runs from the loop the face lies above (`a`'s, running +u) up the tube to
                // `b`: the face's side of the circle, whichever half that is. Its frame is
                // unit and square to rounding, as the sphere's meridian's.
                let da = pa - ax.origin;
                let (z, x) = crate::kernel::square_frame(ax.z, da).ok_or("a torus seam on its axis")?;
                let centre = ax.origin + x * *major;
                let tube = |p: Vec3| {
                    let d = p - centre;
                    det::atan2(d.dot(z), d.dot(x))
                };
                let (ta, tb) = (tube(pa), tube(pb));
                let up = (tb - ta).rem_euclid(TAU);
                if !(up > 1e-9) {
                    return Err("a seam of no length".into());
                }
                (BCurve::Circle { frame: Frame { origin: arr(centre), x_axis: arr(x), y_axis: arr(z) }, radius: *minor }, [ta, ta + up], true)
            }
            Kind::TorusTube => {
                let (curve, back, _) = round_the_axis(pa, pb, ax)?;
                (curve, [-back, 0.0], false)
            }
            Kind::Iso { line, dir, .. } => {
                // Each vertex's parameter along the seam (a pole's from its end of that range).
                let across = 1 - dir;
                let Some((v0, v1)) = eval.domain().range.get(across).copied().flatten() else {
                    return Err("a closed spline with no range across it".into());
                };
                let v_of = |p: Vec3| -> R<f64> {
                    Ok(match ax.poles {
                        [Some(q), _] if q.dist(p) <= self.tol => v0,
                        [_, Some(q)] if q.dist(p) <= self.tol => v1,
                        _ => eval.project(p, None, f64::INFINITY).and_then(|q| q.get(across).copied()).ok_or("a seam vertex off its surface")?,
                    })
                };
                let (mut va, mut vb) = (v_of(pa)?, v_of(pb)?);
                if eval.domain().period.get(across).is_some_and(Option::is_some) {
                    // The face is on the left of the positive rim: increasing v for a rim in
                    // +u, decreasing u for one in +v. At the end of the knot range the same
                    // vertex has two parameters. Use the one on the band's side.
                    if *dir == 0 && va > vb {
                        if va == v1 {
                            va = v0;
                        } else if vb == v0 {
                            vb = v1;
                        }
                    } else if *dir == 1 && va < vb {
                        if va == v0 {
                            va = v1;
                        } else if vb == v1 {
                            vb = v0;
                        }
                    }
                    if (va < vb) != (*dir == 0) || va == vb {
                        return Err(unsupported("a spline band whose seam crosses its knot range"));
                    }
                }
                let along = va < vb;
                (line.clone(), if along { [va, vb] } else { [vb, va] }, along)
            }
            Kind::Revolved(profile) => {
                // a's angle; each vertex's profile parameter (a pole's from the profile's end).
                let qa = eval.project(pa, None, f64::INFINITY).ok_or("a seam vertex off its surface")?;
                let qb = eval.project(pb, Some(qa), f64::INFINITY).ok_or("a seam vertex off its surface")?;
                let solidcore_record::brep::Natural::Range(lo, hi) = profile.natural() else { return Err("a periodic profile".into()) };
                let vb = match ax.poles {
                    [Some(p), _] if p.dist(pb) <= self.tol => lo,
                    [_, Some(p)] if p.dist(pb) <= self.tol => hi,
                    _ => qb[1],
                };
                let curve = meridian(profile, ax.origin, ax.z, qa[0])?;
                let along = qa[1] < vb;
                (curve, if along { [qa[1], vb] } else { [vb, qa[1]] }, along)
            }
        };
        if !(interval[0] < interval[1]) {
            return Err("a degenerate seam".into());
        }
        // On the surface: its middle within the tolerance (a ruling, a meridian).
        let c = CurveEval::new(&curve).map_err(|m| m.to_string())?;
        if check {
            let m = c.point(0.5 * (interval[0] + interval[1])).ok_or("seam point")?;
            let gap = |p: Vec3| eval.project(p, None, f64::INFINITY).and_then(|q| eval.point(q)).map_or(f64::INFINITY, |s| s.dist(p));
            // As far off as its ends are, at most: a vertex on an edge the file has a little off
            // the surface (a spline rim 0.3 um off its cone, in a file stating 0.01 um) puts the
            // seam's middle off by no more, and the seam's tolerance covers it as any edge's does
            // (`measure_edges`). Vertices at different angles leave the chord between them far
            // more than that inside the surface.
            let allowed = self.tol.max(gap(pa).max(gap(pb)).min(super::MAX_TOLERANCE));
            if !(gap(m) <= allowed) {
                return Err(unsupported("a seam off its surface: loops with no vertices at one angle"));
            }
        }
        let i = self.new_edge(curve, interval, if along { [a, b] } else { [b, a] })?;
        Ok((i, along))
    }

    /// A new edge on `curve` over `interval` between `vertices`, each vertex's tolerance raised to
    /// cover its gap to the curve's end ([`super::vertex_cover`]). Refused where a gap is over
    /// [`super::MAX_TOLERANCE`].
    fn new_edge(&mut self, curve: BCurve, interval: [f64; 2], vertices: [u32; 2]) -> R<u32> {
        let c = CurveEval::new(&curve).map_err(|m| m.to_string())?;
        for (t, v) in interval.into_iter().zip(vertices) {
            let gap = c.point(t).ok_or("seam point")?.dist(self.vpoint(v)?);
            if !(gap <= super::MAX_TOLERANCE) {
                return Err(format!("a new edge's vertex lies {gap} mm off its curve"));
            }
            if let Some(x) = self.vertices.get_mut(v as usize) {
                x.tolerance = x.tolerance.max(super::vertex_cover(gap, 0.0));
            }
        }
        let i = index(self.edges.len())?;
        self.edges.push(EdgeB {
            curve,
            interval,
            vertices,
            tolerance: self.tol,
            pcurve_tolerance: self.pcurve_tolerance(),
            form: None,
            origin: None,
        });
        Ok(i)
    }

    /// Whether the loop `es` walks edges that branch like a tree out and back: each edge once each
    /// way, one after another, and no way round among them. Such a loop encloses nothing.
    pub(crate) fn walks_a_tree(&self, es: &[(u32, bool)]) -> R<bool> {
        if !super::seam_only(es) {
            return Ok(false);
        }
        let mut vertices = std::collections::HashSet::new();
        for (use_, next) in es.iter().zip(es.iter().cycle().skip(1)) {
            let end = self.end(*use_)?;
            if end != self.start(*next)? {
                return Ok(false);
            }
            vertices.insert(end);
        }
        // One connected walk: a tree has one more vertex than edges, anything with a way round
        // in it has fewer.
        Ok(vertices.len().saturating_mul(2) == es.len().saturating_add(2))
    }

    /// Leave out of each face its bounds that are slits when the face has a bound that is not one,
    /// and no other face uses the slit's edges. A slit is a loop out along edges and straight
    /// back, or out and back along edges that branch like a tree (#37222), of no (u, v) area: it
    /// lies inside the face and takes nothing from it, but the portable B-rep refuses a loop of no
    /// area, and with it the face and the solid. A branched one stays on a surface closed at both
    /// poles, where a part of it can be the surface's seam ([`Assembly::mark_seam_outer`]).
    /// Returns how many bounds were left out.
    pub(crate) fn drop_inner_slits(&mut self) -> R<usize> {
        let mut uses: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
        for face in &self.faces {
            for l in &face.loops {
                if let Bound::Edges(es) = l {
                    for (e, _) in es {
                        *uses.entry(*e).or_default() += 1;
                    }
                }
            }
        }
        let mut slits = Vec::new();
        for face in &self.faces {
            let mut of_face = Vec::new();
            for (i, l) in face.loops.iter().enumerate() {
                of_face.push(match l {
                    Bound::Edges(es) if face.outer != Some(i) && es.iter().all(|(e, _)| uses.get(e).copied() == Some(2)) => {
                        slit_path(es).is_some() || (self.walks_a_tree(es)? && !closed_at_both_poles(&face.surface)?)
                    }
                    _ => false,
                });
            }
            slits.push(of_face);
        }
        let mut dropped = 0;
        for (face, slit) in self.faces.iter_mut().zip(slits) {
            let count = slit.iter().filter(|s| **s).count();
            // A face of slits alone is a whole closed surface ([`Assembly::complete_slits`]).
            if count == 0 || count == face.loops.len() {
                continue;
            }
            // The marked outer bound keeps its place among those that stay.
            face.outer = face.outer.map(|o| o - slit.iter().take(o).filter(|s| **s).count());
            let mut at = 0;
            face.loops.retain(|_| {
                at += 1;
                !slit.get(at - 1).copied().unwrap_or(false)
            });
            dropped += count;
        }
        Ok(dropped)
    }

    /// Open each cylinder or cone face whose own seam makes its box wider than a turn, so that
    /// [`Self::add_seams`] gives it one along a ruling. A file may run a seam round the axis as well
    /// as along it: a boss's wall whose seam follows a rim's arc and then goes straight up, both edges used twice by the wall. The seam's two uses are a turn apart
    /// at every height, so a seam that goes `a` round the axis makes the loop's box a turn and `a`
    /// wide. That face goes once round its surface, but read by its box it was one that winds: it
    /// was put on the spline form a thread's flank needs, and a cone's wall to its tip was refused.
    /// (Any other surface's box is held to a turn, `crate::kernel::form::extent`.)
    ///
    /// A seam has the face on both sides, so taking it out changes neither the face nor the
    /// surface. The loops left are the face's rims (and any holes the seam ran through). A face is
    /// opened only where those leave [`Self::add_seams`] a seam it can place: two rims running
    /// opposite ways round, or one and the pole the seam ran to on the side the face is on, each
    /// rim's own box a turn wide. Any other face (a thread's, which winds whatever its seam does)
    /// stays as the file has it. An edge another face uses too is no seam. Returns how many faces
    /// were opened.
    pub(crate) fn open_bent_seams(&mut self) -> R<usize> {
        let mut users: Option<HashMap<u32, usize>> = None;
        let mut opened = 0;
        for fi in 0..self.faces.len() {
            let Some(face) = self.faces.get(fi) else { continue };
            if !matches!(face.surface, BSurface::Cylinder { .. } | BSurface::Cone { .. }) {
                continue;
            }
            let mut seams: HashSet<u32> = face.loops.iter().flat_map(|l| if let Bound::Edges(es) = l { both_ways(es) } else { Vec::new() }).collect();
            // One line on the surface is a ruling: the seam is straight already.
            let straight = |e: &u32| self.edges.get(*e as usize).is_some_and(|x| matches!(x.curve, BCurve::Line { .. }));
            if seams.is_empty() || (seams.len() == 1 && seams.iter().all(straight)) {
                continue;
            }
            if !matches!(self.face_extent(fi), Ok(Some(e)) if crate::kernel::form::winds(e)) {
                continue;
            }
            let users = users.get_or_insert_with(|| {
                let mut n: HashMap<u32, usize> = HashMap::new();
                for l in self.faces.iter().flat_map(|f| &f.loops) {
                    if let Bound::Edges(es) = l {
                        for (e, _) in es {
                            *n.entry(*e).or_default() += 1;
                        }
                    }
                }
                n
            });
            seams.retain(|e| users.get(e).copied() == Some(2));
            let Some((loops, rims)) = self.without_seams(fi, &seams)? else { continue };
            let Some(face) = self.faces.get_mut(fi) else { continue };
            let as_written = (std::mem::replace(&mut face.loops, loops), std::mem::replace(&mut face.outer, rims.first().copied()));
            if self.seam_fits(fi, &rims)? {
                opened += 1;
            } else if let Some(face) = self.faces.get_mut(fi) {
                (face.loops, face.outer) = as_written;
            }
        }
        Ok(opened)
    }

    /// The bounds of face `fi` with the edges `seams` taken out of its loops, and which of them are
    /// its rims (the one running +u first). `None` where they do not leave what
    /// [`Self::open_bent_seams`] opens a face to: two rims running opposite ways, or one and the
    /// pole the seams ran to.
    fn without_seams(&self, fi: usize, seams: &HashSet<u32>) -> R<Option<(Vec<Bound>, Vec<usize>)>> {
        let face = self.faces.get(fi).ok_or("face reference")?;
        let Some(ax) = axis(&face.surface) else { return Ok(None) };
        let at_pole = |v: u32, pole: Option<Vec3>| -> bool {
            let (Some(x), Some(p)) = (self.vertices.get(v as usize), pole) else { return false };
            Vec3::from(x.point).dist(p) <= self.tol.max(x.tolerance)
        };
        let mut loops = Vec::new();
        let mut freed = Vec::new();
        for l in &face.loops {
            let Bound::Edges(es) = l else {
                loops.push(l.clone());
                continue;
            };
            let Some(rings) = rings_without(es, seams) else { return Ok(None) };
            loops.extend(rings.into_iter().map(Bound::Edges));
            for u in es.iter().filter(|u| seams.contains(&u.0)) {
                freed.push(self.start(*u)?);
            }
        }
        let eval = SurfaceEval::new(&face.surface).map_err(|e| e.to_string())?;
        let periods = super::natural_periods(&face.surface).map(|n| n.then_some(TAU));
        let poles: Vec<Vec3> = ax.poles.iter().flatten().copied().collect();
        let (mut up, mut down) = (Vec::new(), Vec::new());
        for (li, l) in loops.iter().enumerate() {
            let Bound::Edges(es) = l else { continue };
            match self.winding(&eval, es, periods, &poles)? {
                [0, 0] => {}
                [1, 0] if !self.through_pole(es, &ax) => up.push(li),
                [-1, 0] if !self.through_pole(es, &ax) => down.push(li),
                _ => return Ok(None),
            }
        }
        // The face lies to the left of its loops: towards the upper pole from one running +u.
        let (rim, pole) = match (up.as_slice(), down.as_slice()) {
            ([a], [b]) => {
                let rims = vec![*a, *b];
                return Ok(Some((loops, rims)));
            }
            ([a], []) => (*a, ax.poles[1]),
            ([], [b]) => (*b, ax.poles[0]),
            _ => return Ok(None),
        };
        let Some(v) = freed.into_iter().find(|&v| at_pole(v, pole)) else { return Ok(None) };
        if !loops.iter().any(|l| matches!(l, Bound::Vertex(x) if at_pole(*x, pole))) {
            loops.push(Bound::Vertex(v));
        }
        Ok(Some((loops, vec![rim])))
    }

    /// Whether [`Self::add_seams`] can give face `fi`, opened by [`Self::open_bent_seams`], a seam
    /// that leaves it one turn wide: each rim goes round once by its own box, and where the face's
    /// other loops reach every angle about the axis between two rims, a seam through them is
    /// found (tried on a copy, since placing one splits edges other faces share).
    fn seam_fits(&self, fi: usize, rims: &[usize]) -> R<bool> {
        for &li in rims {
            // A flat rim has no height, so no box: it is a circle, once round.
            match self.loops_extent(fi, Some(li)) {
                Ok(None) => {}
                Ok(Some(e)) if !crate::kernel::form::winds(e) => {}
                _ => return Ok(false),
            }
        }
        let &[a, b] = rims else { return Ok(true) };
        let surface = &self.faces.get(fi).ok_or("face reference")?.surface;
        let Some(ax) = axis(surface) else { return Ok(false) };
        if self.blocked_angles(fi, a, b, &ax)?.is_none_or(|x| x.widest_clear().is_some()) {
            return Ok(true);
        }
        let eval = SurfaceEval::new(surface).map_err(|e| e.to_string())?;
        Ok(self.clone().band_seam(fi, a, b, &ax, &eval, &mut 0).is_ok())
    }

    /// Complete every face bounded by a slit alone into the whole of its surface. A slit is a
    /// loop that runs out along a chain of edges and straight back ([`slit_path`]): it encloses
    /// no (u, v) area, yet on a closed surface it bounds all of it less a cut of none (a ball
    /// whose one face is bounded by part of a meridian, out and back). Schema 4 keeps that face
    /// as the surface's whole (u, v) domain, closed by its seams, so the slit is made one: on a
    /// surface of revolution closed at both poles (a sphere, a revolution whose profile ends on
    /// its axis, a spline closed round u that collapses at both v ends), the meridian the slit
    /// lies along is run on from its ends to the poles, out and back; on a torus, the circle the
    /// slit lies along (round the tube or round the axis) is closed and the other circle through
    /// its start is the second seam. A face with other bounds beside its slit is looked at for the
    /// surface's seam ([`Assembly::mark_seam_outer`]). Returns how many faces were completed.
    pub(crate) fn complete_slits(&mut self) -> R<usize> {
        let mut completed = 0;
        for fi in 0..self.faces.len() {
            let Some(face) = self.faces.get(fi) else { continue };
            if face.loops.len() > 1 {
                self.mark_seam_outer(fi)?;
                continue;
            }
            let [Bound::Edges(es)] = face.loops.as_slice() else { continue };
            let Some(path) = slit_path(es) else { continue };
            let (step, surface) = (face.origin, face.surface.clone());
            let (merged, seated) = match &surface {
                BSurface::Torus { frame, major_radius, .. } => (self.torus_slit(&path, frame, *major_radius)?, None),
                _ => match self.closed_at_poles(&path, &surface).map_err(|why| format!("face #{step}: {why}"))? {
                    // An open surface: the slit bounds nothing, and is refused for that later.
                    None => continue,
                    Some(Some(m)) => (Some(m), None),
                    // A sphere's frame is the writer's choice (any right-handed frame about its
                    // centre is the same surface, its natural normal outward): one whose
                    // meridians miss the slit has its pole put at the slit's start instead, its x
                    // axis through the slit's middle.
                    Some(None) => match &surface {
                        BSurface::Sphere { frame, radius } => match self.seated(&path, frame, *radius)? {
                            Some(s) => (self.closed_at_poles(&path, &s)?.flatten(), Some(s)),
                            None => (None, None),
                        },
                        _ => (None, None),
                    },
                },
            };
            let merged = merged.ok_or_else(|| format!("face #{step}: {}", unsupported("a face bounded by a slit off its surface's seam lines")))?;
            let Some(face) = self.faces.get_mut(fi) else { continue };
            if let Some(s) = seated {
                face.surface = s;
                face.extent = None;
            }
            if let Some(Bound::Edges(es)) = face.loops.first_mut() {
                *es = merged;
            }
            completed += 1;
        }
        Ok(completed)
    }

    /// Make the seam of face `fi`'s surface the face's outer bound, where one of its several bounds
    /// is that seam: a slit along a meridian from pole to pole, on a surface of revolution closed
    /// at both poles (a ball with a hole in it, its seam written as a bound of its own, #34295).
    /// The seam bounds the surface's whole (u, v) domain, so it is the outer bound whichever bound
    /// the file marks, and the other loops are the face's holes. Taken for a slit inside the face
    /// it was left out ([`Self::drop_inner_slits`]), and the face became the piece cut off. Of
    /// several such slits the first that the face's other loops leave clear is the seam: no
    /// other loop reaches its angle about the axis, decided on the angles the loops' Bézier pieces
    /// reach, widened by their rounding and the tolerance ([`Perpendicular::pieces`], as
    /// [`Self::blocked_angles`] decides a seam). A loop that winds round the axis reaches every
    /// angle. Where a loop reaches every such slit, the face is left as it is. On such a surface
    /// any other slit the file marks as the outer bound loses the mark.
    fn mark_seam_outer(&mut self, fi: usize) -> R<()> {
        let Some(face) = self.faces.get(fi) else { return Ok(()) };
        let slits: Vec<(usize, Vec<(u32, bool)>)> = face
            .loops
            .iter()
            .enumerate()
            .filter_map(|(li, l)| match l {
                Bound::Edges(es) => slit_path(es).map(|path| (li, path)),
                Bound::Vertex(_) => None,
            })
            .collect();
        if slits.is_empty() {
            return Ok(());
        }
        let step = face.origin;
        let eval = SurfaceEval::new(&face.surface).map_err(|e| e.to_string())?;
        let found = axis(&face.surface).map_or_else(|| spline_axis(&face.surface, &eval), |ax| Ok(Some(ax)));
        let Some(ax) = found.map_err(|why| format!("face #{step}: {why}"))?.filter(|ax| ax.kind.winds_in() == 0) else { return Ok(()) };
        let [Some(south), Some(north)] = ax.poles else { return Ok(()) };
        if south.dist(north) <= self.tol {
            return Ok(());
        }
        // The angles about the axis the face's other loops reach.
        let frame = Perpendicular::new(&ax);
        let is_slit = |li: usize| slits.iter().any(|(s, _)| *s == li);
        let mut arcs = Vec::new();
        for (li, l) in face.loops.iter().enumerate() {
            match l {
                Bound::Edges(_) if is_slit(li) => {}
                Bound::Edges(es) => {
                    for &(e, _) in es {
                        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                        arcs.extend(frame.pieces(&edge.curve, edge.interval, self.tol).iter().map(Piece::blocked));
                    }
                }
                Bound::Vertex(v) => {
                    // A vertex loop at a pole is on every meridian and crosses none.
                    let x = self.vertices.get(*v as usize).ok_or("vertex reference")?;
                    if !ax.poles.iter().flatten().any(|p| Vec3::from(x.point).dist(*p) <= self.tol.max(x.tolerance)) {
                        arcs.push(frame.point_arc(self.vpoint(*v)?, self.tol));
                    }
                }
            }
        }
        let blocked = Blocked { arcs };
        let (mut seam, mut meridians) = (None, false);
        for (li, path) in &slits {
            let (Some(&first), Some(&last)) = (path.first(), path.last()) else { continue };
            let (a, b) = (self.start(first)?, self.end(last)?);
            let ends = (self.at(a, south)? && self.at(b, north)?) || (self.at(a, north)? && self.at(b, south)?);
            if ends
                && let Some(u) = self.meridian_of(path, &ax, &eval)?
                && self.on_meridian_at(path, &ax, &eval, u)?
            {
                meridians = true;
                // Its angle, at the middle of its edge farthest from the axis.
                let mut far: Option<(f64, Vec3)> = None;
                for &(e, _) in path {
                    let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                    let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                    let p = c.point(0.5 * (edge.interval[0] + edge.interval[1])).ok_or("edge point")?;
                    let off = (p - ax.origin).cross(ax.z).len();
                    if far.is_none_or(|(d, _)| off > d) {
                        far = Some((off, p));
                    }
                }
                if let Some((_, p)) = far
                    && blocked.clear(frame.angle(p))
                {
                    seam = Some(*li);
                    break;
                }
            }
        }
        if meridians && seam.is_none() {
            // Every slit along a meridian from pole to pole has a loop at its angle.
            return Ok(());
        }
        let Some(seam) = seam else {
            // A slit that is not the seam encloses nothing: it is no outer bound of a face that has
            // an edge loop beside it, whatever the file says, and marked so it was kept and refused
            // the face.
            if let Some(face) = self.faces.get_mut(fi)
                && face.outer.is_some_and(is_slit)
                && face.loops.iter().enumerate().any(|(li, l)| matches!(l, Bound::Edges(_)) && !is_slit(li))
            {
                face.outer = None;
            }
            return Ok(());
        };
        if let Some(face) = self.faces.get_mut(fi) {
            face.outer = Some(seam);
        }
        Ok(())
    }

    /// Complete every face on a torus that is the outside of its loops into the torus less what
    /// they enclose (#17930). A loop runs counter-clockwise about the face's normal round the
    /// region it bounds; on a torus, which is closed both ways, a loop that winds round neither
    /// way (it encloses a patch) and runs clockwise bounds all the rest of the torus. A full
    /// torus written as two faces sharing one loop, a patch and the rest round it, has the
    /// rest so: read as the patch turned over, the solid came in with both faces on the patch
    /// and no volume. Turning such a face over is still right where the file has its loop the
    /// wrong way round, so a face is completed only where a face it shares an edge with lies on
    /// a torus facing the same way, or settles the loop's way round, and runs the edges they
    /// share against it, while no face beside it runs one the same way
    /// ([`Self::patch_beside`]): then the patch is that face's, and this one is the rest. That
    /// torus may be another: two rings joined into one body are each the torus less the disc of
    /// it inside the other (#20550). The face gets the torus's two seams (a circle round the axis and one round the
    /// tube, through a new vertex, in the middle of the widest stretches of longitude and tube
    /// angle its loops keep clear of, where its torus is turned to start) as its outer bound,
    /// and its loops become its holes. A face on a sphere is completed the same way
    /// ([`Self::complete_sphere_outside`]), unless it has the sphere's seam already
    /// ([`Self::turn_sphere_to_its_seam`]), and one the file bounds by a vertex loop at its pole
    /// and by holes' rims gets the sphere's seam as its outer bound
    /// ([`Self::complete_sphere_round_holes`]), as one with a slit in it does
    /// ([`Self::complete_sphere_round_slit`]). So is a face on a surface of revolution closed at both
    /// poles ([`Self::complete_revolved_outside`]). `shells` are the solid's shells, each face with
    /// the side it takes in its shell. Returns how many faces were completed.
    pub(crate) fn complete_outsides(&mut self, shells: &[Vec<(u32, bool)>]) -> R<usize> {
        let mut completed = 0;
        // Each face's side in its shell, where an oriented face takes the other one.
        let sides: HashMap<usize, bool> = shells.iter().flatten().map(|&(f, side)| (f as usize, side)).collect();
        let sides = &sides;
        let users = self.edge_users();
        for fi in 0..self.faces.len() {
            let Some(face) = self.faces.get(fi) else { continue };
            if let BSurface::Sphere { frame, radius } = face.surface.clone() {
                if !self.turn_sphere_to_its_seam(fi, &frame, radius)? && self.complete_sphere_outside(fi, &frame, radius, &users, sides)? {
                    completed += 1;
                }
                continue;
            }
            if matches!(face.surface, BSurface::PlacedRevolution { .. }) {
                if self.complete_revolved_outside(fi, &users, sides)? {
                    completed += 1;
                }
                continue;
            }
            let BSurface::Torus { frame, major_radius, minor_radius, tube_start } = face.surface.clone() else { continue };
            let Some(loops) = rims(face) else { continue };
            let o = Vec3::from(frame.origin);
            let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
            let z = x.cross(y);
            // Each loop's samples as (longitude, tube angle) about the torus, unwrapped along it.
            let angles = |p: Vec3| -> [f64; 2] {
                let d = p - o;
                let h = d.dot(z);
                let rho = (d - z * h).len();
                [det::atan2(d.dot(y), d.dot(x)), det::atan2(h, rho - major_radius)]
            };
            let mut samples: Vec<[f64; 2]> = Vec::new();
            let mut outside = true;
            for l in &loops {
                let mut path: Vec<[f64; 2]> = Vec::new();
                for &(e, forward) in l {
                    let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                    let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                    let mut at = angle_samples(&edge.curve, edge.interval);
                    if !forward {
                        at.reverse();
                    }
                    // The next edge starts where this one ends.
                    at.pop();
                    for t in at {
                        let q = angles(c.point(t).ok_or("edge point")?);
                        samples.push(q);
                        let q = match path.last() {
                            Some(l) => [l[0] + wrap(q[0] - l[0]), l[1] + wrap(q[1] - l[1])],
                            None => q,
                        };
                        path.push(q);
                    }
                }
                let (Some(first), Some(last)) = (path.first(), path.last()) else { continue };
                // Back to the start: a loop that winds round the torus doesn't enclose a patch.
                let back = [last[0] + wrap(first[0] - last[0]), last[1] + wrap(first[1] - last[1])];
                if (back[0] - first[0]).abs() > PI || (back[1] - first[1]).abs() > PI {
                    outside = false;
                    break;
                }
                // Twice the signed area in (longitude, tube angle): the torus's natural normal is
                // ∂u × ∂v, out of the tube, and the loops are kept about it.
                let mut twice = 0.0;
                for (a, b) in path.iter().zip(path.iter().skip(1).chain(std::iter::once(&back))) {
                    twice += a[0] * b[1] - b[0] * a[1];
                }
                if !(twice < 0.0) {
                    outside = false;
                    break;
                }
            }
            // The patch is a face of a torus facing the same way: this torus, or another (a union
            // of two rings is the torus of each less the part inside the other, so each face's
            // loop bounds a patch of the other's torus). Not a sphere: a sphere's face is completed
            // only beside a sphere, so a torus beside a sphere would be completed alone and the
            // pair would close as the torus less the sphere; such a pair stays refused.
            let same = |s: &BSurface| matches!(s, BSurface::Torus { .. });
            if !outside || !self.patch_beside(fi, &loops, &users, sides, same) {
                continue;
            }
            // The seams go through the middle of the widest stretch of longitude and of tube
            // angle the loops leave free (each clear of them by more than the tolerance), and
            // the torus is turned to start there, as a whole torus starts at its seams.
            let (Some(u), Some(w)) =
                (widest_free(&samples, 0, major_radius - minor_radius, self.tol), widest_free(&samples, 1, minor_radius, self.tol))
            else {
                continue;
            };
            let Some(turned) = crate::kernel::form::turned(&face.surface, u).and_then(|s| crate::kernel::form::tube_turned(&s, w - tube_start))
            else {
                continue;
            };
            let bound = self.torus_seams(&frame, major_radius, minor_radius, u, w)?;
            let Some(face) = self.faces.get_mut(fi) else { continue };
            face.surface = turned;
            face.loops.insert(0, bound);
            face.outer = Some(0);
            face.extent = None;
            completed += 1;
        }
        Ok(completed)
    }

    /// Complete a closed spline's exterior around one clockwise rim. A closed parameter and
    /// two collapsed sides have the topology of a sphere, even after an affine map has made
    /// its geometry neither a sphere nor a surface of revolution. The neighbouring faces must
    /// confirm the rim, as for an analytic sphere. Its existing pcurve construction measures
    /// the patch on a copy; a clockwise patch is a hole, not a face to turn over.
    ///
    /// The seam is an exact boundary isocurve, seated in a gap proved by the pcurves' control
    /// hulls. Pole vertices already on the rim are reused so that touching loops can be joined.
    /// No seam is added where the rim's side or a free isocurve cannot be established.
    pub(super) fn complete_spline_outsides(&mut self, shells: &[Vec<(u32, bool)>]) -> R<usize> {
        let sides: HashMap<usize, bool> = shells.iter().flatten().map(|&(f, side)| (f as usize, side)).collect();
        let users = self.edge_users();
        let mut completed = 0;
        for fi in 0..self.faces.len() {
            super::go_on()?;
            let Some(face) = self.faces.get(fi) else { continue };
            if !sides.contains_key(&fi) || !matches!(face.surface, BSurface::Spline { .. } | BSurface::RationalSpline { .. }) {
                continue;
            }
            let Some(mut loops) = edge_bounds(face) else { continue };
            // A producer may have joined the hole to its seam already. The seam's two uses
            // bound no patch; classify the actual rim, as for analytic sphere completion.
            if loops.iter().any(|l| !both_ways(l).is_empty()) {
                let Ok(Some((rings, seams, _))) = self.rings_and_seams(&loops) else { continue };
                if seams.iter().any(|e| users.get(e).is_none_or(|u| u.len() != 2 || u.iter().any(|&(g, _)| g != fi))) {
                    continue;
                }
                loops = rings;
            }
            if loops.len() != 1 {
                continue;
            }
            let Ok(eval) = SurfaceEval::new(&face.surface) else { continue };
            let dom = eval.domain();
            let d = match dom.period {
                [Some(_), None] => 0,
                [None, Some(_)] => 1,
                _ => continue,
            };
            let Some([[u0, u1], [v0, v1]]) = natural_box(&face.surface) else { continue };
            let (along, across) = if d == 0 { ([u0, u1], [v0, v1]) } else { ([v0, v1], [u0, u1]) };
            let at = |a, b| if d == 0 { [a, b] } else { [b, a] };
            let poles = across.map(|b| {
                let uv = at(along[0], b);
                let p = eval.point(uv)?;
                (eval.iso_reach(uv, d, (along[0], along[1]), p, self.tol).ok()? == Some(true)).then_some(p)
            });
            let [Some(low), Some(high)] = poles else { continue };
            if low.dist(high) <= self.tol || !self.patch_beside(fi, &loops, &users, &sides, |_| false) {
                continue;
            }
            // Ask the one pcurve implementation which patch this rim bounds. Nothing that
            // construction writes (including a turned face or raised tolerances) is retained.
            let mut patch = self.clone();
            let Some(patch_face) = patch.faces.get_mut(fi) else { continue };
            patch_face.loops = loops.iter().cloned().map(Bound::Edges).collect();
            patch_face.outer = Some(0);
            patch_face.extent = None;
            patch_face.given = None;
            let Ok((pcs, _, true, _)) = patch.face_pcurves(fi) else { continue };
            let Some(patch_face) = patch.faces.get(fi) else { continue };
            let Some(patch_loops) = edge_bounds(patch_face) else { continue };
            let measured = super::loop_areas(&patch_loops, &pcs, [false; 2], &[])
                .is_ok_and(|areas| areas.iter().all(|a| a.is_some_and(|a| a.clockwise() == Some(false))));
            if !measured {
                continue;
            }
            let Some(range) = natural_box(&patch_face.surface).and_then(|b| b.get(d).copied()) else { continue };
            let spans: Option<Vec<[f64; 2]>> = pcs.iter().flatten().map(|c| super::pcurve_span(c, d)).collect();
            let Some(spans) = spans else { continue };
            let surface = if let Some(at) = super::reseam::gap_middle_of(&spans, range) {
                let Some(surface) = super::reseam::reseamed(&patch_face.surface, d, at) else { continue };
                surface
            } else if spans.iter().all(|s| s[0] > range[0] && s[1] < range[1]) {
                patch_face.surface.clone()
            } else {
                continue;
            };
            let mut vertices = Vec::new();
            for &(e, _) in loops.iter().flatten() {
                for &v in &self.edges.get(e as usize).ok_or("edge reference")?.vertices {
                    if (self.at(v, low)? || self.at(v, high)?) && !vertices.contains(&v) {
                        vertices.push(v);
                    }
                }
            }
            // A rim through both poles needs one joined boundary, not an outer seam and a
            // hole touching it twice. It remains the existing lune/seam construction's job.
            if vertices.len() > 1 {
                continue;
            }
            let bounds: Vec<Bound> = vertices.into_iter().map(Bound::Vertex).collect();
            let edge_count = self.edges.len();
            let vertex_count = self.vertices.len();
            let Ok((mut seam, repaired)) = patch.whole_spline(&surface, &bounds) else { continue };
            seam.extend(loops.iter().cloned().map(Bound::Edges));
            if !bounds.is_empty() {
                let starts: R<Vec<Vec<u32>>> = seam
                    .iter()
                    .map(|l| match l {
                        Bound::Edges(es) => es.iter().map(|&u| patch.start(u)).collect(),
                        Bound::Vertex(_) => Err("a spline seam's edge loop".into()),
                    })
                    .collect();
                let Ok(starts) = starts else { continue };
                // At the one certified pole all longitudes name the same place. Join by the
                // existing topology walk before pcurves can mistake them for distinct places.
                let joins = super::touching::join(&starts, Some(0), &[true, true], &|_, _| true);
                let [(_, walk)] = joins.walks.as_slice() else { continue };
                let joined: Option<Vec<(u32, bool)>> = walk
                    .iter()
                    .map(|&(l, k)| match seam.get(l)? {
                        Bound::Edges(es) => es.get(k).copied(),
                        Bound::Vertex(_) => None,
                    })
                    .collect();
                let Some(joined) = joined else { continue };
                seam = vec![Bound::Edges(joined)];
            }
            // Only the new seam topology is taken, not the patch's orientation or tolerances.
            self.edges.extend(patch.edges.into_iter().skip(edge_count));
            self.vertices.extend(patch.vertices.into_iter().skip(vertex_count));
            let face = self.faces.get_mut(fi).ok_or("face reference")?;
            face.loops = seam;
            face.surface = repaired.unwrap_or(surface);
            face.outer = Some(0);
            face.extent = None;
            face.given = None;
            completed += 1;
        }
        Ok(completed)
    }

    /// The faces each edge bounds and the way each runs it, so a face's neighbours are found
    /// without a pass over all faces, or over a neighbour's own loops.
    fn edge_users(&self) -> HashMap<u32, Vec<(usize, bool)>> {
        let mut users: HashMap<u32, Vec<(usize, bool)>> = HashMap::new();
        for (fi, f) in self.faces.iter().enumerate() {
            for l in &f.loops {
                if let Bound::Edges(es) = l {
                    for (e, way) in es {
                        users.entry(*e).or_default().push((fi, *way));
                    }
                }
            }
        }
        users
    }

    /// Settle which side of its loop each face of revolution is on that passes both poles with no
    /// seam: a lune, up one meridian and down another. STEP has no edge at a pole, so the loop's
    /// way round alone says which of the two lunes between its meridians the face is. From the
    /// face alone a right file's wide lune and a narrow one written the wrong way round (its loop,
    /// or its `same_sense`) are the same, and [`Self::face_extent`] reads both as the narrow one,
    /// which turns the second over as it should be and made the first its own complement: a
    /// spline turned 4.7 rad came back as the 1.58 rad left out of it. The faces beside it tell
    /// them apart, as they do a torus's or a sphere's outside ([`Self::complete_outsides`]): the
    /// face is taken as its loop says where every flat face and every other part of its surface
    /// that shares an edge of the loop agrees ([`Self::lune_confirmed`]), at least one of them a
    /// flat through the axis or such a part. Every other lune stays as it was read. Returns how
    /// many were settled; a narrow lune written right is among them, and reads the same.
    pub(crate) fn settle_lunes(&mut self, shells: &[Vec<(u32, bool)>], kind: super::Kind) -> R<usize> {
        let mut beside = None;
        let mut settled = 0;
        for (si, shell) in shells.iter().enumerate() {
            // A void's shell is written facing either way (#3730), so its sides say nothing of
            // which way it faces; an outer shell's faces out of the material.
            let cavity = si > 0 && !matches!(kind, super::Kind::Model);
            let mut sides: Option<HashMap<usize, bool>> = None;
            for &(f, _) in shell {
                let fi = f as usize;
                let Some(face) = self.faces.get(fi) else { continue };
                let Some(ax) = axis(&face.surface) else { continue };
                let (Kind::Revolved(_), [Some(low), Some(high)]) = (&ax.kind, ax.poles) else { continue };
                let mut lune = None;
                for l in &face.loops {
                    let Bound::Edges(es) = l else { continue };
                    let (mut at_low, mut at_high) = (false, false);
                    for u in es {
                        let v = self.start(*u)?;
                        at_low |= self.at(v, low)?;
                        at_high |= self.at(v, high)?;
                    }
                    if !(at_low && at_high) {
                        continue;
                    }
                    // A loop that runs an edge twice has a seam.
                    let mut run = HashSet::with_capacity(es.len());
                    if es.iter().all(|(e, _)| run.insert(*e)) {
                        lune = Some(es.clone());
                    }
                }
                let Some(lune) = lune else { continue };
                let beside = beside.get_or_insert_with(|| Beside { users: self.edge_users(), flats: HashMap::new(), settled: HashMap::new() });
                let sides = sides.get_or_insert_with(|| shell.iter().map(|&(g, s)| (g as usize, s)).collect());
                // The answer only decides how the face is read: where it can't be had (a curve
                // that can't be evaluated) nothing is settled, and the import goes on.
                if self.lune_confirmed(fi, &lune, &ax, beside, sides, cavity).unwrap_or(false)
                    && let Some(face) = self.faces.get_mut(fi)
                {
                    face.sided = true;
                    face.extent = None;
                    settled += 1;
                }
            }
        }
        Ok(settled)
    }

    /// The faces beside `lune`, the loop of face `fi` past both poles of its surface about `ax`,
    /// agree that it runs the right way round; `sides` is each face's side in their shell. Two
    /// faces of a closed shell run an edge they share against each other. So each flat face
    /// beside it ([`flat`], a flat spline too) must run every shared edge against it, its own loops being right
    /// ([`Self::plane_settled`]), and so must each other part of the same surface, facing the
    /// same way. One that does not disagrees, and nothing is confirmed. A neighbour on any
    /// other surface has no way round that is certain, and says nothing.
    ///
    /// That settles the loop, not the face's `same_sense`, which turns the lune into the other
    /// one as well. A flat through the axis settles that: where it lies between the lune and the
    /// axis, the normal of an outer shell's lune points away from the axis, or the shell is inside
    /// out there. A flat on the lune's far side (a boss against two walls) allows either, as does
    /// a `cavity`'s shell, which may face either way, and the file's `same_sense` stands.
    fn lune_confirmed(&self, fi: usize, lune: &[(u32, bool)], ax: &Axis, beside: &mut Beside, sides: &HashMap<usize, bool>, cavity: bool) -> R<bool> {
        let (Some(face), Some(&side), [Some(low), Some(high)]) = (self.faces.get(fi), sides.get(&fi), ax.poles) else { return Ok(false) };
        let surface = SurfaceEval::new(&face.surface)?;
        let mut confirmed = false;
        // Each flat beside the lune, with the edges they share and the way the flat runs them.
        let mut flats: BTreeMap<usize, Vec<(u32, bool)>> = BTreeMap::new();
        // Whether each neighbour is another part of the lune's surface, compared once.
        let mut parts: HashMap<usize, bool> = HashMap::new();
        for &(e, way) in lune {
            for &(gi, theirs_way) in beside.users.get(&e).into_iter().flatten().filter(|u| u.0 != fi) {
                let (Some(g), Some(&theirs)) = (self.faces.get(gi), sides.get(&gi)) else { continue };
                let flat = match beside.flats.entry(gi) {
                    Entry::Occupied(known) => known.get().is_some(),
                    Entry::Vacant(new) => new.insert(flat(&g.surface, self.tol)?).is_some(),
                };
                if !flat && !*parts.entry(gi).or_insert_with(|| g.surface == face.surface) {
                    continue;
                }
                if (way == side) == (theirs_way == theirs) || (!flat && g.forward != face.forward) {
                    return Ok(false);
                }
                if flat {
                    flats.entry(gi).or_default().push((e, theirs_way));
                } else {
                    confirmed = true;
                }
            }
        }
        for (gi, shared) in flats {
            let plane = beside.flats.get(&gi).and_then(Option::as_ref);
            let normal = match plane {
                Some(BSurface::Plane { u_axis, v_axis, .. }) => Some(Vec3::from(*u_axis).cross(Vec3::from(*v_axis))),
                Some(s) => SurfaceEval::new(s)?.derivs(0.0, 0.0).map(|(_, u, v)| u.cross(v)),
                None => None,
            };
            if !*beside.settled.entry(gi).or_insert_with(|| plane.is_some_and(|p| self.plane_settled(gi, p))) {
                return Ok(false);
            }
            // The flat's inside is `normal` × the way its loop runs. Summed along the shared
            // edges, its part away from the axis says which side of them the flat is on; at the
            // farthest point from the axis, its part along the lune's normal, which way that one
            // points.
            let Some(normal) = normal.and_then(|n| n.normalized()) else { return Ok(false) };
            let (mut outward, mut widest) = (0.0, None::<(f64, f64)>);
            let mut through_axis = normal.dot(high - low).abs() <= self.tol;
            for (e, way) in shared {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let curve = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                let [lo, hi] = if way { edge.interval } else { [edge.interval[1], edge.interval[0]] };
                let points: Vec<Vec3> =
                    (0..=SAMPLES).map(|k| curve.point(lo + (hi - lo) * k as f64 / SAMPLES as f64).ok_or("edge point")).collect::<Result<_, _>>()?;
                for w in points.windows(3) {
                    let [a, p, b] = w else { continue };
                    let d = *p - low;
                    let radial = d - ax.z * d.dot(ax.z);
                    let reach = radial.len();
                    through_axis &= d.dot(normal).abs() <= self.tol.max(edge.tolerance);
                    let inside = normal.cross(*b - *a);
                    if reach > self.tol {
                        outward += inside.dot(radial) / reach;
                    }
                    if widest.is_none_or(|(r, _)| reach > r)
                        && let Some((_, u, v)) = surface.project(*p, None, f64::INFINITY).and_then(|q| surface.derivs(q[0], q[1]))
                    {
                        widest = Some((reach, u.cross(v).dot(inside) * if side { 1.0 } else { -1.0 }));
                    }
                }
            }
            if !through_axis {
                continue;
            }
            let Some((_, along)) = widest else { return Ok(false) };
            if !cavity && outward < 0.0 && along > 0.0 {
                return Ok(false);
            }
            confirmed = true;
        }
        Ok(confirmed)
    }

    /// The two full-circle seams bound one period in each direction, about the natural normal.
    pub(crate) fn torus_seams(&mut self, frame: &Frame, major_radius: f64, minor_radius: f64, u: f64, w: f64) -> R<Bound> {
        let o = Vec3::from(frame.origin);
        let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
        let z = x.cross(y);
        let radial = x * det::cos(u) + y * det::sin(u);
        let ring_radius = major_radius + minor_radius * det::cos(w);
        let p = o + radial * ring_radius + z * (minor_radius * det::sin(w));
        let v = index(self.vertices.len())?;
        self.vertices.push(Vertex { point: arr(p), tolerance: self.tol });
        // Round the axis the way u runs, round the tube the way v runs: the torus's whole
        // (u, v) box, counter-clockwise.
        let ring = BCurve::Circle {
            frame: Frame { origin: arr(o + z * (minor_radius * det::sin(w))), x_axis: arr(radial), y_axis: arr(z.cross(radial)) },
            radius: ring_radius,
        };
        let tube_x = radial * det::cos(w) + z * det::sin(w);
        let tube_y = z * det::cos(w) - radial * det::sin(w);
        let tube = BCurve::Circle {
            frame: Frame { origin: arr(o + radial * major_radius), x_axis: arr(tube_x), y_axis: arr(tube_y) },
            radius: minor_radius,
        };
        let ring = self.new_edge(ring, [0.0, TAU], [v, v])?;
        let tube = self.new_edge(tube, [0.0, TAU], [v, v])?;
        Ok(Bound::Edges(vec![(ring, true), (tube, true), (ring, false), (tube, false)]))
    }

    /// The whole of a spline closed on itself both ways with no pole, a ring torus written as a
    /// spline (#45099): its loop round a seam on each of its first control lines, as
    /// [`Self::torus_seams`] goes, and each use's pcurve, the side of the parameter box it runs
    /// along (a closed surface has no closed form for them). `None` for any other surface, with
    /// nothing added.
    #[allow(clippy::type_complexity)]
    pub(crate) fn ring_spline(&mut self, surface: &BSurface) -> R<Option<(Vec<Bound>, Vec<Vec<Option<Curve2>>>)>> {
        let closed = crate::topology::closed_within(surface, self.tol).unwrap_or_else(|| surface.clone());
        let both = SurfaceEval::new(&closed).is_ok_and(|e| e.domain().period.iter().all(Option::is_some));
        let (u_knots, v_knots, rows, rational): (_, _, Vec<Vec<[f64; 4]>>, _) = match &closed {
            BSurface::Spline { u_knots, v_knots, points } => {
                (u_knots, v_knots, points.iter().map(|r| r.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()).collect(), false)
            }
            BSurface::RationalSpline { u_knots, v_knots, homogeneous } => (u_knots, v_knots, homogeneous.clone(), true),
            _ => return Ok(None),
        };
        let Some(first_row) = rows.first().filter(|_| both) else { return Ok(None) };
        let Some(first_column) = rows.iter().map(|r| r.first().copied()).collect::<Option<Vec<_>>>() else { return Ok(None) };
        let point = |h: &[f64; 4]| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
        // A side drawn to a point is a pole, not a seam.
        let pole = |line: &[[f64; 4]]| line.first().is_some_and(|p| line.iter().all(|h| point(h).dist(point(p)) <= self.tol));
        if pole(first_row) || pole(&first_column) {
            return Ok(None);
        }
        // The knots are clamped ([`spline_surface`]), so a first control line is an isocurve.
        let range = |knots: &[f64], count: usize| -> Option<[f64; 2]> {
            let degree = knots.len().checked_sub(count + 1)?;
            Some([*knots.get(degree)?, *knots.get(count)?]).filter(|[lo, hi]| lo < hi)
        };
        let (Some(u), Some(v)) = (range(u_knots, rows.len()), range(v_knots, first_row.len())) else { return Ok(None) };
        let isocurve = |knots: &[f64], line: &[[f64; 4]]| {
            if rational {
                BCurve::RationalSpline { knots: knots.to_vec(), homogeneous: line.to_vec() }
            } else {
                BCurve::Spline { knots: knots.to_vec(), points: line.iter().map(|h| [h[0], h[1], h[2]]).collect() }
            }
        };
        let corner = first_row.first().map(point).ok_or("seam point")?;
        let vertex = self.add_vertex([corner.x, corner.y, corner.z])?;
        let a = self.new_edge(isocurve(u_knots, &first_column), u, [vertex, vertex])?;
        let b = self.new_edge(isocurve(v_knots, first_row), v, [vertex, vertex])?;
        let line = |[t0, t1]: [f64; 2], from: [f64; 2], to: [f64; 2]| Some(Curve2::Spline { knots: vec![t0, t0, t1, t1], points: vec![from, to] });
        let pcurves = vec![
            line(u, [u[0], v[0]], [u[1], v[0]]),
            line(v, [u[1], v[0]], [u[1], v[1]]),
            line(u, [u[0], v[1]], [u[1], v[1]]),
            line(v, [u[0], v[0]], [u[0], v[1]]),
        ];
        Ok(Some((vec![Bound::Edges(vec![(a, true), (b, true), (a, false), (b, false)])], vec![pcurves])))
    }

    /// Turn each torus face whose bounds hold a seam round the axis (a full circle about it,
    /// used both ways) off its tube start so the tube starts there, and one whose bounds hold a
    /// seam round the tube off its frame's x axis so the frame starts there: a face's (u, v) box
    /// on its form is read from its seams, and a seam away from where the torus starts in that
    /// direction gave a box short of the whole torus, so a torus written whole round a hole
    /// read back with part of it missing. STEP's torus starts its tube at the outer equator, so
    /// a file's seam round the axis elsewhere is common. Returns how many faces were turned.
    pub(crate) fn seat_torus_seams(&mut self) -> R<usize> {
        let mut seated = 0;
        for fi in 0..self.faces.len() {
            let Some(face) = self.faces.get(fi) else { continue };
            let BSurface::Torus { frame, major_radius, tube_start, .. } = &face.surface else { continue };
            let (major_radius, tube_start) = (*major_radius, *tube_start);
            let o = Vec3::from(frame.origin);
            let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
            let z = x.cross(y);
            let mut ways: std::collections::HashMap<u32, [bool; 2]> = std::collections::HashMap::new();
            for l in &face.loops {
                if let Bound::Edges(es) = l {
                    for (e, forward) in es {
                        if let Some(w) = ways.entry(*e).or_default().get_mut(usize::from(*forward)) {
                            *w = true;
                        }
                    }
                }
            }
            let (mut u_at, mut w_at) = (None, None);
            for (e, used) in &ways {
                if *used != [true, true] {
                    continue;
                }
                let Some(edge) = self.edges.get(*e as usize) else { continue };
                let BCurve::Circle { frame: cf, radius } = &edge.curve else { continue };
                if !((edge.interval[1] - edge.interval[0]) >= TAU * (1.0 - 1e-9)) {
                    continue;
                }
                let (c, cx) = (Vec3::from(cf.origin), Vec3::from(cf.x_axis));
                let n = cx.cross(Vec3::from(cf.y_axis));
                let p = c + cx * *radius;
                let d = p - o;
                if n.cross(z).len() <= 1e-9 {
                    // Round the axis: its tube angle.
                    let h = d.dot(z);
                    w_at = Some(det::atan2(h, (d - z * h).len() - major_radius));
                } else if n.dot(z).abs() <= 1e-9 {
                    // Round the tube: its longitude.
                    let dc = c - o;
                    u_at = Some(det::atan2(dc.dot(y), dc.dot(x)));
                }
            }
            let mut surface = face.surface.clone();
            let mut turned = false;
            if let Some(u) = u_at.filter(|u| wrap(*u).abs() > 1e-12)
                && let Some(s) = crate::kernel::form::turned(&surface, u)
            {
                surface = s;
                turned = true;
            }
            if let Some(w) = w_at.filter(|w| wrap(*w - tube_start).abs() > 1e-12)
                && let Some(s) = crate::kernel::form::tube_turned(&surface, wrap(w - tube_start))
            {
                surface = s;
                turned = true;
            }
            if turned && let Some(f) = self.faces.get_mut(fi) {
                f.surface = surface;
                f.extent = None;
                seated += 1;
            }
        }
        Ok(seated)
    }

    /// A face sharing an edge with one of `loops` (of face `fi`; `users` the faces each edge
    /// bounds) lies on a surface `same` takes for face `fi`'s, and faces the same way as face `fi`;
    /// or it settles the loops' way round: a ring or ball cut flat is the flat and the rest of the
    /// torus or sphere round it (#25090), and one with a blind hole is the hole's wall, its floor
    /// and the rest (#34324). On a plane, a cylinder or a cone a face's loops tell on their own
    /// whether they run the right way round ([`Self::runs_right`]); where they do, face `fi`'s
    /// loops are the right way round too. That face runs, in the shell, every edge it shares with
    /// face `fi` against face `fi`, as two faces of a closed shell run an edge they share. No face
    /// beside face `fi` may run an edge they share the same way as face `fi`: the two then
    /// disagree about which side of the edge each lies on, so one of them has its loop the wrong
    /// way round, and nothing is settled. A tube bent through two torus faces, one of whose loops
    /// was the wrong way round, came in with that face as the rest of its torus (#34575). A face
    /// on a surface `same` takes confirms only where none of its kind next to face `fi` disagrees
    /// with a face beside it either ([`Self::kin_agree`]): with three bends or more, all of them
    /// the wrong way round, the middle one has only bends beside it, and each confirms the next.
    /// Only the faces of the solid's shells count: a void the reader leaves out
    /// ([`Self::drop_flat_voids`]) keeps its faces in the assembly, and they settle nothing.
    /// `sides` is each face's side in its shell (the natural normal or not), where it differs from
    /// the face's own.
    fn patch_beside(
        &self,
        fi: usize,
        loops: &[Vec<(u32, bool)>],
        users: &HashMap<u32, Vec<(usize, bool)>>,
        sides: &HashMap<usize, bool>,
        same: impl Fn(&BSurface) -> bool,
    ) -> bool {
        let Some(forward) = self.faces.get(fi).map(|f| f.forward) else { return false };
        let rim: HashSet<u32> = loops.iter().flatten().map(|u| u.0).collect();
        let mut beside: Vec<usize> = Vec::new();
        for &(e, _) in loops.iter().flatten() {
            for &(gi, _) in users.get(&e).into_iter().flatten() {
                if gi != fi && sides.contains_key(&gi) && !beside.contains(&gi) {
                    beside.push(gi);
                }
            }
        }
        // A use's way in its shell: its way about the natural normal, turned where the shell
        // takes the face's other side.
        let side = |f: usize| sides.get(&f).copied().or_else(|| self.faces.get(f).map(|g| g.forward));
        let Some(own) = side(fi) else { return false };
        // Whether face `gi` runs every edge it shares with face `fi` against face `fi`, in the
        // shell; `None` where they share no use.
        let against = |gi: usize| -> Option<bool> {
            let (g, theirs) = (self.faces.get(gi)?, side(gi)?);
            let shared: Vec<bool> = g
                .loops
                .iter()
                .filter_map(|l| match l {
                    Bound::Edges(es) => Some(es),
                    Bound::Vertex(_) => None,
                })
                .flatten()
                .flat_map(|&(ge, gway)| loops.iter().flatten().filter(move |u| u.0 == ge).map(move |&(_, way)| (way == own) != (gway == theirs)))
                .collect();
            (!shared.is_empty()).then(|| shared.iter().all(|against| *against))
        };
        let runs: Vec<(usize, Option<bool>)> = beside.into_iter().map(|gi| (gi, against(gi))).collect();
        if runs.iter().any(|(_, r)| *r == Some(false)) {
            return false;
        }
        let kin = |g: &super::FaceB| g.forward == forward && same(&g.surface);
        // Asked once, where a face of face `fi`'s kind would confirm it.
        let mut agree: Option<bool> = None;
        runs.into_iter().any(|(gi, r)| {
            r == Some(true)
                && self.faces.get(gi).is_some_and(|g| {
                    (kin(g) && *agree.get_or_insert_with(|| self.kin_agree(fi, users, sides, &kin)))
                        || (matches!(g.surface, BSurface::Cylinder { .. } | BSurface::Cone { .. }) && self.runs_right(gi, &rim) == Some(true))
                        || flat(&g.surface, self.tol).ok().flatten().is_some_and(|plane| self.runs_right_on(gi, &rim, &plane) == Some(true))
                })
        })
    }

    /// Whether the faces `kin` takes that are reached from face `fi` face by face across the edges
    /// they share, face `fi` among them, all agree with every face beside them in the shell: no
    /// face there runs an edge it shares with one of them the same way as that one (`users` the
    /// faces each edge bounds, `sides` each face's side in its shell where it differs from the
    /// face's own). Faces of one kind confirm each other's loops ([`Self::patch_beside`]); where
    /// they all have them the wrong way round, so do they, and only where the run of them meets
    /// another kind does it show (#34575: a rod bent through three torus faces, all of them the
    /// wrong way round, beside its flat ends). Then none of them confirms another. Two rings
    /// joined into one body (#20550) have no such face, and confirm each other.
    fn kin_agree(
        &self,
        fi: usize,
        users: &HashMap<u32, Vec<(usize, bool)>>,
        sides: &HashMap<usize, bool>,
        kin: &impl Fn(&super::FaceB) -> bool,
    ) -> bool {
        let side = |f: usize| sides.get(&f).copied().or_else(|| self.faces.get(f).map(|g| g.forward));
        let (mut seen, mut next) = (HashSet::from([fi]), vec![fi]);
        while let Some(k) = next.pop() {
            let (Some(face), Some(own)) = (self.faces.get(k), side(k)) else { return false };
            let uses = face.loops.iter().filter_map(|l| match l {
                Bound::Edges(es) => Some(es),
                Bound::Vertex(_) => None,
            });
            for &(e, way) in uses.flatten() {
                for &(gi, gway) in users.get(&e).into_iter().flatten() {
                    if gi == k || !sides.contains_key(&gi) {
                        continue;
                    }
                    let Some(theirs) = side(gi) else { return false };
                    // Two faces of a closed shell run an edge they share against each other.
                    if (way == own) == (gway == theirs) {
                        return false;
                    }
                    if self.faces.get(gi).is_some_and(kin) && seen.insert(gi) {
                        next.push(gi);
                    }
                }
            }
        }
        true
    }

    /// Face `gi`, on `plane` ([`flat`]), has its loops the right way round: the loop that certainly encloses
    /// the most, by the areas proved of the pcurves ([`Self::plane_areas`], the measure and
    /// the choice the reader makes of every face's outer loop, [`super::largest_loop`]), runs
    /// counter-clockwise about the plane's natural normal. The answer only decides whether a face
    /// is completed, so where the loops can't be measured (an error of the pcurve maker, such as a
    /// face past its limit on edge uses) it settles nothing, and the import goes on with the face
    /// as read.
    fn plane_settled(&self, gi: usize, plane: &BSurface) -> bool {
        let Some(g) = self.faces.get(gi) else { return false };
        let edge_loops: Vec<Vec<(u32, bool)>> = g
            .loops
            .iter()
            .filter_map(|l| match l {
                Bound::Edges(es) => Some(es.clone()),
                Bound::Vertex(_) => None,
            })
            .collect();
        let Some(sizes) = self.plane_areas(plane, &edge_loops) else { return false };
        super::largest_loop(&sizes).and_then(|o| sizes.get(o).copied().flatten()).is_some_and(|a| a.clockwise() == Some(false))
    }

    /// Whether the loops of face `gi` with an edge in `rim` run the right way round, the face on a
    /// plane, a cylinder or a cone: the loop that certainly encloses the most is the face's outer
    /// one (the choice the reader makes of every face's outer loop, [`super::largest_loop`]) and
    /// runs counter-clockwise about the surface's natural normal, and every other runs clockwise.
    /// The answer only decides whether a face is completed, so where the loops can't be measured
    /// (an error of the pcurve maker, such as a face past its limit on edge uses) there is none,
    /// and the import goes on with the face as read.
    fn runs_right(&self, gi: usize, rim: &HashSet<u32>) -> Option<bool> {
        let surface = &self.faces.get(gi)?.surface;
        self.runs_right_on(gi, rim, surface)
    }

    /// [`Self::runs_right`] on the given support, including a flat spline's proved plane.
    fn runs_right_on(&self, gi: usize, rim: &HashSet<u32>, surface: &BSurface) -> Option<bool> {
        let g = self.faces.get(gi)?;
        let loops: Vec<Vec<(u32, bool)>> = g
            .loops
            .iter()
            .filter_map(|l| match l {
                Bound::Edges(es) => Some(es.clone()),
                Bound::Vertex(_) => None,
            })
            .collect();
        let areas = match surface {
            BSurface::Cylinder { .. } | BSurface::Cone { .. } => self.wall_areas(&g.surface, &loops)?,
            _ => self.plane_areas(surface, &loops)?.into_iter().enumerate().map(|(li, size)| (vec![li], size)).collect(),
        };
        let outer = super::largest_loop(&areas.iter().map(|(_, size)| *size).collect::<Vec<_>>())?;
        for (i, (together, size)) in areas.iter().enumerate() {
            if together.iter().filter_map(|li| loops.get(*li)).flatten().any(|(e, _)| rim.contains(e)) && (*size)?.clockwise() != Some(i != outer) {
                return Some(false);
            }
        }
        Some(true)
    }

    /// The areas the loops of a face on a cylinder or cone enclose in its angle and height
    /// ([`Self::sweep`]), each within the most it can be off by, and the loops it is of. Loops that
    /// go round the axis enclose nothing on their own: the two rims of a band do together (a wall
    /// written with no seam line), and one rim with the cone's tip, which heights are taken from.
    /// `None` where a loop can't be followed, or the loops round the axis bound no such face.
    fn wall_areas(&self, surface: &BSurface, loops: &[Vec<(u32, bool)>]) -> Option<Vec<(Vec<usize>, Option<LoopArea>)>> {
        let ax = axis(surface)?;
        let tip = ax.poles.iter().flatten().next().copied();
        let about = Perpendicular::about(tip.unwrap_or(ax.origin), ax.z);
        let mut areas = Vec::new();
        let bounds = |area: Ivl| Some(LoopArea { lo: area.lo, hi: area.hi, cells: 0 });
        let (mut round, mut turns, mut area) = (Vec::new(), 0, Ivl::from(0.0));
        // A slit encloses nothing: the wall's seam, written as a bound of its own.
        for (li, l) in loops.iter().enumerate().filter(|(_, l)| !super::seam_only(l)) {
            let s = self.sweep(l, &about)?;
            let swept = Ivl::from(s.area) + Ivl::new(-s.error, s.error);
            if s.turns == 0 {
                areas.push((vec![li], bounds(swept)));
            } else {
                round.push(li);
                (turns, area) = (turns + s.turns, area + swept);
            }
        }
        match (round.len(), turns) {
            (0, _) => {}
            (2, 0) => areas.push((round, bounds(area))),
            (1, 1 | -1) if tip.is_some() => areas.push((round, bounds(area))),
            _ => return None,
        }
        Some(areas)
    }

    /// What loop `l`, followed once round, sweeps about an axis: its whole turns, and the area
    /// `−∮ h dθ` it encloses in the angle θ about the axis and the height h along it, with the most
    /// that can be off by. On a surface whose natural normal points away from the axis the area is
    /// positive for a loop that runs counter-clockwise about that normal.
    ///
    /// Both are proved on the Bézier pieces of the edges' NURBS forms ([`Perpendicular::pieces`],
    /// each edge in [`parts`]). A piece lies within its control points' hull, clear of the
    /// axis and under half a turn wide, so its angle changes by what theirs does from the first to
    /// the last. No half plane from the axis meets it more often than it meets their polygon
    /// (its weights are positive), so its angle runs to and fro no further than along the
    /// polygon, and `h` strays from the middle of the hull's heights by half their range at most:
    /// `∮ h dθ` is that middle times the change, to within half the range times the polygon's
    /// to and fro. The gap from an edge's end to the next one's start is a piece of two points.
    /// An edge's tolerance along the loop is part of the error, as is rounding. An edge the loop
    /// runs both ways, a seam, adds nothing and is passed over. `None` for a loop that comes
    /// within the tolerance of the axis, is all seams, or has a gap of more than a quarter turn (a
    /// seam that winds that far), since half a turn could be either way round.
    fn sweep(&self, l: &[(u32, bool)], about: &Perpendicular) -> Option<Sweep> {
        let up = about.x.cross(about.y);
        let ways: HashSet<(u32, bool)> = l.iter().copied().collect();
        let (mut turned, mut area, mut error) = (0.0, 0.0, 0.0);
        let mut follow = |path: &[[f64; 2]], reach: f64| {
            let (mut change, mut along) = (0.0, 0.0);
            for step in path.windows(2) {
                if let [[a, _], [b, _]] = step {
                    change += wrap(b - a);
                    along += wrap(b - a).abs();
                }
            }
            let [lo, hi] = path.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], [_, h]| [lo.min(*h), hi.max(*h)]);
            turned += change;
            area -= 0.5 * (lo + hi) * change;
            error += (0.5 * (hi - lo) + reach) * along + gamma(16) * lo.abs().max(hi.abs()) * (PI + along);
        };
        let joined = |end: [f64; 2], start: [f64; 2]| (wrap(start[0] - end[0]).abs() <= FRAC_PI_2).then_some([end, start]);
        let (mut first, mut last): (Option<[f64; 2]>, Option<[f64; 2]>) = (None, None);
        for &(e, forward) in l {
            if ways.contains(&(e, !forward)) {
                continue;
            }
            let edge = self.edges.get(e as usize)?;
            let reach = self.tol.max(edge.tolerance);
            let mut pieces: Vec<Piece> = parts(edge.interval).flat_map(|on| about.pieces(&edge.curve, on, self.tol)).collect();
            if !forward {
                pieces.reverse();
            }
            for piece in pieces {
                let place = |h: &[f64; 4]| {
                    let p = Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
                    [about.angle(p), (p - about.origin).dot(up)]
                };
                let mut path: Vec<[f64; 2]> = piece.points.iter().map(place).collect();
                if !forward {
                    path.reverse();
                }
                let start = *path.first()?;
                first.get_or_insert(start);
                if let Some(end) = last.replace(*path.last()?) {
                    follow(&joined(end, start)?, reach);
                }
                follow(&path, reach);
            }
        }
        follow(&joined(last?, first?)?, self.tol);
        (turned.is_finite() && area.is_finite() && error.is_finite()).then_some(Sweep { turns: (turned / TAU).round() as i64, area, error })
    }

    /// The areas the loops of a face on a plane enclose, within the bounds proved of their
    /// pcurves (the measure the reader takes of every face's loops). The pcurves are those of the
    /// edges' NURBS forms ([`nurbs_form`]), whose control points the plane's affine parameters map
    /// exactly (a circle on a plane has no closed form of its own); a use with none settles nothing.
    /// Where the edges lie further off the plane than an exact pcurve allows, they are measured
    /// where they fall square on it ([`on_plane`]). Which way round a loop runs doesn't change by
    /// that, and the reader keeps such a face, its gap taken as the edges' tolerance: a ring whose
    /// flat was written 1e-5 mm off its edge came in as the piece ground off it (#39138).
    fn plane_areas(&self, surface: &BSurface, edge_loops: &[Vec<(u32, bool)>]) -> Option<Vec<Option<LoopArea>>> {
        let mut forms: Vec<Vec<(BCurve, [f64; 2], u32, bool, f64)>> = Vec::new();
        for l in edge_loops {
            let mut loop_forms = Vec::new();
            for &(e, way) in l {
                let edge = self.edges.get(e as usize)?;
                let (curve, interval) = nurbs_form(&edge.curve, edge.interval)?;
                loop_forms.push((curve, interval, e, way, edge.pcurve_tolerance));
            }
            forms.push(loop_forms);
        }
        if let Some(areas) = self.areas_on(surface, edge_loops, &forms, &[]) {
            return Some(areas);
        }
        let (origin, normal) = super::plane_frame(surface)?;
        // A millimetre squared in the plane's own (u, v).
        let (_, u, v) = SurfaceEval::new(surface).ok()?.derivs(0.0, 0.0)?;
        let scale = 1.0 / u.cross(v).len();
        let mut strips = Vec::new();
        for l in &mut forms {
            let (mut gap, mut length) = (0.0_f64, 0.0);
            for (curve, ..) in l.iter_mut() {
                let (off, along) = on_plane(curve, origin, normal)?;
                gap = gap.max(off);
                length += along;
            }
            // (rounded up, with the scale's and the products' rounding)
            strips.push(gap * length * scale * (1.0 + gamma(32)));
        }
        // The loop could lie anywhere within its gap: a strip that wide along it is not known.
        self.areas_on(surface, edge_loops, &forms, &strips)
    }

    /// [`Self::plane_areas`] of loops whose edges' NURBS forms are `forms` (the curve, its
    /// interval, the edge, the way the loop runs it, and its pcurve's tolerance), each loop's area
    /// known to within its `strips` of its pcurves'.
    fn areas_on(
        &self,
        surface: &BSurface,
        edge_loops: &[Vec<(u32, bool)>],
        forms: &[Vec<(BCurve, [f64; 2], u32, bool, f64)>],
        strips: &[f64],
    ) -> Option<Vec<Option<LoopArea>>> {
        let uses: Vec<Vec<pcurve::EdgeUse<'_>>> = forms
            .iter()
            .map(|l| {
                l.iter()
                    .map(|(curve, interval, edge, forward, tolerance)| pcurve::EdgeUse {
                        edge: *edge,
                        curve,
                        interval: *interval,
                        forward: *forward,
                        tolerance: *tolerance,
                        given: None,
                    })
                    .collect()
            })
            .collect();
        let exact = pcurve::exact_pcurves(surface, &uses, self.pcurve_tolerance(), None).ok()?;
        let pcs = exact.into_iter().map(|l| l.into_iter().collect::<Option<Vec<Curve2>>>()).collect::<Option<Vec<_>>>()?;
        super::loop_areas(edge_loops, &pcs, [false, false], strips).ok()
    }

    /// Complete face `fi`, on the sphere about `frame` of `radius`, when it is the outside of its
    /// loops, into the sphere less what they enclose (#15046), as [`Self::complete_outsides`]
    /// does a torus face. A loop that winds round neither the axis nor a pole encloses a patch,
    /// and run clockwise about the sphere's outward normal it bounds all the rest of the sphere.
    /// A ball written as two faces sharing one loop, a cap and the rest round it, has the rest
    /// so, and read as the cap turned over it came in with both faces on the cap and no mass.
    ///
    /// One loop bounds the sphere's two sides alike, and one written the wrong way round says the
    /// wrong side. As on a torus, the face is completed only where a face it shares an edge with
    /// lies on the same sphere facing the same way, or settles the loop's way round (a ball cut
    /// flat, or with a blind hole, [`Self::patch_beside`]), and the faces beside it run the edges
    /// they share as on a torus. Of several loops each bounds the side
    /// the others are on, since the face reaches them all (#34324): where that is the side it
    /// says, for every one ([`Self::beyond`]), the face is the sphere less their patches, whatever
    /// lies beside it. A loop in another's patch is left as read: a zone between two rims, the
    /// outer one written the wrong way round.
    ///
    /// The face's sphere is turned (any frame about its centre is the same surface) to put the
    /// upper pole inside one loop's patch, towards the loop's mean point, and its x axis through
    /// the loop's first vertex: the loop then runs once round the axis the way u falls, so the face
    /// covers the lower pole, and gets its seam to it as a cap bounded by one circle does, or to
    /// the loop round that pole, if there is one, as a band does ([`Self::add_seams`]). The loop
    /// taken is the first that leaves the seam an angle clear of the others. Where none does (a
    /// C-shaped loop's mean point may lie outside its patch), the axis stays: both its poles are on
    /// the face, which gets the sphere's whole seam as its outer bound, clear of the loops
    /// ([`Self::sphere_seam_clear_of`]).
    ///
    /// Rims joined by a seam into one loop are first taken for the loops they are
    /// ([`Self::complete_sphere_between_rings`]).
    ///
    /// Returns whether the face was completed. A face with a vertex loop among its bounds is
    /// [`Self::complete_sphere_round_points`]'s: at a pole, the vertex says which side of its loops
    /// the face is, so no neighbour has to. One with a slit among them is
    /// [`Self::complete_sphere_round_slit`]'s, for the same reason.
    fn complete_sphere_outside(
        &mut self,
        fi: usize,
        frame: &Frame,
        radius: f64,
        users: &HashMap<u32, Vec<(usize, bool)>>,
        sides: &HashMap<usize, bool>,
    ) -> R<bool> {
        let Some(face) = self.faces.get(fi) else { return Ok(false) };
        if face.loops.iter().any(|l| matches!(l, Bound::Vertex(_))) {
            return self.complete_sphere_round_points(fi, frame, radius, users, sides);
        }
        // A seam can be a bound of its own, not just joined to a rim. Check the written
        // axis against the rims before sphere_patch measures their winding about it.
        let Some(loops) = edge_bounds(face) else { return Ok(false) };
        if self.complete_sphere_between_rings(fi, frame, radius, &loops, users, sides)? {
            return Ok(true);
        }
        let Some(loops) = self.faces.get(fi).and_then(rims) else { return self.complete_sphere_round_slit(fi, frame, radius, users) };
        let o = Vec3::from(frame.origin);
        let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
        let z = x.cross(y) * radius;
        let mut patches = Vec::new();
        for l in &loops {
            // A loop that turns back along one edge at a pole has the sphere's seam already.
            for (&(e, way), &(next, back)) in l.iter().zip(l.iter().cycle().skip(1)) {
                let v = self.start((next, back))?;
                if e == next && way != back && (self.at(v, o + z)? || self.at(v, o - z)?) {
                    return Ok(false);
                }
            }
            let Some((points, twice)) = self.sphere_patch(l, o, x, y, radius)? else { return Ok(false) };
            if twice.is_some_and(|a| !(a < 0.0)) {
                return Ok(false);
            }
            patches.push(points);
        }
        self.seat_sphere_outside(fi, frame, radius, &loops, &patches, &[], users, sides)
    }

    /// Complete face `fi`, on the sphere about `frame` of `radius`, when seams join rims of its
    /// `loops` into one (#37949), or stand beside them as separate slit bounds: the two rims of a
    /// hole right through a ball, as a writer that gives every face one outer loop writes them.
    /// The same face lies on both sides of such a seam, so it bounds nothing: it is left out,
    /// as a slit is ([`Self::drop_inner_slits`]), and
    /// each ring it joined ([`rings_joined`]) is a loop like any other. The seam lies on the face, so
    /// it says which side of every loop the face is ([`Self::beyond`]), and the face is seated as
    /// one with several loops is. Kept, the seam stands across every angle that the sphere's
    /// seam could take, and the loop, winding round the axis at one rim and back at the other,
    /// was taken for a patch the file has the wrong way round.
    ///
    /// Left as read where the seams join no two rings, or are the sphere's own already: they run
    /// along its meridians, and a ring goes round its axis or the seams reach both its poles
    /// (#39255). Not where a rim runs just beside a pole ([`Self::beside_a_pole`], #38757): there its
    /// angle about the axis turns by up to half a turn within a few micrometres, which no (u, v)
    /// curve fitted to it follows. Those seams are left out too, and the sphere is seated anew, its
    /// pole well inside the hole. Returns whether the face was completed; it keeps its loops as they
    /// were if not.
    fn complete_sphere_between_rings(
        &mut self,
        fi: usize,
        frame: &Frame,
        radius: f64,
        loops: &[Vec<(u32, bool)>],
        users: &HashMap<u32, Vec<(usize, bool)>>,
        sides: &HashMap<usize, bool>,
    ) -> R<bool> {
        // A separate slit lies inside this face only when no other face uses its edges.
        // Keep the same condition as complete_sphere_round_slit before leaving it out.
        for l in loops {
            if slit_path(l).is_some() && !l.iter().all(|(e, _)| users.get(e).is_some_and(|f| f.len() == 2 && f.iter().all(|&(g, _)| g == fi))) {
                return Ok(false);
            }
        }
        let Some((rings, seams, apart)) = self.rings_and_seams(loops)? else { return Ok(false) };
        let Some(ax) = axis(&BSurface::Sphere { frame: frame.clone(), radius }) else { return Ok(false) };
        let about = Perpendicular::new(&ax);
        let own = !apart || self.seams_are_own(&rings, &seams, &ax)?;
        // An unresolved hull cannot certify the written axis safe. Seating still has to
        // prove the same face from its rims and seams before it changes anything.
        if own && !self.beside_a_pole(&rings, &about)?.unwrap_or(true) {
            return Ok(false);
        }
        let patches = rings.iter().map(|r| self.loop_samples(r)).collect::<R<Vec<_>>>()?;
        let Some(face) = self.faces.get_mut(fi) else { return Ok(false) };
        let (as_read, outer) = (std::mem::replace(&mut face.loops, rings.iter().cloned().map(Bound::Edges).collect()), face.outer.take());
        if self.seat_sphere_outside(fi, frame, radius, &rings, &patches, &seams, users, sides)? {
            return Ok(true);
        }
        let Some(face) = self.faces.get_mut(fi) else { return Ok(false) };
        (face.loops, face.outer) = (as_read, outer);
        Ok(false)
    }

    /// The closed rings that `loops` are without the seams between and beside them, those seams
    /// ([`rings_joined`] and [`slit_path`]), and whether one joins two rings; `None` without a seam
    /// or a ring, or where a ring is not closed without them.
    fn rings_and_seams(&self, loops: &[Vec<(u32, bool)>]) -> R<Option<(Vec<Vec<(u32, bool)>>, Vec<u32>, bool)>> {
        let (mut rings, mut seams, mut apart) = (Vec::new(), Vec::new(), false);
        for l in loops {
            match rings_joined(l) {
                Some((of_loop, joined)) => {
                    apart |= of_loop.len() > 1;
                    rings.extend(of_loop);
                    seams.extend(joined);
                }
                None => match slit_path(l) {
                    Some(path) => seams.extend(path.into_iter().map(|(e, _)| e)),
                    None => rings.push(l.clone()),
                },
            }
        }
        for ring in &rings {
            for (&u, &(e, forward)) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                // Each edge ends where the next one starts, now that the seam between is gone.
                if self.start((u.0, !u.1))? != self.start((e, forward))? {
                    return Ok(None);
                }
            }
        }
        Ok((!seams.is_empty() && !rings.is_empty()).then_some((rings, seams, apart)))
    }

    /// Whether `seams` between `rings` are the own seam of the sphere about `ax`: they run along
    /// its meridians, and a ring goes round it or they reach both its poles.
    fn seams_are_own(&self, rings: &[Vec<(u32, bool)>], seams: &[u32], ax: &Axis) -> R<bool> {
        let about = Perpendicular::new(ax);
        let mut own = rings.iter().any(|r| self.sweep(r, &about).is_some_and(|s| s.turns != 0)) || self.reach_both_poles(seams, ax)?;
        for &e in seams {
            own = own && self.along_a_meridian(e, ax)?;
        }
        Ok(own)
    }

    /// Turn the sphere about `frame` of `radius` that face `fi` is on to its own seam (#39482):
    /// where the seams at or beside the face's rims run from one point to the one opposite, along a
    /// meridian there, those are its poles, whichever way the file writes its axis (any frame
    /// about its centre is the same surface). Taken for seams between rims alone, they were left
    /// out, and the ball came in as the walls of its holes. Left as written where the seams are
    /// its own already, or attached to one rim alone with none just beside a pole
    /// ([`Self::beside_a_pole`]), and where a rim runs just beside a pole it would be turned to.
    /// A separate pole-to-pole slit can recover the frame even when the written axis is far
    /// from every rim; it must pass the same meridian and rim-clearance proofs.
    /// Returns whether it was turned.
    fn turn_sphere_to_its_seam(&mut self, fi: usize, frame: &Frame, radius: f64) -> R<bool> {
        let Some(loops) = self.faces.get(fi).and_then(edge_bounds) else { return Ok(false) };
        let Some((rings, seams, apart)) = self.rings_and_seams(&loops)? else { return Ok(false) };
        let Some(written) = axis(&BSurface::Sphere { frame: frame.clone(), radius }) else { return Ok(false) };
        if self.seams_are_own(&rings, &seams, &written)?
            || !apart && !loops.iter().any(|l| slit_path(l).is_some()) && !self.beside_a_pole(&rings, &Perpendicular::new(&written))?.unwrap_or(true)
        {
            return Ok(false);
        }
        // The seams' ends at no rim and no other seam.
        let (mut on_rings, mut ends) = (HashSet::new(), Vec::new());
        for &ring_use in rings.iter().flatten() {
            on_rings.insert(self.start(ring_use)?);
        }
        for &e in &seams {
            ends.extend(self.edges.get(e as usize).ok_or("edge reference")?.vertices);
        }
        let free: Vec<u32> = ends.iter().copied().filter(|v| !on_rings.contains(v) && ends.iter().filter(|w| *w == v).count() == 1).collect();
        let &[south, north] = free.as_slice() else { return Ok(false) };
        let Some(z) = (self.vpoint(north)? - self.vpoint(south)?).normalized() else { return Ok(false) };
        // It starts at the seam's own angle, that of its point farthest from the axis.
        let o = Vec3::from(frame.origin);
        let along: Vec<(u32, bool)> = seams.iter().map(|&e| (e, true)).collect();
        let out = self.loop_samples(&along)?.into_iter().map(|p| p - o).map(|d| d - z * d.dot(z));
        let Some(x) = out.max_by(|a, b| a.len().total_cmp(&b.len())).and_then(|d| d.normalized()) else { return Ok(false) };
        let turned = BSurface::Sphere { frame: Frame { origin: frame.origin, x_axis: arr(x), y_axis: arr(z.cross(x)) }, radius };
        let Some(ax) = axis(&turned) else { return Ok(false) };
        if !self.reach_both_poles(&seams, &ax)?
            || !self.seams_are_own(&rings, &seams, &ax)?
            || self.beside_a_pole(&rings, &Perpendicular::new(&ax))?.unwrap_or(true)
        {
            return Ok(false);
        }
        if loops.iter().any(|l| slit_path(l).is_some()) {
            // A separate whole meridian is an outer bound only where every rim leaves
            // its angle clear, as mark_seam_outer requires. Decide before changing the frame.
            let about = Perpendicular::new(&ax);
            let mut arcs = Vec::new();
            for &(e, _) in rings.iter().flatten() {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                arcs.extend(about.pieces(&edge.curve, edge.interval, self.tol).iter().map(Piece::blocked));
            }
            if !(Blocked { arcs }).clear(about.angle(o + x)) {
                return Ok(false);
            }
        }
        let Some(face) = self.faces.get_mut(fi) else { return Ok(false) };
        (face.surface, face.extent) = (turned, None);
        // complete_slits inspected the written frame. A separate seam may have lost its
        // outer mark there; restore it in the proved frame before drop_inner_slits runs.
        self.mark_seam_outer(fi)?;
        Ok(true)
    }

    /// Whether `edges` have an end at each pole of `ax`: together, a seam from pole to pole.
    fn reach_both_poles(&self, edges: &[u32], ax: &Axis) -> R<bool> {
        let mut ends = Vec::new();
        for &e in edges {
            ends.extend(self.edges.get(e as usize).ok_or("edge reference")?.vertices);
        }
        for pole in ax.poles {
            let mut reached = false;
            for &v in &ends {
                reached = reached || pole.map_or(Ok(false), |p| self.at(v, p))?;
            }
            if !reached {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether a rim among `rings` has an angular hull spanning more than a quarter turn about
    /// `about` over one of the [`parts`] of an edge. `None` when a hull cannot be separated from
    /// the axis within [`MAX_HALVINGS`]: that proves neither a safe axis nor a pole crossing to
    /// leave to [`Self::split_at_poles`].
    fn beside_a_pole(&self, rings: &[Vec<(u32, bool)>], about: &Perpendicular) -> R<Option<bool>> {
        let mut beside = false;
        for &(e, _) in rings.iter().flatten() {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            for part in parts(edge.interval) {
                let pieces = about.pieces(&edge.curve, part, self.tol);
                if !pieces.iter().all(Piece::clear_of_axis) {
                    return Ok(None);
                }
                beside |= pieces.iter().map(Piece::blocked).map(|[a, b]| b - a).sum::<f64>() > FRAC_PI_2;
            }
        }
        Ok(Some(beside))
    }

    /// Edge `e` runs along one meridian about `ax`, within the tolerance. Samples propose its
    /// direction; the positive-weight rational hulls certify its plane and half-plane.
    fn along_a_meridian(&self, e: u32, ax: &Axis) -> R<bool> {
        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
        let reach = self.tol.max(edge.tolerance);
        let out: Vec<Vec3> = self.loop_samples(&[(e, true)])?.iter().map(|p| *p - ax.origin).map(|d| d - ax.z * d.dot(ax.z)).collect();
        // The angle is that of the point farthest from the axis.
        let far = out.iter().max_by(|a, b| a.len().total_cmp(&b.len())).and_then(|d| d.normalized());
        let Some(u) = far else { return Ok(false) };
        for part in parts(edge.interval) {
            let Some((form, [a, b])) = nurbs_form(&edge.curve, part) else { return Ok(false) };
            let (knots, homogeneous) = match form {
                BCurve::Spline { knots, points } => (knots, points.into_iter().map(|p| [p[0], p[1], p[2], 1.0]).collect::<Vec<_>>()),
                BCurve::RationalSpline { knots, homogeneous } => (knots, homogeneous),
                _ => return Ok(false),
            };
            let Some(degree) = knots.len().checked_sub(homogeneous.len() + 1) else { return Ok(false) };
            let (Some(&k0), Some(&k1)) = (knots.get(degree), knots.get(homogeneous.len())) else { return Ok(false) };
            // The part within the knots: its computed end can be a rounding past them.
            let (a, b) = (a.min(b).max(k0), a.max(b).min(k1));
            let Ok((_, points)) = solidcore::eval::pcurve::segment(degree, &knots, &homogeneous, a, b) else { return Ok(false) };
            if points.is_empty()
                || !points.iter().all(|h| {
                    if !h.iter().all(|v| v.is_finite()) || !(h[3] > 0.0) {
                        return false;
                    }
                    let p = Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
                    let d = p - ax.origin;
                    let d = d - ax.z * d.dot(ax.z);
                    d.cross(u).len() <= reach && d.dot(u) >= -reach
                })
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Points along loop `l`, [`SAMPLES`] of each edge from its start.
    fn loop_samples(&self, l: &[(u32, bool)]) -> R<Vec<Vec3>> {
        let mut points = Vec::new();
        for &(e, forward) in l {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
            let [lo, hi] = edge.interval;
            for k in 0..SAMPLES {
                let s = k as f64 / SAMPLES as f64;
                points.push(c.point(if forward { lo + (hi - lo) * s } else { hi - (hi - lo) * s }).ok_or("edge point")?);
            }
        }
        Ok(points)
    }

    /// Seat face `fi`, bounded by `loops` (points along each in `patches`), as the sphere about
    /// `frame` of `radius` less what they enclose, where that is proved: the sphere turned to have
    /// a pole in one of them, or else with its whole seam clear of them all, as
    /// [`Self::complete_sphere_outside`] says. Edges known to run `inside` the face prove it where
    /// every loop has one of them on its left. Returns whether it was seated.
    #[allow(clippy::too_many_arguments)]
    fn seat_sphere_outside(
        &mut self,
        fi: usize,
        frame: &Frame,
        radius: f64,
        loops: &[Vec<(u32, bool)>],
        patches: &[Vec<Vec3>],
        inside: &[u32],
        users: &HashMap<u32, Vec<(usize, bool)>>,
        sides: &HashMap<usize, bool>,
    ) -> R<bool> {
        let o = Vec3::from(frame.origin);
        let tol = self.tol;
        let same =
            |s: &BSurface| matches!(s, BSurface::Sphere { frame: f, radius: r } if Vec3::from(f.origin).dist(o) <= tol && (r - radius).abs() <= tol);
        let proved = |s: &Self| match loops {
            _ if !inside.is_empty() => loops.iter().all(|l| inside.iter().any(|&e| s.beyond(l, &[(e, true)], o))),
            [_] => s.patch_beside(fi, loops, users, sides, same),
            _ => loops.iter().zip(loops.iter().cycle().skip(1)).all(|(l, other)| s.beyond(l, other, o)),
        };
        let sweeps = |s: &Self, ax: &Axis| -> Option<Vec<Sweep>> {
            let about = Perpendicular::new(ax);
            loops.iter().map(|l| s.sweep(l, &about)).collect()
        };
        for (li, (l, points)) in loops.iter().zip(patches).enumerate().take(MAX_SEATS) {
            // The new axis, towards the loop's mean point, and the x axis through its first vertex. A
            // great circle's mean is the centre: it has no side that is the patch.
            let mean = points.iter().fold(Vec3::ZERO, |s, p| s + (*p - o)) * (1.0 / points.len() as f64);
            if !(mean.len() > tol) {
                continue;
            }
            let Some(up) = mean.normalized() else { continue };
            let start = self.vpoint(self.start(*l.first().ok_or("empty loop")?)?)? - o;
            let Some(ex) = (start - up * start.dot(up)).normalized() else { continue };
            let ey = up.cross(ex);
            let surface = BSurface::Sphere { frame: Frame { origin: frame.origin, x_axis: arr(ex), y_axis: arr(ey) }, radius };
            let Some(ax) = axis(&surface) else { continue };
            // About it, the loop runs once round the way u falls: else the patch is not one this
            // turn makes a cap of. One other loop at most runs round the lower pole.
            let Some(sweeps) = sweeps(self, &ax) else { continue };
            let (own, others): (Vec<_>, Vec<_>) =
                sweeps.iter().map(|s| s.turns).enumerate().filter(|(_, turns)| *turns != 0).partition(|(k, _)| *k == li);
            let opposite = match (own.as_slice(), others.as_slice()) {
                (&[(_, -1)], []) => li,
                (&[(_, -1)], &[(k, 1)]) => k,
                _ => continue,
            };
            if loops.len() > 1 && self.blocked_angles(fi, li, opposite, &ax)?.is_none_or(|b| b.widest_clear().is_none()) {
                continue;
            }
            if !proved(self) {
                return Ok(false);
            }
            let Some(face) = self.faces.get_mut(fi) else { return Ok(false) };
            face.surface = surface;
            face.extent = None;
            face.outer = Some(li);
            return Ok(true);
        }
        let Some(ax) = axis(&BSurface::Sphere { frame: frame.clone(), radius }) else { return Ok(false) };
        if !sweeps(self, &ax).is_some_and(|l| l.iter().all(|s| s.turns == 0 && s.area < -s.error)) || !proved(self) {
            return Ok(false);
        }
        let Some((seam, frame)) = self.sphere_seam_clear_of(loops, frame, ax.z, radius, &[])? else { return Ok(false) };
        let Some(face) = self.faces.get_mut(fi) else { return Ok(false) };
        face.loops.splice(0..0, seam);
        face.outer = Some(0);
        face.surface = BSurface::Sphere { frame, radius };
        face.extent = None;
        Ok(true)
    }

    /// Complete face `fi`, a sphere's face with vertex loops among its bounds. One at a pole of the
    /// sphere is the end of its seam ([`Self::complete_sphere_round_holes`]). A vertex loop has no
    /// extent (ISO 10303-42, 5.5.14), so away from the poles it takes nothing from the face, which
    /// is what its other bounds say. A ball joined from two parts has such a point where the sphere
    /// of the face beside it has its pole (#38243). Kept, it hid that the face was the outside of
    /// its loop: a face 210° wide was read as the 150° left out of it, and the ball had no volume.
    ///
    /// The points off the poles leave the face where it is completed without them. Where it is
    /// not, they stay and the face is left as read. Returns whether the face was completed.
    fn complete_sphere_round_points(
        &mut self,
        fi: usize,
        frame: &Frame,
        radius: f64,
        users: &HashMap<u32, Vec<(usize, bool)>>,
        sides: &HashMap<usize, bool>,
    ) -> R<bool> {
        let Some(face) = self.faces.get(fi) else { return Ok(false) };
        let (o, z) = (Vec3::from(frame.origin), Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis)));
        // The marked outer bound keeps its mark among those that stay.
        let (mut kept, mut outer) = (Vec::new(), None);
        for (li, l) in face.loops.iter().enumerate() {
            if let Bound::Vertex(v) = l
                && self.sphere_pole(*v, o, z, radius)?.is_none()
            {
                continue;
            }
            if face.outer == Some(li) {
                outer = Some(kept.len());
            }
            kept.push(l.clone());
        }
        if kept.len() == face.loops.len() {
            let done = self.complete_sphere_round_holes(fi, frame, radius)?;
            self.stated_outsides += usize::from(done);
            return Ok(done);
        }
        let Some(face) = self.faces.get_mut(fi) else { return Ok(false) };
        let read = (std::mem::replace(&mut face.loops, kept), std::mem::replace(&mut face.outer, outer));
        let completed = self.complete_sphere_outside(fi, frame, radius, users, sides)?;
        if !completed && let Some(face) = self.faces.get_mut(fi) {
            (face.loops, face.outer) = read;
        }
        Ok(completed)
    }

    /// Loop `l` certainly has `other` on its left, both loops of one face on the sphere about `o`:
    /// the face, which reaches `other` without crossing `l`, is on that side of it too. Decided
    /// about the axis through a point of `other` ([`Self::sweep`]), the first of a few that tells:
    /// a loop that runs round it counter-clockwise has the point on its left, and one that does not
    /// go round has both ends of the axis on one side, on its left where it runs clockwise.
    ///
    /// A loop on one circle ([`Self::circle_run`]) needs no axis: its left is the side of its plane
    /// the circle turns counter-clockwise about. The axis would fail for two openings facing
    /// each other, where the other end of every axis through one rim lies on the other rim.
    fn beyond(&self, l: &[(u32, bool)], other: &[(u32, bool)], o: Vec3) -> bool {
        let Some(edge) = other.first().and_then(|u| self.edges.get(u.0 as usize)) else { return false };
        let Ok(c) = CurveEval::new(&edge.curve) else { return false };
        let [lo, hi] = edge.interval;
        let circle = self.circle_run(l);
        let reach = self.tol.max(edge.tolerance);
        let left = |s: f64| {
            let p = c.point(lo + (hi - lo) * s)?;
            if let Some((centre, turns_about, spread)) = circle {
                let height = (p - centre).dot(turns_about);
                // no other edge's plane puts the point on the other side
                let sure = reach + self.tol + spread * p.dist(centre);
                return (height.abs() > sure).then_some(height > 0.0);
            }
            let up = (p - o).normalized()?;
            let Sweep { turns, area, error } = self.sweep(l, &Perpendicular::about(o, up))?;
            match turns {
                0 => (area.abs() > error).then_some(area < 0.0),
                1 | -1 => Some(turns == 1),
                _ => None,
            }
        };
        [0.5, 0.25, 0.75].into_iter().find_map(left) == Some(true)
    }

    /// The centre of the circle all of loop `l`'s edges lie on, and the unit axis the loop runs
    /// counter-clockwise about, both of the first edge, with the most another edge's unit axis
    /// differs from that one (its centre is within the tolerance). `None` for any other loop.
    fn circle_run(&self, l: &[(u32, bool)]) -> Option<(Vec3, Vec3, f64)> {
        let mut run: Option<(Vec3, Vec3, f64)> = None;
        for &(e, forward) in l {
            let BCurve::Circle { frame, .. } = &self.edges.get(e as usize)?.curve else { return None };
            let centre = Vec3::from(frame.origin);
            let normal = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis)).normalized()?;
            let about = normal * if forward { 1.0 } else { -1.0 };
            // Great circles share their centre, so the planes are compared too.
            let Some((c, a, spread)) = &mut run else {
                run = Some((centre, about, 0.0));
                continue;
            };
            if c.dist(centre) > self.tol || a.dot(about) < 1.0 - 1e-12 {
                return None;
            }
            *spread = spread.max(a.dist(about));
        }
        run
    }

    /// Complete face `fi`, on a surface of revolution closed at both poles (an ellipsoid), when it
    /// is the outside of its loops, as [`Self::complete_sphere_outside`] does one on a sphere
    /// (#34324): every loop goes round neither pole, runs clockwise about the surface's natural
    /// normal, and has a face beside it that settles its way round ([`Self::patch_beside`]). The
    /// way it runs is told from its area in the angle about the axis and the height along it
    /// ([`Self::sweep`]), so only where the profile's height goes one way from pole to pole.
    /// The face gets the surface's seam as its outer bound, its loops being holes: the profile
    /// turned to the first quarter line clear of them, since a revolution's form starts on one
    /// ([`Self::band_seam`]). Returns whether the face was completed.
    ///
    /// A spindle torus's face is read on such a revolution too. On its inner sheet
    /// ([`spindle_inner_sheet`]) ∂u × ∂v points into the tube, and some files take the face's
    /// sense from out of the tube instead: a patch of it then runs clockwise about ∂u × ∂v, and
    /// the faces beside it agree with its loops either way. Where every face beside it is a
    /// cylinder or a cone, the walls of holes drilled in it, it is completed as the rest of the
    /// sheet. Beside any other face the loops say neither, so it is completed and noted, and
    /// [`Self::finish`] reads it as the patch, turned over, where the shell so completed encloses
    /// a volume of the wrong sign.
    fn complete_revolved_outside(&mut self, fi: usize, users: &HashMap<u32, Vec<(usize, bool)>>, sides: &HashMap<usize, bool>) -> R<bool> {
        let Some(face) = self.faces.get(fi) else { return Ok(false) };
        let origin = face.origin;
        let (Some(loops), Some(ax)) = (rims(face), axis(&face.surface)) else { return Ok(false) };
        let (Kind::Revolved(profile), [Some(first), Some(last)]) = (&ax.kind, ax.poles) else { return Ok(false) };
        let solidcore_record::brep::Natural::Range(a, b) = profile.natural() else { return Ok(false) };
        let points: Vec<Vec3> = match profile {
            BCurve::Spline { points, .. } => points.iter().map(|p| Vec3::from(*p)).collect(),
            BCurve::RationalSpline { homogeneous, .. } => homogeneous.iter().map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])).collect(),
            _ => return Ok(false),
        };
        // The profile's height goes the way its control points' does, where that is one way.
        let heights: Vec<f64> = points.iter().map(|p| (*p - ax.origin).dot(ax.z)).collect();
        let climbs = |way: f64| {
            let mut top = f64::NEG_INFINITY;
            heights.iter().all(|h| {
                let on = way * h >= top - self.tol;
                top = top.max(way * h);
                on
            })
        };
        let way = match (climbs(1.0), climbs(-1.0)) {
            (true, false) => 1.0,
            (false, true) => -1.0,
            _ => return Ok(false),
        };
        let round_wall =
            |gi: usize| gi == fi || self.faces.get(gi).is_some_and(|g| matches!(g.surface, BSurface::Cylinder { .. } | BSurface::Cone { .. }));
        let holes_only = loops.iter().flatten().all(|(e, _)| users.get(e).into_iter().flatten().all(|&(gi, _)| round_wall(gi)));
        let either_way = !holes_only && spindle_inner_sheet(profile, &ax, self.tol);
        if either_way && self.read_as_patch.contains(&origin) {
            return Ok(false);
        }
        let about = Perpendicular::new(&ax);
        for l in &loops {
            let hole = self.sweep(l, &about).is_some_and(|s| s.turns == 0 && way * s.area < -s.error);
            if !hole || !self.patch_beside(fi, std::slice::from_ref(l), users, sides, |_| false) {
                return Ok(false);
            }
        }
        let mut arcs = Vec::new();
        for &(e, _) in loops.iter().flatten() {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            arcs.extend(parts(edge.interval).flat_map(|on| about.pieces(&edge.curve, on, self.tol)).map(|p| p.blocked()));
        }
        let blocked = Blocked { arcs };
        // The profile's own angle: that of its control point farthest from the axis.
        let radius = |p: &Vec3| (*p - ax.origin).cross(ax.z).len();
        let Some(start) = points.iter().max_by(|p, q| radius(p).total_cmp(&radius(q))).map(|p| about.angle(*p)) else { return Ok(false) };
        let Some(u) = (0..4u8).map(|q| f64::from(q) * FRAC_PI_2).find(|u| blocked.clear(start + u)) else { return Ok(false) };
        let seam = self.seam_between([first, last], meridian(profile, ax.origin, ax.z, u)?, [a, b], &[])?;
        let Some(face) = self.faces.get_mut(fi) else { return Ok(false) };
        face.loops.splice(0..0, seam);
        face.outer = Some(0);
        face.extent = None;
        if either_way {
            self.completed_either_way.push(origin);
        }
        Ok(true)
    }

    /// Whether a face lies on a surface that has the inner sheet of a spindle torus
    /// ([`spindle_inner_sheet`]): only then can [`Self::finish`] need a second reading.
    pub(super) fn has_spindle_inner_sheet(&self) -> bool {
        self.faces
            .iter()
            .filter(|f| matches!(f.surface, BSurface::PlacedRevolution { .. }))
            .any(|f| axis(&f.surface).is_some_and(|ax| matches!(&ax.kind, Kind::Revolved(profile) if spindle_inner_sheet(profile, &ax, self.tol))))
    }

    /// Loop `l` on the sphere about `o` whose frame's axes are `x` and `y`, where it encloses a
    /// patch: its samples' points, and twice the area it encloses in (longitude, latitude), the
    /// longitude unwrapped along it. The sphere's natural normal is ∂u × ∂v, outward, so a loop
    /// that runs clockwise about it has a negative area. `None` for a loop that winds round the
    /// axis: it encloses a pole, not a patch. No area for a loop through a pole: every longitude
    /// is the pole, so the one measured there, and the way round taken past it, is rounding (#31934).
    fn sphere_patch(&self, l: &[(u32, bool)], o: Vec3, x: Vec3, y: Vec3, radius: f64) -> R<Option<(Vec<Vec3>, Option<f64>)>> {
        let z = x.cross(y);
        let mut through_pole = false;
        // Even along each edge: the mean of these points is where the sphere's pole is turned to, and
        // for a circle that is its middle.
        let points = self.loop_samples(l)?;
        let mut path: Vec<[f64; 2]> = Vec::new();
        for &(e, forward) in l {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
            for pole in [o + z * radius, o - z * radius] {
                through_pole = through_pole || self.at(self.start((e, forward))?, pole)? || self.through_at(e, pole)?.is_some();
            }
            let mut at = angle_samples(&edge.curve, edge.interval);
            if !forward {
                at.reverse();
            }
            at.pop();
            for t in at {
                let p = c.point(t).ok_or("edge point")?;
                let d = p - o;
                let h = d.dot(z);
                let q = [det::atan2(d.dot(y), d.dot(x)), det::atan2(h, (d - z * h).len())];
                let q = match path.last() {
                    Some(l) => [l[0] + wrap(q[0] - l[0]), q[1]],
                    None => q,
                };
                path.push(q);
            }
        }
        if through_pole {
            return Ok(Some((points, None)));
        }
        let (Some(first), Some(last)) = (path.first(), path.last()) else { return Ok(None) };
        // Back to the start.
        let back = [last[0] + wrap(first[0] - last[0]), first[1]];
        if (back[0] - first[0]).abs() > PI {
            return Ok(None);
        }
        let mut twice = 0.0;
        for (a, b) in path.iter().zip(path.iter().skip(1).chain(std::iter::once(&back))) {
            twice += a[0] * b[1] - b[0] * a[1];
        }
        Ok(Some((points, Some(twice))))
    }

    /// Complete face `fi`, on the sphere about `frame` of `radius`, when one of its bounds is a slit
    /// that is not the sphere's seam (a part of a meridian, or of any other curve, out and back,
    /// #34295) and the others are edge loops that each enclose a patch and run clockwise about the
    /// sphere's outward normal. The slit encloses nothing, so it is left out of the face
    /// ([`Self::drop_inner_slits`]); but it lies on the face, so it says which side of the loops
    /// the face is, as a vertex loop does ([`Self::complete_sphere_round_holes`]). Without it the
    /// face was taken for what one of its loops encloses, and turned over.
    ///
    /// The sphere is turned (any frame about its centre is the same surface) to put its upper pole
    /// at a point of the slit. About that axis a loop that does not wind has both poles on one
    /// side, so run clockwise it is a hole of the face, and a loop that winds the way u rises has
    /// the upper pole on its left, the face's side. Where no loop winds, the face gets the
    /// sphere's seam as its outer bound, clear of its loops; where one does, the face is a cap
    /// round the upper pole, and gets its seam to it later ([`Self::add_seams`]). Points along the
    /// slit are tried until one settles it.
    ///
    /// Every other mix is left as read: a loop that winds round the file's own axis (its way round
    /// says which pole the face covers), a loop that runs counter-clockwise, and a slit inside a
    /// loop's patch (the loop is written the wrong way round, and turning the face over is right).
    /// Returns whether the face was completed.
    fn complete_sphere_round_slit(&mut self, fi: usize, frame: &Frame, radius: f64, users: &HashMap<u32, Vec<(usize, bool)>>) -> R<bool> {
        let Some(face) = self.faces.get(fi) else { return Ok(false) };
        let (mut slits, mut loops): (Vec<(usize, Vec<(u32, bool)>)>, Vec<(usize, Vec<(u32, bool)>)>) = (Vec::new(), Vec::new());
        for (li, l) in face.loops.iter().enumerate() {
            let Bound::Edges(es) = l else { return Ok(false) };
            let alone = |e: u32| users.get(&e).is_some_and(|f| f.len() == 2 && f.iter().all(|&(g, _)| g == fi));
            match slit_path(es) {
                Some(path) if es.iter().all(|(e, _)| alone(*e)) => slits.push((li, path)),
                _ if es.is_empty() || super::seam_only(es) => return Ok(false),
                _ => loops.push((li, es.clone())),
            }
        }
        // A slit still marked outer is the sphere's seam ([`Self::mark_seam_outer`]).
        if slits.is_empty() || loops.is_empty() || slits.iter().any(|(li, _)| face.outer == Some(*li)) {
            return Ok(false);
        }
        let o = Vec3::from(frame.origin);
        let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
        for (_, l) in &loops {
            if !self.sphere_patch(l, o, x, y, radius)?.is_some_and(|(_, twice)| twice.is_none_or(|a| a < 0.0)) {
                return Ok(false);
            }
        }
        let mut points = Vec::new();
        for (e, _) in slits.iter().flat_map(|(_, path)| path).take(MAX_SLIT_POINTS) {
            let edge = self.edges.get(*e as usize).ok_or("edge reference")?;
            let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
            let [lo, hi] = edge.interval;
            for s in [0.5, 0.25, 0.75] {
                points.push(c.point(lo + (hi - lo) * s).ok_or("edge point")?);
            }
        }
        for p in points.into_iter().take(MAX_SLIT_POINTS) {
            let Some(up) = (p - o).normalized() else { continue };
            // Any x axis square to it: the file's own where it is farthest from it.
            let towards = [x, y, x.cross(y)].into_iter().min_by(|a, b| a.dot(up).abs().total_cmp(&b.dot(up).abs()));
            let Some((z, x)) = towards.and_then(|t| crate::kernel::square_frame(up, t)) else { continue };
            let y = z.cross(x);
            let seated = Frame { origin: frame.origin, x_axis: arr(x), y_axis: arr(y) };
            let surface = BSurface::Sphere { frame: seated.clone(), radius };
            let eval = SurfaceEval::new(&surface).map_err(|e| e.to_string())?;
            let Some(ax) = axis(&surface) else { continue };
            let poles = [o - z * radius, o + z * radius];
            let (mut round, mut settled) = (None, true);
            for (li, l) in &loops {
                settled = settled
                    && match self.winding(&eval, l, [Some(TAU), None], &poles)?[0] {
                        0 => self.sphere_patch(l, o, x, y, radius)?.is_some_and(|(_, twice)| twice.is_some_and(|a| a < 0.0)),
                        1 => round.replace(*li).is_none() && !self.through_pole(l, &ax),
                        _ => false,
                    };
            }
            if !settled {
                continue;
            }
            if let Some(li) = round {
                let Some(face) = self.faces.get_mut(fi) else { return Ok(false) };
                face.surface = surface;
                face.extent = None;
                face.outer = Some(li);
                return Ok(true);
            }
            let holes: Vec<Vec<(u32, bool)>> = loops.iter().map(|(_, l)| l.clone()).collect();
            let Some((seam, seated)) = self.sphere_seam_clear_of(&holes, &seated, z, radius, &[])? else { continue };
            let Some(face) = self.faces.get_mut(fi) else { return Ok(false) };
            face.loops.splice(0..0, seam);
            face.outer = Some(0);
            face.surface = BSurface::Sphere { frame: seated, radius };
            face.extent = None;
            return Ok(true);
        }
        Ok(false)
    }

    /// The seam of the sphere about `frame` (its axis along `unit`) of `radius`, clear of `loops`:
    /// the meridian from pole to pole, out and back, and the frame it is the start of. It stays
    /// where the frame has it when no loop reaches that angle about the axis; else the frame is
    /// turned about its axis to the middle of the widest range of angles no loop reaches. Both are
    /// decided on the angles the loops' Bézier pieces reach, widened by their rounding and the
    /// tolerance ([`Perpendicular::pieces`], as a band's seam is kept clear of its other loops): a
    /// loop through a pole reaches every angle. `at` are the vertices the file has at the poles,
    /// which the seam ends on. `None` where the loops leave no angle clear.
    fn sphere_seam_clear_of(
        &mut self,
        loops: &[Vec<(u32, bool)>],
        frame: &Frame,
        unit: Vec3,
        radius: f64,
        at: &[u32],
    ) -> R<Option<(Vec<Bound>, Frame)>> {
        let o = Vec3::from(frame.origin);
        let x = Vec3::from(frame.x_axis);
        let z = x.cross(Vec3::from(frame.y_axis));
        let about = Perpendicular::about(o, unit);
        let mut arcs = Vec::new();
        for &(e, _) in loops.iter().flatten() {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            arcs.extend(about.pieces(&edge.curve, edge.interval, self.tol).iter().map(Piece::blocked));
        }
        let blocked = Blocked { arcs };
        let (frame, z, x) = if blocked.clear(about.angle(o + x)) {
            (frame.clone(), z, x)
        } else {
            let Some(angle) = blocked.widest_clear() else { return Ok(None) };
            let towards = about.x * det::cos(angle) + about.y * det::sin(angle);
            let Some((z, x)) = crate::kernel::square_frame(unit, towards) else { return Ok(None) };
            // The poles are the same points; a vertex at one stays within its reach of it.
            for &v in at {
                if self.sphere_pole(v, o, z, radius)?.is_none() {
                    return Ok(None);
                }
            }
            (Frame { origin: frame.origin, x_axis: arr(x), y_axis: arr(z.cross(x)) }, z, x)
        };
        let poles: Vec<Bound> = at.iter().map(|v| Bound::Vertex(*v)).collect();
        let seam = self.whole_sphere(frame.origin, arr(z), arr(x), radius, &poles)?;
        Ok(Some((seam, frame)))
    }

    /// Which pole (0: south, 1: north) of the sphere about `o`, its axis `z`, vertex `v` is at.
    fn sphere_pole(&self, v: u32, o: Vec3, z: Vec3, radius: f64) -> R<Option<usize>> {
        let vertex = self.vertices.get(v as usize).ok_or("vertex reference")?;
        let (p, reach) = (Vec3::from(vertex.point), vertex.tolerance.max(self.tol));
        Ok([o - z * radius, o + z * radius].iter().position(|q| q.dist(p) <= reach))
    }

    /// Complete face `fi`, on the sphere about `frame` of `radius`, when its bounds are vertex
    /// loops at the sphere's poles and edge loops that each enclose a patch and run clockwise
    /// about the sphere's outward normal (#7075): a ball with holes that all miss its sphere's
    /// seam, which OpenCASCADE writes as a vertex loop at the pole and one loop for each hole,
    /// with no seam edge. A vertex loop is on its face, so the face holds the pole, and a loop
    /// that does not go round the axis has both poles on one side: the face is the sphere less
    /// the patches, all its loops holes. No loop winds, so it got no seam, and with no outer
    /// loop one hole was read as it, the face turned over and the other holes run backwards (a
    /// refused shell, or the patch inside the one hole for the face).
    ///
    /// The face gets the sphere's own seam as its outer bound: the meridian from pole to pole,
    /// out and back, through the pole's vertex ([`Assembly::whole_sphere`]), and the vertex
    /// loops leave it. The seam is kept clear of the loops ([`Self::sphere_seam_clear_of`]).
    ///
    /// Vertex loops off the poles are gone by here ([`Self::complete_sphere_round_points`]).
    /// Every other mix is left as read: a loop round the axis (one round rim has turned the
    /// sphere's axis into its hole in [`Assembly::add_face`], and gets its seam to the pole), a
    /// loop running counter-clockwise, or loops that leave no angle clear between them. Returns whether the
    /// face was completed.
    fn complete_sphere_round_holes(&mut self, fi: usize, frame: &Frame, radius: f64) -> R<bool> {
        let Some(face) = self.faces.get(fi) else { return Ok(false) };
        let o = Vec3::from(frame.origin);
        let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
        let z = x.cross(y);
        let Some(unit) = z.normalized() else { return Ok(false) };
        let (mut at, mut loops): (Vec<u32>, Vec<Vec<(u32, bool)>>) = (Vec::new(), Vec::new());
        let mut held = [false; 2];
        for l in &face.loops {
            match l {
                Bound::Vertex(v) => {
                    // One vertex loop at a pole at most: two there bound nothing more.
                    let Some(slot) = self.sphere_pole(*v, o, z, radius)?.and_then(|k| held.get_mut(k)) else { return Ok(false) };
                    if std::mem::replace(slot, true) {
                        return Ok(false);
                    }
                    at.push(*v);
                }
                Bound::Edges(es) if es.is_empty() || super::seam_only(es) => return Ok(false),
                Bound::Edges(es) => loops.push(es.clone()),
            }
        }
        if at.is_empty() || loops.is_empty() {
            return Ok(false);
        }
        // Every loop is a hole: it encloses a patch, clockwise about the outward normal.
        for l in &loops {
            if !self.sphere_patch(l, o, x, y, radius)?.is_some_and(|(_, twice)| twice.is_some_and(|a| a < 0.0)) {
                return Ok(false);
            }
        }
        let Some((seam, frame)) = self.sphere_seam_clear_of(&loops, frame, unit, radius, &at)? else { return Ok(false) };
        let Some(face) = self.faces.get_mut(fi) else { return Ok(false) };
        face.loops = seam.into_iter().chain(loops.into_iter().map(Bound::Edges)).collect();
        face.outer = Some(0);
        face.surface = BSurface::Sphere { frame, radius };
        face.extent = None;
        Ok(true)
    }

    /// The slit made the meridian seam of `surface` when it is a surface of revolution closed
    /// at both poles ([`Assembly::meridian_slit`]); `None` for any other surface, or for a closed
    /// meridian slit on an analytic/revolved horn torus (coincident poles) left for
    /// [`Assembly::split_at_poles`] and [`Assembly::reduce_pole_closed_seams`].
    fn closed_at_poles(&mut self, path: &[(u32, bool)], surface: &BSurface) -> R<Option<Option<Vec<(u32, bool)>>>> {
        let eval = SurfaceEval::new(surface).map_err(|e| e.to_string())?;
        match axis(surface).map_or_else(|| spline_axis(surface, &eval), |ax| Ok(Some(ax)))? {
            // Meridians run in v: a spline closed in v has none.
            Some(ax) if ax.kind.winds_in() == 0 && ax.poles.iter().all(Option::is_some) => {
                if !matches!(ax.kind, Kind::Iso { .. })
                    && let [Some(south), Some(north)] = ax.poles
                    && south.dist(north) <= self.tol
                    && let (Some(&first), Some(&last)) = (path.first(), path.last())
                    && self.start(first)? == self.end(last)?
                    && self.on_meridian(path, &ax, &eval)?
                {
                    return Ok(None);
                }
                Ok(Some(self.meridian_slit(path, &ax, &eval)?))
            }
            _ => Ok(None),
        }
    }

    /// Normalize seam-only loops on pole-closed surfaces of revolution (notably full horn tori,
    /// where a STEP `TOROIDAL_SURFACE` with `R = r` carries both a meridian seam and an interior
    /// parallel seam such as the outer equator). On the `PlacedRevolution` form `v` runs from
    /// pole to pole, so an interior parallel circle is a redundant cut inside `(v_min, v_max)`
    /// that pushes lifted pcurves outside the form's knot range. Dropping interior parallel seam
    /// edges used solely by that loop, ordering the remaining meridian edges from the lower pole
    /// to the upper and back, and aligning `u = 0` with the meridian gives a clean pole-to-pole
    /// seam loop covering the whole surface without an internal pole. Returns how many loops were
    /// normalized.
    pub(crate) fn reduce_pole_closed_seams(&mut self) -> R<usize> {
        let mut edge_uses: HashMap<u32, usize> = HashMap::new();
        for face in &self.faces {
            for l in &face.loops {
                if let Bound::Edges(es) = l {
                    for &(e, _) in es {
                        *edge_uses.entry(e).or_default() += 1;
                    }
                }
            }
        }
        let mut reduced = 0;
        for fi in 0..self.faces.len() {
            let Some(surface) = self.faces.get(fi).map(|f| f.surface.clone()) else { continue };
            let BSurface::PlacedRevolution { profile, origin, axis: rev_axis, matrix, forward } = &surface else { continue };
            let Some(ax) = axis(&surface) else { continue };
            let [Some(south), Some(north)] = ax.poles else { continue };
            let eval = SurfaceEval::new(&surface).map_err(|e| e.to_string())?;
            let Some((v_min, v_max)) = eval.domain().range.get(1).copied().flatten().filter(|(a, b)| a < b) else {
                continue;
            };
            let pv = eval.domain().period.get(1).copied().flatten().filter(|&p| p > 0.0);
            let wrap_v = |v: f64| pv.map_or(v, |p| v_min + (v - v_min).rem_euclid(p));
            let loop_count = self.faces.get(fi).map_or(0, |f| f.loops.len());
            for li in 0..loop_count {
                let Some(Bound::Edges(es)) = self.faces.get(fi).and_then(|f| f.loops.get(li)) else {
                    continue;
                };
                if !super::seam_only(es) || !es.iter().all(|(e, _)| edge_uses.get(e).copied() == Some(2)) {
                    continue;
                }
                let (mut unique, mut meridians, mut has_parallel, mut valid) = (Vec::new(), Vec::new(), false, true);
                for &(e, _) in es {
                    if !unique.contains(&e) {
                        unique.push(e);
                    }
                }
                for &e in &unique {
                    match self.classify_pole_closed_seam_edge(e, &ax, &eval, (v_min, v_max))? {
                        SeamEdgeKind::Meridian { u, radial2, forward, v_mid } => meridians.push((e, forward, v_mid, u, radial2)),
                        SeamEdgeKind::Parallel => has_parallel = true,
                        SeamEdgeKind::Other => {
                            valid = false;
                            break;
                        }
                    }
                }
                let Some(&(_, _, _, u_meridian, _)) = valid.then(|| meridians.iter().max_by(|a, b| a.4.total_cmp(&b.4))).flatten() else {
                    continue;
                };
                meridians.sort_by(|a, b| a.2.total_cmp(&b.2));
                let up: Vec<(u32, bool)> = meridians.iter().map(|&(e, fwd, _, _, _)| (e, fwd)).collect();
                let (Some(&first), Some(&last)) = (up.first(), up.last()) else { continue };
                if !self.on_meridian_at(&up, &ax, &eval, u_meridian)? || !self.at(self.start(first)?, south)? || !self.at(self.end(last)?, north)? {
                    continue;
                }
                let mut chained = true;
                for pair in up.windows(2) {
                    if let [a, b] = pair {
                        let mid = self.end(*a)?;
                        if mid != self.start(*b)? || self.at(mid, south)? || self.at(mid, north)? {
                            chained = false;
                            break;
                        }
                    }
                }
                if !chained {
                    continue;
                }
                let needs_turn = wrap(u_meridian).abs() > 1e-12;
                let mc = if needs_turn {
                    let Ok(r) = meridian(profile, ax.origin, ax.z, u_meridian) else { continue };
                    r
                } else {
                    (**profile).clone()
                };
                let Ok(mc_eval) = CurveEval::new(&mc) else { continue };
                // Re-parameterize the private meridian seam edges onto the revolution's own
                // profile so off-quarter-grid STEP curves lift to an exact linear pcurve.
                let (mut segs, mut prev) = (Vec::new(), v_min);
                for (idx, &(e, fwd)) in up.iter().enumerate() {
                    let (va, vb) = (self.start((e, fwd))?, self.end((e, fwd))?);
                    let next = if idx + 1 == up.len() {
                        Some(v_max)
                    } else {
                        eval.project(self.vpoint(vb)?, None, f64::INFINITY).map(|q| wrap_v(q[1])).filter(|&t| t > prev && t < v_max)
                    };
                    let Some(tb) = next.filter(|&t| t > prev) else {
                        segs.clear();
                        break;
                    };
                    let (mut gaps, mut ends_ok) = ([0.0; 2], true);
                    for ((slot, t), v) in gaps.iter_mut().zip([prev, tb]).zip([va, vb]) {
                        let Some(pt) = mc_eval.point(t) else {
                            ends_ok = false;
                            break;
                        };
                        let gap = pt.dist(self.vpoint(v)?);
                        if !(super::VERTEX_GAP_MARGIN * gap <= super::MAX_TOLERANCE) {
                            ends_ok = false;
                            break;
                        }
                        *slot = gap;
                    }
                    if !ends_ok {
                        segs.clear();
                        break;
                    }
                    segs.push((e, [va, vb], [prev, tb], gaps));
                    prev = tb;
                }
                if segs.len() != up.len() {
                    continue;
                }
                let up_oriented: Vec<(u32, bool)> = up.iter().map(|&(e, _)| (e, true)).collect();
                let mut down = up_oriented.clone();
                super::reverse(&mut down);
                let mut merged = down.clone();
                merged.extend(&up_oriented);
                let mut up_first = up_oriented;
                up_first.extend(down);
                let edges_changed = segs.iter().any(|&(e, vs, iv, _)| {
                    self.edges.get(e as usize).is_none_or(|edge| edge.curve != mc || edge.interval != iv || edge.vertices != vs)
                });
                if !has_parallel && !needs_turn && !edges_changed && (*es == merged || *es == up_first) {
                    continue;
                }
                for (e, vs, iv, gaps) in segs {
                    for (gap, v) in gaps.into_iter().zip(vs) {
                        if let Some(x) = self.vertices.get_mut(v as usize) {
                            x.tolerance = x.tolerance.max(super::VERTEX_GAP_MARGIN * gap);
                        }
                    }
                    if let Some(edge) = self.edges.get_mut(e as usize) {
                        (edge.curve, edge.interval, edge.vertices, edge.form) = (mc.clone(), iv, vs, None);
                    }
                }
                if let Some(face) = self.faces.get_mut(fi) {
                    if needs_turn {
                        let turned = BSurface::PlacedRevolution {
                            profile: Box::new(mc),
                            origin: *origin,
                            axis: *rev_axis,
                            matrix: *matrix,
                            forward: *forward,
                        };
                        (face.surface, face.extent) = (turned, None);
                    }
                    if let Some(Bound::Edges(slot)) = face.loops.get_mut(li) {
                        *slot = merged;
                    }
                    reduced += 1;
                }
                break;
            }
        }
        Ok(reduced)
    }

    /// Classifies an edge of a seam-only loop on a pole-closed surface as lying along a meridian
    /// (strictly monotone in `v`, recording its longitude at the sample farthest from the axis),
    /// along an interior constant-`v` parallel off both poles, or neither.
    fn classify_pole_closed_seam_edge(&self, e: u32, ax: &Axis, eval: &SurfaceEval, (v_min, v_max): (f64, f64)) -> R<SeamEdgeKind> {
        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
        let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
        let ([lo, hi], reach) = (edge.interval, self.tol.max(edge.tolerance));
        let mut samples = Vec::new();
        for k in 0..=SAMPLES {
            let t = lo + (hi - lo) * k as f64 / SAMPLES as f64;
            let p = c.point(t).ok_or("edge point")?;
            let at_pole = ax.poles.iter().flatten().any(|q| q.dist(p) <= reach);
            samples.push((p, at_pole));
        }

        // First check whether all non-pole samples lie on a single meridian (reading its angle at
        // the sample farthest from the axis) and move strictly monotonically in `v`.
        let pv = eval.domain().period.get(1).copied().flatten().filter(|&p| p > 0.0);
        let wrap_v = |v: f64| pv.map_or(v, |p| v_min + (v - v_min).rem_euclid(p));
        let radial_dist2 = |p: Vec3| {
            let d = p - ax.origin;
            (d - ax.z * d.dot(ax.z)).len2()
        };
        let farthest = samples
            .iter()
            .filter(|&&(_, at_pole)| !at_pole)
            .max_by(|(a, _), (b, _)| radial_dist2(*a).total_cmp(&radial_dist2(*b)))
            .and_then(|&(p, _)| eval.project(p, None, f64::INFINITY).map(|q| (q[0], radial_dist2(p))));
        let mut vs = Vec::new();
        let mut on_meridian = farthest.is_some();
        if let Some((u, _)) = farthest {
            for &(p, at_pole) in &samples {
                if at_pole {
                    continue;
                }
                let Some(q) = eval.project(p, None, f64::INFINITY) else {
                    on_meridian = false;
                    break;
                };
                let v = wrap_v(q[1]);
                if !eval.point([u, v]).is_some_and(|m| m.dist(p) <= reach) {
                    on_meridian = false;
                    break;
                }
                vs.push(v);
            }
        }
        if let Some((u, radial2)) = farthest
            && on_meridian
            && vs.len() >= 2
        {
            let inc = vs.windows(2).all(|w| matches!(w, [a, b] if a < b));
            let dec = vs.windows(2).all(|w| matches!(w, [a, b] if a > b));
            if inc || dec {
                let v_mid = vs.get(vs.len() / 2).copied().ok_or("meridian midpoint")?;
                return Ok(SeamEdgeKind::Meridian { u, radial2, forward: inc, v_mid });
            }
        }

        // Otherwise check whether all samples lie off both poles on a single interior parallel
        // `v = v_const` strictly inside `(v_min, v_max)`.
        if samples.iter().any(|&(_, at_pole)| at_pole) {
            return Ok(SeamEdgeKind::Other);
        }
        let mut v_const: Option<f64> = None;
        for &(p, _) in &samples {
            let Some(q) = eval.project(p, None, f64::INFINITY) else {
                return Ok(SeamEdgeKind::Other);
            };
            let v = *v_const.get_or_insert(wrap_v(q[1]));
            if !(v > v_min && v < v_max) || !eval.point([q[0], v]).is_some_and(|m| m.dist(p) <= reach) {
                return Ok(SeamEdgeKind::Other);
            }
        }
        Ok(if v_const.is_some() { SeamEdgeKind::Parallel } else { SeamEdgeKind::Other })
    }

    /// The sphere about `frame`'s centre with its upper pole at the slit's start and its x axis
    /// through the middle of the slit's middle edge; `None` where those coincide.
    fn seated(&self, path: &[(u32, bool)], frame: &Frame, radius: f64) -> R<Option<BSurface>> {
        let centre = Vec3::from(frame.origin);
        let first = *path.first().ok_or("empty slit")?;
        let Some(z) = (self.vpoint(self.start(first)?)? - centre).normalized() else { return Ok(None) };
        let &(e, _) = path.get(path.len() / 2).ok_or("empty slit")?;
        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
        let middle =
            CurveEval::new(&edge.curve).map_err(|m| m.to_string())?.point(0.5 * (edge.interval[0] + edge.interval[1])).ok_or("edge point")?;
        let off = middle - centre;
        let Some(x) = (off - z * off.dot(z)).normalized() else { return Ok(None) };
        Ok(Some(BSurface::Sphere { frame: Frame { origin: frame.origin, x_axis: arr(x), y_axis: arr(z.cross(x)) }, radius }))
    }

    /// The vertex use `u` ends at.
    fn end(&self, (e, forward): (u32, bool)) -> R<u32> {
        self.start((e, !forward))
    }

    /// Vertex `v` is at `p`, within its tolerance.
    fn at(&self, v: u32, p: Vec3) -> R<bool> {
        let x = self.vertices.get(v as usize).ok_or("vertex reference")?;
        Ok(Vec3::from(x.point).dist(p) <= self.tol.max(x.tolerance))
    }

    /// Every point of the path's edges lies on one meridian of the surface (the spline's
    /// boundary column for [`Kind::Iso`]), the poles apart.
    fn on_meridian(&self, path: &[(u32, bool)], ax: &Axis, eval: &SurfaceEval) -> R<bool> {
        let Some(u) = self.meridian_of(path, ax, eval)? else { return Ok(false) };
        self.on_meridian_at(path, ax, eval, u)
    }

    /// The longitude of the meridian the path's edges would lie on (the spline's boundary column
    /// for [`Kind::Iso`]); `None` for a path with no point off the poles.
    fn meridian_of(&self, path: &[(u32, bool)], ax: &Axis, eval: &SurfaceEval) -> R<Option<f64>> {
        Ok(match ax.kind {
            Kind::Iso { start, .. } => Some(start),
            _ => {
                // Choose the reference longitude at the non-pole sample farthest from the axis so
                // near-pole rounding is not magnified across the meridian.
                let mut best: Option<(f64, Vec3)> = None;
                for &(e, _) in path {
                    let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                    let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                    let ([lo, hi], reach) = (edge.interval, self.tol.max(edge.tolerance));
                    for k in 0..=SAMPLES {
                        let p = c.point(lo + (hi - lo) * k as f64 / SAMPLES as f64).ok_or("edge point")?;
                        if ax.poles.iter().flatten().any(|q| q.dist(p) <= reach) {
                            continue;
                        }
                        let d = p - ax.origin;
                        let r2 = (d - ax.z * d.dot(ax.z)).len2();
                        if best.is_none_or(|(b, _)| r2 > b) {
                            best = Some((r2, p));
                        }
                    }
                }
                best.and_then(|(_, p)| eval.project(p, None, f64::INFINITY).map(|q| q[0]))
            }
        })
    }

    /// Every non-pole sample of `path`'s edges lies on meridian `u` within each edge's tolerance.
    fn on_meridian_at(&self, path: &[(u32, bool)], ax: &Axis, eval: &SurfaceEval, u: f64) -> R<bool> {
        for &(e, _) in path {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
            let ([lo, hi], reach) = (edge.interval, self.tol.max(edge.tolerance));
            for k in 0..=SAMPLES {
                let p = c.point(lo + (hi - lo) * k as f64 / SAMPLES as f64).ok_or("edge point")?;
                if ax.poles.iter().flatten().any(|q| q.dist(p) <= reach) {
                    continue;
                }
                let Some(q) = eval.project(p, None, f64::INFINITY) else { return Ok(false) };
                if !eval.point([u, q[1]]).is_some_and(|m| m.dist(p) <= reach) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// A slit along a meridian of a surface closed at both poles, run on to them: the meridian
    /// from the lower pole to the upper (the slit's path, with a seam edge from each end of it
    /// that is not at its pole), then back. `None` when the slit is off every meridian.
    fn meridian_slit(&mut self, path: &[(u32, bool)], ax: &Axis, eval: &SurfaceEval) -> R<Option<Vec<(u32, bool)>>> {
        let (Some(south), Some(north)) = (ax.poles[0], ax.poles[1]) else { return Ok(None) };
        if !self.on_meridian(path, ax, eval)? {
            return Ok(None);
        }
        // How far up the meridian a vertex is: a pole's from its end, else its v.
        let height = |s: &Self, v: u32| -> R<f64> {
            Ok(if s.at(v, south)? {
                f64::NEG_INFINITY
            } else if s.at(v, north)? {
                f64::INFINITY
            } else {
                eval.project(s.vpoint(v)?, None, f64::INFINITY).ok_or("a slit vertex off its surface")?[1]
            })
        };
        let (first, last) = (*path.first().ok_or("empty slit")?, *path.last().ok_or("empty slit")?);
        let (ha, hb) = (height(self, self.start(first)?)?, height(self, self.end(last)?)?);
        if !(ha != hb) {
            return Ok(None);
        }
        // Up the meridian.
        let mut up = path.to_vec();
        if ha > hb {
            super::reverse(&mut up);
        }
        let (a, b) = (self.start(*up.first().ok_or("empty slit")?)?, self.end(*up.last().ok_or("empty slit")?)?);
        let pole_vertex = |s: &mut Self, p: Vec3| -> R<u32> {
            let v = index(s.vertices.len())?;
            s.vertices.push(Vertex { point: arr(p), tolerance: s.tol });
            Ok(v)
        };
        let mut merged = Vec::with_capacity(2 * up.len() + 4);
        if !self.at(a, south)? {
            let s = pole_vertex(self, south)?;
            let (seam, along) = self.seam_edge(a, s, ax, eval, true, None)?;
            merged.push((seam, !along));
        }
        merged.extend(up);
        if !self.at(b, north)? {
            let n = pole_vertex(self, north)?;
            merged.push(self.seam_edge(b, n, ax, eval, true, None)?);
        }
        let mut back = merged.clone();
        super::reverse(&mut back);
        merged.extend(back);
        Ok(Some(merged))
    }

    /// A slit along a circle of a torus (round its tube, or round its axis) made the torus's two
    /// seams: that circle closed from the slit's end round to its start, the way the slit runs,
    /// and the other circle through the start; the loop runs round the first, the second, the
    /// first back and the second back. `None` when the slit is off both circles.
    fn torus_slit(&mut self, path: &[(u32, bool)], frame: &Frame, major: f64) -> R<Option<Vec<(u32, bool)>>> {
        let (o, z) = (Vec3::from(frame.origin), Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis)));
        let (first, last) = (*path.first().ok_or("empty slit")?, *path.last().ok_or("empty slit")?);
        let (a, b) = (self.start(first)?, self.end(last)?);
        let (pa, pb) = (self.vpoint(a)?, self.vpoint(b)?);
        let off = pa - o;
        let h = off.dot(z);
        let Some(radial) = (off - z * h).normalized() else { return Ok(None) };
        // The circles through the slit's start, as centre and unit normal: round the tube in the
        // plane through the axis, and round the axis at the start's height.
        let tube = (o + radial * major, radial.cross(z));
        let ring = (o + z * h, z);
        let along = |s: &Self, (c, n): (Vec3, Vec3)| -> R<bool> {
            let r = (pa - c).len();
            for &(e, _) in path {
                let edge = s.edges.get(e as usize).ok_or("edge reference")?;
                let curve = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                let ([lo, hi], reach) = (edge.interval, s.tol.max(edge.tolerance));
                for k in 0..=SAMPLES {
                    let d = curve.point(lo + (hi - lo) * k as f64 / SAMPLES as f64).ok_or("edge point")? - c;
                    if !(d.dot(n).abs() <= reach && (d.len() - r).abs() <= reach) {
                        return Ok(false);
                    }
                }
            }
            Ok(true)
        };
        let (circle, other) = if along(self, tube)? {
            (tube, ring)
        } else if along(self, ring)? {
            (ring, tube)
        } else {
            return Ok(None);
        };
        let mut round = path.to_vec();
        if a != b {
            // On from the slit's end the way it arrives there, from a point of its last edge
            // just before.
            let (c, n) = circle;
            let edge = self.edges.get(last.0 as usize).ok_or("edge reference")?;
            let [lo, hi] = edge.interval;
            let t = if last.1 { hi - (hi - lo) / SAMPLES as f64 } else { lo + (hi - lo) / SAMPLES as f64 };
            let before = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?.point(t).ok_or("edge point")?;
            let Some(x) = (pb - c).normalized() else { return Ok(None) };
            let y = n.cross(x);
            let y = if (pb - before).dot(y) >= 0.0 { y } else { -y };
            let d = pa - c;
            let theta = det::atan2(d.dot(y), d.dot(x)).rem_euclid(TAU);
            let radius = (pb - c).len();
            if !(theta * radius > self.tol) {
                return Ok(None);
            }
            let rest = BCurve::Circle { frame: Frame { origin: arr(c), x_axis: arr(x), y_axis: arr(y) }, radius };
            round.push((self.new_edge(rest, [0.0, theta], [b, a])?, true));
        }
        let (c, n) = other;
        let Some(x) = (pa - c).normalized() else { return Ok(None) };
        let full = BCurve::Circle { frame: Frame { origin: arr(c), x_axis: arr(x), y_axis: arr(n.cross(x)) }, radius: (pa - c).len() };
        let second = self.new_edge(full, [0.0, TAU], [a, a])?;
        let mut back = round.clone();
        super::reverse(&mut back);
        let mut merged = round;
        merged.push((second, true));
        merged.extend(back);
        merged.push((second, false));
        Ok(Some(merged))
    }

    /// Join loop `li` of face `fi` to the pole the face covers: seam out and back.
    fn pole_seam(&mut self, fi: usize, li: usize, ax: &Axis, pole: Option<Vec3>, eval: &SurfaceEval) -> R<()> {
        let step = self.faces.get(fi).map_or(0, |f| f.origin);
        let Some(p) = pole else {
            return Err(format!("face #{step}: a face around an open surface of revolution with one bound"));
        };
        let Some(Bound::Edges(es)) = self.faces.get(fi).and_then(|f| f.loops.get(li)) else { return Err("loop reference".into()) };
        let es = es.clone();
        // Start at a vertex off the pole.
        let mut k = None;
        for (i, u) in es.iter().enumerate() {
            if self.vpoint(self.start(*u)?)?.dist(p) > self.tol {
                k = Some(i);
                break;
            }
        }
        let k = k.ok_or_else(|| format!("face #{step}: a loop around the axis on its pole"))?;
        let k = match ax.kind {
            Kind::Iso { start, .. } => return self.spline_pole_seam(fi, li, start, ax, p, eval),
            Kind::Ruled | Kind::Sphere(_) => self.once_start(fi, li, ax)?,
            // A revolution's seam lies on a quarter line, where its form starts ([`Self::band_seam`]):
            // the one at its profile.
            Kind::Revolved(_) => self.seam_start(fi, li, 0.0, ax, eval)?,
            _ => k,
        };
        self.join_to_pole(fi, li, k, ax, p, eval)
    }

    /// Join loop `li` of face `fi`, from its use `k`, to the pole at `p`: seam out and back.
    fn join_to_pole(&mut self, fi: usize, li: usize, k: usize, ax: &Axis, p: Vec3, eval: &SurfaceEval) -> R<()> {
        let ring = self.rotated(fi, li, k)?;
        let a = self.start(*ring.first().ok_or("empty loop")?)?;
        // The face's vertex loop at the pole, if it has one, else a new vertex there.
        let face = self.faces.get(fi).ok_or("face reference")?;
        let at_pole = face.loops.iter().enumerate().find_map(|(i, l)| match l {
            Bound::Vertex(v) => self.vertices.get(*v as usize).filter(|x| Vec3::from(x.point).dist(p) <= self.tol.max(x.tolerance)).map(|_| (i, *v)),
            Bound::Edges(_) => None,
        });
        let b = match at_pole {
            Some((_, v)) => v,
            None => {
                let v = index(self.vertices.len())?;
                self.vertices.push(Vertex { point: arr(p), tolerance: self.tol });
                v
            }
        };
        let (seam, along) = self.seam_edge(a, b, ax, eval, false, Some(p))?;
        let mut merged = ring;
        merged.push((seam, along));
        merged.push((seam, !along));
        let face = self.faces.get_mut(fi).ok_or("face reference")?;
        if let Some(l) = face.loops.get_mut(li) {
            *l = Bound::Edges(merged);
        }
        if let Some((i, _)) = at_pole {
            remove_loop(face, i, li);
        }
        Ok(())
    }

    /// [`Self::pole_seam`] on a closed spline, whose boundary line (at `start`) the seam runs along.
    /// The rim may meet that line more than once, as a band's may ([`Self::spline_band_seam`]): the
    /// face is on the line from the pole to the rim's first crossing seen from there, and a seam
    /// from another one would run out of the face. Where a loop only touches the line the surface
    /// is started on another one first ([`Self::started_clear_of_touches`]). A rim whose meetings
    /// are not told gets its seam where it had it before ([`Self::seam_start`]).
    fn spline_pole_seam(&mut self, fi: usize, li: usize, start: f64, ax: &Axis, p: Vec3, eval: &SurfaceEval) -> R<()> {
        let seam = SeamLine::new(ax, eval)?.ok_or("a spline seam without its boundary line")?;
        let meetings = match self.spline_meetings(fi, &[li], ax, eval) {
            Ok(found) => found,
            Err(_) => {
                super::go_on()?;
                Vec::new()
            }
        };
        if (self.any_touch(fi, &meetings, &seam)? || self.another_loop_touches(fi, &[li], ax, eval, &seam)?)
            && let Some(Restart { surface, eval, ax, at: [at] }) = self.started_clear_of_touches(fi, [li], ax, eval)?
        {
            self.start_surface_anew(fi, surface)?;
            let v = self.vertex_at(&at)?;
            let k = self.use_at(fi, li, v)?;
            return self.join_to_pole(fi, li, k, &ax, p, &eval);
        }
        let k = match self.meeting_nearest_pole(fi, &meetings, ax, p, &seam)? {
            Some(at) => {
                let v = self.vertex_at(&at)?;
                self.use_at(fi, li, v)?
            }
            None => self.seam_start(fi, li, start, ax, eval)?,
        };
        self.join_to_pole(fi, li, k, ax, p, eval)
    }

    /// Of a cap's rim's `meetings` with its spline's boundary line (in order along it), the first
    /// from the pole at `p` that is no touch, or the first where all are. Of those found at that
    /// place the one of the least `order`, a vertex where there is one: a vertex off the surface is
    /// on the line within its own distance from it ([`Self::seam_position`]), and a crossing that
    /// near is the same place. `None` where all the meetings are at one place, which
    /// [`Self::seam_start`] finds itself, and where the pole is not at one end of the line alone.
    fn meeting_nearest_pole(&self, fi: usize, meetings: &[SplineMeeting], ax: &Axis, p: Vec3, seam: &SeamLine<'_>) -> R<Option<SplineMeeting>> {
        let [first, last] = ax.poles.map(|pole| pole.is_some_and(|q| q.dist(p) <= self.tol));
        if first == last {
            return Ok(None);
        }
        let mut from_pole = meetings.to_vec();
        if last {
            from_pole.reverse();
        }
        let mut nearest = from_pole.first().copied();
        for at in &from_pole {
            super::go_on()?;
            if !self.touches_at(fi, at, meetings, seam)? {
                nearest = Some(*at);
                break;
            }
        }
        let Some(place) = nearest.and_then(|at| seam.line.point(at.across)) else { return Ok(None) };
        let there = |m: &SplineMeeting| {
            let off = m.vertex.and_then(|v| {
                let q = self.vpoint(v).ok()?;
                let foot = seam.eval.point(seam.eval.project(q, None, f64::INFINITY)?)?;
                Some(foot.dist(q).min(super::MAX_TOLERANCE))
            });
            let reach = off.map_or(self.tol, |off| off.max(self.tol));
            seam.line.point(m.across).is_some_and(|q| q.dist(place) <= reach)
        };
        if meetings.iter().all(there) {
            return Ok(None);
        }
        Ok(from_pole.iter().filter(|m| there(m)).min_by_key(|m| m.order).copied())
    }

    /// The use of loop `li` of face `fi` (a cap round a cone's or a sphere's pole) where its seam
    /// to the pole starts: at an angle about the axis the loop passes only once
    /// ([`Assembly::blocked_angles`]: every piece's angle runs one way there and no other piece
    /// reaches it), so the loop followed from the seam covers exactly one turn. A loop that turns
    /// back partway round (an edge across a drill point cut by another) covers the angles it
    /// turns back over three times; a seam among them left it more than a turn wide, which reads
    /// as a face winding round its axis. The first vertex at such an angle, else the loop split
    /// in the middle of the widest range of them. Where the pieces leave no angle known to be
    /// passed once (a piece whose hull reaches round the axis), the first vertex off the pole, as
    /// every cap had it before.
    fn once_start(&mut self, fi: usize, li: usize, ax: &Axis) -> R<usize> {
        let Some(Bound::Edges(es)) = self.faces.get(fi).and_then(|f| f.loops.get(li)) else { return Err("loop reference".into()) };
        let es = es.clone();
        let blocked = self.blocked_angles(fi, li, li, ax)?.ok_or("a cap's loop winds round its axis")?;
        let frame = Perpendicular::new(ax);
        let off_pole = |s: &Self, v: u32| -> R<bool> {
            let x = s.vertices.get(v as usize).ok_or("vertex reference")?;
            Ok(!ax.poles.iter().flatten().any(|p| Vec3::from(x.point).dist(*p) <= s.tol.max(x.tolerance)))
        };
        let mut first = None;
        for (k, u) in es.iter().enumerate() {
            let v = self.start(*u)?;
            if !off_pole(self, v)? {
                continue;
            }
            if first.is_none() {
                first = Some((k, v));
            }
            if blocked.clear(frame.angle(self.vpoint(v)?)) {
                return Ok(k);
            }
        }
        let (k, _) = first.ok_or("a loop around the axis on its pole")?;
        let Some(middle) = blocked.widest_clear() else { return Ok(k) };
        // No blocked arc reaches that angle, so the loop passes it on one piece, whose angle runs
        // one way and spans under half a turn: the kernel solves where it reaches the angle on
        // the piece itself. Sampling the edge instead missed it near a pole, where the angle
        // turns fast along the edge (a radian between samples on an edge 0.6 mm from a sphere's
        // pole).
        for &(e, _) in &es {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            let Some((form, _)) = nurbs_form(&edge.curve, edge.interval) else { continue };
            let form = CurveEval::new(&form).map_err(|m| m.to_string())?;
            for piece in frame.pieces(&edge.curve, edge.interval, self.tol) {
                if piece.runs.is_none() || (Blocked { arcs: vec![piece.arc] }).clear(middle) {
                    continue;
                }
                let Some((true, p, x)) = ruling_crossing(&frame, &form, piece.on, middle)? else { continue };
                let [e0, e1] = edge.vertices;
                if let Some(v) = [e0, e1].into_iter().find(|&v| self.vpoint(v).is_ok_and(|q| q.dist(p) <= self.tol)) {
                    return self.use_at(fi, li, v);
                }
                let Some(t) = self.edge_parameter(e, x, p)? else { continue };
                let v = self.split_edge(e, t)?;
                return self.use_at(fi, li, v);
            }
        }
        Err(unsupported("a loop round a pole that misses its seam's angle"))
    }

    /// Vertex `vb`, which the file puts a hair off the ruling through vertex `va` (within the
    /// tolerance, as two loops' start vertices written to their own rounding are), moved onto that
    /// ruling at its own height. The seam is then the ruling itself, an isoline of the surface,
    /// with a vertex at each end. Left as the line between the two points, it slants across the
    /// surface's seam by that hair, so the vertex that is off the seam line is a vertex "near the
    /// seam" to SMLib's check ("Face Near missing Seam"), which the isoline's end vertices are
    /// not. The vertex's tolerance is raised to cover its move and the ends of the edges that
    /// already meet it, as a new edge's covers its gap.
    /// A vertex already on the ruling (to 1e-10 mm), or one the surface cannot place there, stays as it is,
    /// and so does one whose move would put an end of an edge at it over [`super::MAX_TOLERANCE`] away.
    fn seat_on_ruling(&mut self, va: u32, vb: u32, d: usize, eval: &SurfaceEval) -> R<()> {
        let (pa, pb) = (self.vpoint(va)?, self.vpoint(vb)?);
        let Some(qa) = eval.project(pa, None, f64::INFINITY) else { return Ok(()) };
        let Some(mut q) = eval.project(pb, Some(qa), f64::INFINITY) else { return Ok(()) };
        let (Some(&ua), Some(slot)) = (qa.get(d), q.get_mut(d)) else { return Ok(()) };
        // Along the ruling's own angle, by the short way round when the two sit either side of
        // the surface's period.
        *slot += wrap(ua - *slot);
        let Some(on) = eval.point(q) else { return Ok(()) };
        let gap = on.dist(pb);
        if !(gap > 1e-10 && gap <= self.tol) {
            return Ok(());
        }
        // The edges already ending at the vertex keep their ends where they were: its tolerance
        // covers each end's distance from where the vertex now is, as `new_edge` covers a new one's.
        let mut farthest = gap;
        for e in self.edges.iter().filter(|e| e.vertices.contains(&vb)) {
            let c = CurveEval::new(&e.curve).map_err(|m| m.to_string())?;
            for (t, v) in e.interval.into_iter().zip(e.vertices) {
                if v == vb {
                    let end = c.point(t).ok_or("edge end")?;
                    farthest = farthest.max(end.dist(on));
                }
            }
        }
        if !(farthest <= super::MAX_TOLERANCE) {
            return Ok(());
        }
        let x = self.vertices.get_mut(vb as usize).ok_or("vertex reference")?;
        x.point = arr(on);
        x.tolerance = x.tolerance.max(super::vertex_cover(farthest, 0.0));
        Ok(())
    }

    /// Join loops `la` (running +u) and `lb` (running −u) of face `fi` by a seam.
    fn band_seam(&mut self, fi: usize, la: usize, lb: usize, ax: &Axis, eval: &SurfaceEval, splits: &mut usize) -> R<()> {
        // The parameter the loops wind in: u, or v round a torus's tube.
        let d = ax.kind.winds_in();
        let angle = |s: &Self, v: u32| -> R<f64> {
            let p = s.vpoint(v)?;
            eval.project(p, None, f64::INFINITY).and_then(|q| q.get(d).copied()).ok_or_else(|| "a vertex off its surface".to_string())
        };
        let (Some(Bound::Edges(a_es)), Some(Bound::Edges(b_es))) =
            (self.faces.get(fi).and_then(|f| f.loops.get(la)), self.faces.get(fi).and_then(|f| f.loops.get(lb)))
        else {
            return Err("loop reference".into());
        };
        let (a_es, b_es) = (a_es.clone(), b_es.clone());
        // Angles agree within the tolerance at the radius they are at.
        let close = |s: &Self, va: u32, vb: u32| -> R<bool> {
            let (ua, ub) = (angle(s, va)?, angle(s, vb)?);
            let r = match &ax.kind {
                // Round the tube the angle is the tube's, at the tube's radius at most.
                Kind::TorusTube => match &s.faces.get(fi).map(|f| &f.surface) {
                    Some(BSurface::Torus { minor_radius, .. }) => *minor_radius,
                    _ => 0.0,
                },
                _ => {
                    let p = s.vpoint(va)? - ax.origin;
                    (p - ax.z * p.dot(ax.z)).len()
                }
            };
            Ok(wrap(ua - ub).abs() * r <= s.tol)
        };
        // A face that winds round its axis more than a turn (a thread's crest between its two
        // helices, run on into the plain cylinder past the thread's end): one of its loops,
        // followed from its start, goes round more than once, so it reaches every angle more than
        // once and no angle is clear of it; its seam is found along the ruling instead.
        let mut wound = false;
        if ax.kind == Kind::Ruled {
            for li in [la, lb] {
                wound |= self.loops_extent(fi, Some(li))?.is_some_and(crate::kernel::form::winds);
            }
        }
        if wound {
            return self.wound_band_seam(fi, la, lb, ax, eval, splits);
        }
        if let Kind::Iso { .. } = ax.kind {
            return self.spline_band_seam(fi, la, lb, ax, eval, splits);
        }
        // The seam must be an edge of the face as it stands: longer than its tolerance (an edge
        // no smaller than its tube, Edge 7), and meeting no other loop of the face (one it crossed
        // was cut in two, and the face lost). The angles about the axis those loops can reach
        // are blocked; the seam runs from the first vertex of the two loops (pairs at one angle
        // first, then loop A's, then loop B's) at a clear angle where the band is wide enough,
        // else from the middle of the widest clear range, both loops split there.
        let frame = Perpendicular::new(ax);
        // A seam round the axis of a torus, between rims round its tube, runs at one tube angle:
        // the angle `blocked` and the seam are then told in. Where the other loops leave no such
        // angle clear (or their hulls are too coarse to tell), none is taken as blocked.
        let tube = match self.faces.get(fi).map(|f| &f.surface) {
            Some(BSurface::Torus { major_radius, .. }) if ax.kind == Kind::TorusTube => Some(*major_radius),
            _ => None,
        };
        let blocked = match tube {
            Some(major) => Some(self.tube_blocked(fi, la, lb, &frame, major)?).filter(|b| b.widest_clear().is_some()),
            None => self.blocked_angles(fi, la, lb, ax)?,
        };
        let seam_angle = |p: Vec3| tube.map_or_else(|| frame.angle(p), |major| frame.tube_angle(p, major));
        let first = self.start(*a_es.first().ok_or("empty loop")?)?;
        // The surface's parameter `d` at an angle about the axis: offset from the frame's angle
        // by that of A's first vertex (both measured right-handed about the axis, or both round
        // the tube).
        let offset = angle(self, first)? - seam_angle(self.vpoint(first)?);
        if let Kind::Revolved(_) = ax.kind {
            // A revolution's form starts on the quarter line its seam lies in (`brep::form`: a
            // whole turn is the four quarters from the one it starts in), and its frame cannot
            // be turned to start at a seam elsewhere (`frames`): a seam off a quarter line leaves
            // its second use past the form's end. Its seam is the meridian on the first quarter
            // line no other loop reaches, both loops starting there, split where they don't.
            let start = (0..4u8)
                .map(|q| f64::from(q) * FRAC_PI_2)
                .find(|u| blocked.as_ref().is_none_or(|b| b.clear(u - offset)))
                .ok_or_else(|| unsupported("a band round a revolved surface whose other loops reach each of its quarter lines"))?;
            let i = self.seam_start(fi, la, start, ax, eval)?;
            let j = self.seam_start(fi, lb, start, ax, eval)?;
            *splits += 2;
            if *splits > MAX_SPLITS {
                return Err(format!("more than {MAX_SPLITS} edges split for seams"));
            }
            return self.join_by_seam(fi, la, lb, i, j, ax, eval);
        }
        let clear = |s: &Self, v: u32| -> R<bool> {
            let a = seam_angle(s.vpoint(v)?);
            Ok(blocked.as_ref().is_none_or(|b| b.clear(a)))
        };
        let long = |s: &Self, va: u32, pb: Vec3| -> R<bool> { Ok(s.vpoint(va)?.dist(pb) > s.tol) };
        // Round a torus's tube a seam may also run along or cross a rim that doubles back through
        // its tube angle: seams proved clear of both rims come first, in the same order. The first
        // pair and vertex that are not proved so are held, for where no seam is.
        let mut pair = None;
        let mut held_pair = None;
        'search: for (i, ua) in a_es.iter().enumerate().take(100) {
            let va = self.start(*ua)?;
            for (j, ub) in b_es.iter().enumerate().take(100) {
                let vb = self.start(*ub)?;
                if close(self, va, vb)? && clear(self, va)? && long(self, va, self.vpoint(vb)?)? {
                    if self.clear_of_rims(fi, [la, lb], ax, self.vpoint(va)?, self.vpoint(vb)?)? {
                        pair = Some((i, j));
                        break 'search;
                    }
                    held_pair.get_or_insert((i, j));
                }
            }
        }
        if let Some((i, j)) = pair {
            if ax.kind == Kind::Ruled {
                let (va, vb) = (self.start(*a_es.get(i).ok_or("loop reference")?)?, self.start(*b_es.get(j).ok_or("loop reference")?)?);
                let off_quarter = |u: f64| (u - (u / FRAC_PI_2).round() * FRAC_PI_2).abs();
                if off_quarter(angle(self, vb)?) < off_quarter(angle(self, va)?) {
                    self.seat_on_ruling(vb, va, d, eval)?;
                } else {
                    self.seat_on_ruling(va, vb, d, eval)?;
                }
            }
            return self.join_by_seam(fi, la, lb, i, j, ax, eval);
        }
        // A vertex of one loop and where the ruling (or meridian) through it meets the other.
        let mut from_vertex = None;
        let mut held_vertex = None;
        'vertex: for (from, onto) in [(la, lb), (lb, la)] {
            let (mine, theirs) = if from == la { (&a_es, &b_es) } else { (&b_es, &a_es) };
            for (k, u) in mine.iter().enumerate().take(100) {
                let v = self.start(*u)?;
                if !clear(self, v)? {
                    continue;
                }
                let target = angle(self, v)?;
                if let Some((e, t, p)) = self.meets(theirs, d, target, ax.period, eval)?
                    && long(self, v, p)?
                {
                    let (pa, pb) = if from == la { (self.vpoint(v)?, p) } else { (p, self.vpoint(v)?) };
                    if self.clear_of_rims(fi, [la, lb], ax, pa, pb)? {
                        from_vertex = Some((from, onto, k, e, t));
                        break 'vertex;
                    }
                    held_vertex.get_or_insert((from, onto, k, e, t));
                }
            }
        }
        // Then, round the tube, a clear angle whose seam is proved clear of the rims: the middle
        // of the widest range first, then 32 spread round the tube.
        let mut clear_middle = None;
        if let (None, Some(_), Some(b)) = (&from_vertex, tube, &blocked) {
            for c in b.widest_clear().into_iter().chain((0..32u8).map(|k| f64::from(k) * (TAU / 32.0))) {
                if !b.clear(c) {
                    continue;
                }
                let (Some((.., pa)), Some((.., pb))) =
                    (self.meets(&a_es, d, c + offset, ax.period, eval)?, self.meets(&b_es, d, c + offset, ax.period, eval)?)
                else {
                    continue;
                };
                if b.clear(seam_angle(pa)) && b.clear(seam_angle(pb)) && pa.dist(pb) > self.tol && self.clear_of_rims(fi, [la, lb], ax, pa, pb)? {
                    clear_middle = Some(c);
                    break;
                }
            }
        }
        if from_vertex.is_none() && clear_middle.is_none() {
            if let Some((i, j)) = held_pair {
                return self.join_by_seam(fi, la, lb, i, j, ax, eval);
            }
            from_vertex = held_vertex;
        }
        *splits += 1;
        if *splits > MAX_SPLITS {
            return Err(format!("more than {MAX_SPLITS} edges split for seams"));
        }
        let (i, j) = match from_vertex {
            Some((from, onto, k, e, t)) => {
                let v = self.split_edge(e, t)?;
                let at = self.use_at(fi, onto, v)?;
                if from == la { (k, at) } else { (at, k) }
            }
            None => {
                let middle = match clear_middle.map(Some).or_else(|| blocked.as_ref().map(Blocked::widest_clear)) {
                    Some(Some(m)) => m,
                    // No ruling from rim to rim misses the other loops: the seam runs through them.
                    Some(None) if ax.kind == Kind::Ruled => return self.seam_through_loops(fi, la, lb, ax, eval, splits),
                    _ => return Err(unsupported("a band whose other loops leave its seam no angle")),
                };
                let target = middle + offset;
                let (ea, ta, pa) = self.meets(&a_es, d, target, ax.period, eval)?.ok_or_else(|| unsupported("a band whose bounds share no angle"))?;
                let (eb, tb, pb) = self.meets(&b_es, d, target, ax.period, eval)?.ok_or_else(|| unsupported("a band whose bounds share no angle"))?;
                // Both points at the clear angle chosen: the surface's parameter runs the way
                // the angle does.
                if !(blocked.as_ref().is_none_or(|b| b.clear(seam_angle(pa)) && b.clear(seam_angle(pb)))) {
                    return Err(unsupported("a band whose seam's angle meets its other loops"));
                }
                if !(pa.dist(pb) > self.tol) {
                    return Err("a seam of no length".into());
                }
                *splits += 1;
                let va = self.split_edge(ea, ta)?;
                let vb = self.split_edge(eb, tb)?;
                (self.use_at(fi, la, va)?, self.use_at(fi, lb, vb)?)
            }
        };
        self.join_by_seam(fi, la, lb, i, j, ax, eval)
    }

    /// The seam of band face `fi` on a cylinder or cone when the face winds round its axis more
    /// than a turn, between its loops `la` (running +u, the face above it along the axis) and `lb`
    /// (running −u, the face below it). Every angle meets the loops more than once, so the seam is
    /// placed on the ruling itself: from a vertex of one loop where the loop runs its own way on
    /// both sides (so the face lies along the ruling towards the other loop), the ruling's
    /// crossings with every loop of the face are found on the Bézier pieces of their edges' NURBS
    /// forms, and the seam runs to the nearest, which must be on the other loop. The open segment
    /// between then meets no loop, so it lies in the face: the regions off the face beyond a loop
    /// are bounded by that loop alone. A piece whose angle is not monotone, or one that comes within
    /// its pad of the ruling's angle without crossing it between its ends, may meet the ruling
    /// anywhere over the heights [`meets`] gives it, none of which may be on the seam. A ruling
    /// that crosses the other loop within a piece's pad of a joint between two of its pieces (a knot
    /// of a helix, the next quarter of a circle) has the piece across the joint come that near
    /// without crossing: where both run one way round the axis the loop passes the ruling once
    /// there, and that piece is the loop going on from the seam's end, no matter unless it reaches
    /// back along the seam from there by more than the tolerance; nor is a wall along the ruling
    /// that starts where the seam ends. Vertices are tried in loop order,
    /// `la`'s first.
    fn wound_band_seam(&mut self, fi: usize, la: usize, lb: usize, ax: &Axis, eval: &SurfaceEval, splits: &mut usize) -> R<()> {
        let frame = Perpendicular::new(ax);
        let height = |p: Vec3| (p - ax.origin).dot(ax.z);
        let (loops, points) = self.uses_about(fi, &frame)?;
        // Candidate starts: (loop, use) whose start vertex has the loop's way on both sides.
        let mut starts = Vec::new();
        for (from, way) in [(la, 1i8), (lb, -1i8)] {
            let Some((_, uses)) = loops.iter().find(|(li, _)| *li == from) else { return Err("loop reference".into()) };
            for k in 0..uses.len().min(100) {
                let before = uses.get(k.checked_sub(1).unwrap_or(uses.len().saturating_sub(1))).and_then(|u| u.pieces.last());
                let after = uses.get(k).and_then(|u| u.pieces.first());
                if before.is_some_and(|p| p.runs == Some(way)) && after.is_some_and(|p| p.runs == Some(way)) {
                    starts.push((from, k));
                }
            }
        }
        for (from, k) in starts {
            let (onto, up) = if from == la { (lb, 1.0) } else { (la, -1.0) };
            let Some((_, uses)) = loops.iter().find(|(li, _)| *li == from) else { continue };
            let Some(u) = uses.get(k) else { continue };
            let v = self.start((u.edge, u.forward))?;
            let pv = self.vpoint(v)?;
            let theta = frame.angle(pv);
            // Signed distance along the ruling from the vertex, towards the other loop.
            let along = |h: f64| up * (h - height(pv));
            let before = k.checked_sub(1).unwrap_or(uses.len().saturating_sub(1));
            // The nearest crossing on the other loop (distance, edge, its point), and the nearest
            // reach of anything else along the ruling (from the vertex on, or straddling it).
            let mut nearest: Option<(f64, u32, Vec3, f64)> = None;
            let mut other = f64::INFINITY;
            // The other loop's pieces counted along it: the place and way of the one its nearest
            // crossing is on, those that may meet the ruling without crossing it (place, way,
            // reach), and how many it has.
            let mut crossed: Option<(usize, Option<i8>)> = None;
            let mut doubtful: Vec<(usize, Option<i8>, f64)> = Vec::new();
            let mut count = 0usize;
            for &p in &points {
                let d = along(height(p));
                if !(Blocked { arcs: vec![frame.point_arc(p, self.tol)] }).clear(theta) && d > -self.tol {
                    other = other.min(d.max(0.0));
                }
            }
            for (li, luses) in &loops {
                let mut place = 0usize;
                for (ui, w) in luses.iter().enumerate() {
                    let last = w.pieces.len().saturating_sub(1);
                    for (pi, piece) in w.pieces.iter().enumerate() {
                        let here = place;
                        place += 1;
                        // The vertex's own pieces meet the ruling there only (monotone, under half
                        // a turn).
                        if *li == from && ((ui == k && pi == 0) || (ui == before && pi == last)) {
                            continue;
                        }
                        match meets(&frame, &w.form, piece, theta, height, along, self.tol)? {
                            Meets::Clear => {}
                            Meets::Once { d, p, x } if *li == onto => {
                                // Behind the vertex it is no matter, unless it touches it.
                                if d > 0.0 {
                                    if nearest.is_none_or(|(n, ..)| d < n) {
                                        nearest = Some((d, w.edge, p, x));
                                        crossed = Some((here, piece.runs));
                                    }
                                } else if d > -self.tol {
                                    other = 0.0;
                                }
                            }
                            // Another loop's crossing, at its one point.
                            Meets::Once { d, .. } => {
                                other = other.min(if d > -self.tol { d.max(0.0) } else { f64::INFINITY });
                            }
                            // The other loop's own: judged once its nearest crossing is known.
                            Meets::Hull(Some(reach)) if *li == onto => doubtful.push((here, piece.runs, reach)),
                            Meets::Hull(reach) => other = other.min(reach.unwrap_or(f64::INFINITY)),
                        }
                    }
                }
                if *li == onto {
                    count = place;
                }
            }
            let Some((d, e, p, x)) = nearest else { continue };
            for (place, runs, reach) in doubtful {
                // The piece next along the loop to the one crossed, both running one way round
                // the axis: their angle is monotone through the joint between them, so the loop
                // passes the ruling once, at the crossing, and this piece is the loop going on
                // from there. It is on the seam only where it reaches back along it.
                let goes_on = crossed.is_some_and(|(at, way)| {
                    let apart = at.abs_diff(place);
                    // (or a piece that runs no one way, a wall along the ruling, from the
                    // vertex where the seam ends)
                    way.is_some() && (way == runs || runs.is_none()) && (apart == 1 || apart.checked_add(1) == Some(count))
                });
                if !(goes_on && reach > d - self.tol) {
                    other = other.min(reach);
                }
            }
            // Anything else at the crossing or before it: another loop, a doubtful piece, or a
            // crossing of the other loop's own short of where the seam would end.
            if !(d > self.tol) || other <= d + self.tol {
                continue;
            }
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            let [e0, e1] = edge.vertices;
            let at_vertex = [e0, e1].into_iter().find(|&x| self.vpoint(x).is_ok_and(|q| q.dist(p) <= self.tol));
            let vb = match at_vertex {
                Some(x) => x,
                None => {
                    let Some(t) = self.edge_parameter(e, x, p)? else { continue };
                    *splits += 1;
                    if *splits > MAX_SPLITS {
                        return Err(format!("more than {MAX_SPLITS} edges split for seams"));
                    }
                    self.split_edge(e, t)?
                }
            };
            let (i, j) =
                if from == la { (self.use_at(fi, la, v)?, self.use_at(fi, lb, vb)?) } else { (self.use_at(fi, la, vb)?, self.use_at(fi, lb, v)?) };
            return self.join_by_seam(fi, la, lb, i, j, ax, eval);
        }
        Err(unsupported("a band winding round its axis whose rulings from its vertices meet another loop first"))
    }

    /// Each edge loop of face `fi` (its index) with its uses in order: the use, its edge's NURBS
    /// form, and the form's pieces about `frame` along the loop (reversed, their angle's way with
    /// them, on a use against its edge); and the points of its vertex loops.
    fn uses_about(&self, fi: usize, frame: &Perpendicular) -> R<(Vec<(usize, Vec<WoundUse>)>, Vec<Vec3>)> {
        let face = self.faces.get(fi).ok_or("face reference")?;
        let mut loops: Vec<(usize, Vec<WoundUse>)> = Vec::new();
        let mut points: Vec<Vec3> = Vec::new();
        for (li, l) in face.loops.iter().enumerate() {
            let es = match l {
                Bound::Edges(es) => es,
                Bound::Vertex(v) => {
                    points.push(self.vpoint(*v)?);
                    continue;
                }
            };
            let mut uses = Vec::new();
            for &(e, forward) in es {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let form = nurbs_form(&edge.curve, edge.interval).map(|(c, _)| c);
                let mut pieces = frame.pieces(&edge.curve, edge.interval, self.tol);
                if !forward {
                    pieces.reverse();
                    for p in &mut pieces {
                        p.runs = p.runs.map(|r| -r);
                    }
                }
                let form = match form {
                    Some(c) => Some(CurveEval::new(&c).map_err(|m| m.to_string())?),
                    None => None,
                };
                uses.push(WoundUse { edge: e, forward, form, pieces });
            }
            loops.push((li, uses));
        }
        Ok((loops, points))
    }

    /// The seam of band face `fi` on a cylinder or cone, between its loops `la` (running +u, the
    /// face above it along the axis) and `lb` (running −u), when its other loops together reach
    /// every angle, so no ruling from one to the other misses them (#25089: a tube with windows
    /// overlapping in angle). The seam runs along one ruling through the loops it crosses: from
    /// `la` up to the first other loop, on from where the ruling leaves that loop to the next, and
    /// so on to `lb`. Each crossed loop is split where the ruling meets it, and each stretch of the
    /// ruling inside the face is a seam edge joining the loops at its ends, out and back, as
    /// [`Self::join_by_seam`] joins two. Cut so, the band with its holes is one disc on the
    /// surface's parameters: each stretch joins two of its boundaries into one (a cut graph whose
    /// paths join the boundaries, J. Erickson and S. Har-Peled, "Optimally cutting a surface into
    /// a disk", Discrete Comput. Geom. 31 (2004) 37–59; a path from a boundary back to itself
    /// would cut a piece off, so no window is crossed twice).
    ///
    /// A ruling is taken where the face's loops meet it only at points it decides: every piece of
    /// every loop meets it once or not at all by [`meets`] (one that may meet it anywhere over its
    /// hull rules it out), no vertex loop is on it, and its crossings, from the lowest up, are one
    /// of `la`, two of each other loop it meets, one after the other, and one of `lb`, each further
    /// than the tolerance from the next. Between the two crossings of another loop the ruling is in
    /// that loop's hole, so the stretches it leaves in the face join `la`, each crossed loop once,
    /// and `lb` in turn. The rulings tried are the middles of the ranges between the ends of all
    /// the loops' pieces' arcs, padded as they block a seam ([`Piece::blocked`]), widest first: away
    /// from the loops' vertices and the joints of their pieces.
    fn seam_through_loops(&mut self, fi: usize, la: usize, lb: usize, ax: &Axis, eval: &SurfaceEval, splits: &mut usize) -> R<()> {
        let frame = Perpendicular::new(ax);
        let height = |p: Vec3| (p - ax.origin).dot(ax.z);
        let (loops, points) = self.uses_about(fi, &frame)?;
        // The ends of every piece's arc, padded, and of every vertex loop's.
        let arcs = loops.iter().flat_map(|(_, uses)| uses.iter().flat_map(|w| w.pieces.iter().map(Piece::blocked)));
        let arcs = arcs.chain(points.iter().map(|&p| frame.point_arc(p, self.tol)));
        let mut ends: Vec<f64> = arcs.flat_map(|[a, b]| [a.rem_euclid(TAU), b.rem_euclid(TAU)]).filter(|a| a.is_finite()).collect();
        ends.sort_by(f64::total_cmp);
        ends.dedup();
        // (width, middle) of each range between two ends, round the turn.
        let mut ranges: Vec<(f64, f64)> = Vec::new();
        for (k, a) in ends.iter().enumerate() {
            let next = ends.get(k + 1).copied().or_else(|| ends.first().map(|f| f + TAU));
            if let Some(b) = next {
                ranges.push((b - a, a + 0.5 * (b - a)));
            }
        }
        ranges.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.total_cmp(&y.1)));
        // (height, loop, edge, point, parameter of the edge's form) where the ruling meets a loop.
        type Crossing = (f64, usize, u32, Vec3, f64);
        let mut chosen: Option<Vec<Crossing>> = None;
        'ruling: for &(width, theta) in ranges.iter().take(100) {
            if !(width > 0.0) {
                break;
            }
            if points.iter().any(|&p| !(Blocked { arcs: vec![frame.point_arc(p, self.tol)] }).clear(theta)) {
                continue;
            }
            let mut crossings: Vec<Crossing> = Vec::new();
            for (li, uses) in &loops {
                for w in uses {
                    for piece in &w.pieces {
                        match meets(&frame, &w.form, piece, theta, height, |h| h, self.tol)? {
                            Meets::Clear => {}
                            Meets::Once { d, p, x } => crossings.push((d, *li, w.edge, p, x)),
                            Meets::Hull(_) => continue 'ruling,
                        }
                    }
                }
            }
            crossings.sort_by(|x, y| x.0.total_cmp(&y.0));
            let n = crossings.len();
            let loop_at = |k: usize| crossings.get(k).map(|c| c.1);
            let mut others: Vec<usize> = Vec::new();
            let mut ordered = n >= 4 && n.is_multiple_of(2) && loop_at(0) == Some(la) && n.checked_sub(1).and_then(loop_at) == Some(lb);
            for k in (1..n.saturating_sub(1)).step_by(2) {
                let (Some(a), Some(b)) = (loop_at(k), loop_at(k + 1)) else { break };
                ordered &= a == b && a != la && a != lb && !others.contains(&a);
                others.push(a);
            }
            let apart = crossings.windows(2).all(|w| matches!(w, [p, q] if q.0 - p.0 > self.tol));
            if ordered && apart {
                chosen = Some(crossings);
                break;
            }
        }
        let crossings =
            chosen.ok_or_else(|| unsupported("a band whose other loops leave its seam no angle, and no ruling that crosses each of them once"))?;
        // Each crossing's vertex: an end of its edge it is at, else a split of the edge there. An
        // edge met twice (a round hole of one closed edge) is split at its higher parameter first,
        // so it keeps the lower one.
        let mut vertex: Vec<Option<u32>> = crossings.iter().map(|_| None).collect();
        let mut cuts: Vec<(u32, f64, usize)> = Vec::new();
        for (k, &(_, _, e, p, x)) in crossings.iter().enumerate() {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            let at = edge.vertices.into_iter().find(|&v| self.vpoint(v).is_ok_and(|q| q.dist(p) <= self.tol));
            match at {
                Some(v) => {
                    if let Some(slot) = vertex.get_mut(k) {
                        *slot = Some(v);
                    }
                }
                None => {
                    let t = self.edge_parameter(e, x, p)?.ok_or_else(|| unsupported("a band's seam through a loop off its edge"))?;
                    cuts.push((e, t, k));
                }
            }
        }
        cuts.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
        *splits += cuts.len();
        if *splits > MAX_SPLITS {
            return Err(format!("more than {MAX_SPLITS} edges split for seams"));
        }
        for (e, t, k) in cuts {
            let v = self.split_edge(e, t)?;
            if let Some(slot) = vertex.get_mut(k) {
                *slot = Some(v);
            }
        }
        // The stretches inside the face, from the lowest: `la` to the first other loop, out of
        // each to the next, the last to `lb`; each joins the loops at its ends into one.
        for k in (0..vertex.len()).step_by(2) {
            let (Some(Some(lo)), Some(Some(hi))) = (vertex.get(k).copied(), vertex.get(k + 1).copied()) else {
                return Err("a seam crossing with no vertex".into());
            };
            let (li, lj) = (self.loop_starting_at(fi, lo)?, self.loop_starting_at(fi, hi)?);
            if li == lj {
                return Err("a band's seam stretch from a loop to itself".into());
            }
            let (i, j) = (self.use_at(fi, li, lo)?, self.use_at(fi, lj, hi)?);
            self.join_by_seam(fi, li, lj, i, j, ax, eval)?;
        }
        Ok(())
    }

    /// The edge loop of face `fi` with a use that starts at vertex `v`.
    fn loop_starting_at(&self, fi: usize, v: u32) -> R<usize> {
        let face = self.faces.get(fi).ok_or("face reference")?;
        for (li, l) in face.loops.iter().enumerate() {
            let Bound::Edges(es) = l else { continue };
            for u in es {
                if self.start(*u)? == v {
                    return Ok(li);
                }
            }
        }
        Err("the split vertex is not on its face".into())
    }

    /// Join loops `la` and `lb` of face `fi`, from their uses `i` and `j`, by a seam between
    /// the vertices those uses start at: loop A, the seam out, loop B, the seam back.
    #[allow(clippy::too_many_arguments)]
    fn join_by_seam(&mut self, fi: usize, la: usize, lb: usize, i: usize, j: usize, ax: &Axis, eval: &SurfaceEval) -> R<()> {
        let a_ring = self.rotated(fi, la, i)?;
        let b_ring = self.rotated(fi, lb, j)?;
        let va = self.start(*a_ring.first().ok_or("empty loop")?)?;
        let vb = self.start(*b_ring.first().ok_or("empty loop")?)?;
        let (seam, along) = self.seam_edge(va, vb, ax, eval, true, None)?;
        let mut merged = a_ring;
        merged.push((seam, along));
        merged.extend(b_ring);
        merged.push((seam, !along));
        let face = self.faces.get_mut(fi).ok_or("face reference")?;
        if let Some(l) = face.loops.get_mut(la) {
            *l = Bound::Edges(merged);
        }
        remove_loop(face, lb, la);
        Ok(())
    }

    /// Whether the seam of face `fi` from `pa`, on rim `la`, round the axis to `pb`, on rim `lb`,
    /// between rims round a torus's tube, is proved clear of both rims but where it ends
    /// ([`crate::kernel::curves_apart`]). It is tried short of each end by 16 times the widest
    /// reach of the rims' edges, which leaves the edges meeting it there away from it. `true` for
    /// any other seam, whose rims [`Self::blocked_angles`] answers for.
    fn clear_of_rims(&self, fi: usize, [la, lb]: [usize; 2], ax: &Axis, pa: Vec3, pb: Vec3) -> R<bool> {
        if ax.kind != Kind::TorusTube {
            return Ok(true);
        }
        let face = self.faces.get(fi).ok_or("face reference")?;
        let mut rims = Vec::new();
        let mut widest = self.tol;
        for li in [la, lb] {
            let Some(Bound::Edges(es)) = face.loops.get(li) else { return Err("loop reference".into()) };
            for &(e, _) in es {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let reach = self.tol.max(edge.tolerance);
                widest = widest.max(reach);
                rims.push((&edge.curve, edge.interval, reach));
            }
        }
        let (seam, back, radius) = round_the_axis(pa, pb, ax)?;
        let short = 16.0 * widest / radius;
        if !(back > 2.0 * short) {
            return Ok(true);
        }
        crate::kernel::curves_apart(&[(&seam, [short - back, -short], self.tol)], &rims)
    }

    /// Join a spline band's rims at neighbouring meetings along its boundary line. A rim can
    /// meet the line repeatedly on one edge: choosing each rim's first meeting independently
    /// can take the seam through the rim and outside the face. The global curve intersector
    /// finds every meeting; their order along the line, not along either edge, decides which
    /// pairs are clear of both rims. Fitted edges also keep their projected crossings. Other
    /// loops that cross the line are handled by the later seam completion as before. Of the clear
    /// pairs, keep the existing vertex/edge preference.
    ///
    /// Where a rim or a hole only touches the line ([`Self::only_touches`]), the surface is started on
    /// another line first, which each rim crosses once ([`Self::started_clear_of_touches`]). The
    /// kernel's check takes an edge that meets the seam's line inside its own interval for one
    /// that crosses it (`SmFace::Test` 29), wherever the seam edge ends; it misses such an edge
    /// only where it comes to the seam edge before it. A vertex at the touch is no way out where
    /// the seam runs past it: it would pinch the face's loop there.
    ///
    /// Without such a line, a seam that would end at a touch runs on past it: beyond the touch
    /// the line is in the face again, and the seam completion cannot start another seam in the
    /// corner between two edges that run along it.
    fn spline_band_seam(&mut self, fi: usize, la: usize, lb: usize, ax: &Axis, eval: &SurfaceEval, splits: &mut usize) -> R<()> {
        let meetings = self.spline_meetings(fi, &[la, lb], ax, eval)?;
        let seam = SeamLine::new(ax, eval)?.ok_or("a spline seam without its boundary line")?;
        if (self.any_touch(fi, &meetings, &seam)? || self.another_loop_touches(fi, &[la, lb], ax, eval, &seam)?)
            && let Some(Restart { surface, eval, ax, at }) = self.started_clear_of_touches(fi, [la, lb], ax, eval)?
        {
            self.start_surface_anew(fi, surface)?;
            return self.join_at_meetings(fi, [la, lb], at, &ax, &eval, splits);
        }
        let neighbours = |open: &[SplineMeeting]| {
            open.iter()
                .zip(open.iter().skip(1))
                .filter(|(a, b)| a.rim != b.rim && a.across < b.across)
                .map(|(a, b)| if a.rim == la { [*a, *b] } else { [*b, *a] })
                .min_by_key(|[a, b]| (a.order, b.order))
        };
        let mut pair = neighbours(&meetings).ok_or_else(|| unsupported("a spline band's rims with no neighbouring meetings on its boundary line"))?;
        let mut open = meetings.clone();
        // Touches with nothing to run on to: a rim that does nothing but touch the line has no
        // better place for the seam's end. The other rim's end is still looked at.
        let mut kept: Vec<usize> = Vec::new();
        loop {
            super::go_on()?;
            let mut touch = None;
            for at in pair {
                if touch.is_none() && !kept.contains(&at.order) && self.touches_at(fi, &at, &meetings, &seam)? {
                    touch = Some(at.order);
                }
            }
            let Some(touch) = touch else { break };
            let rest: Vec<SplineMeeting> = open.iter().filter(|m| m.order != touch).copied().collect();
            if let Some(next) = neighbours(&rest) {
                open = rest;
                pair = next;
            } else {
                kept.push(touch);
            }
        }
        self.join_at_meetings(fi, [la, lb], pair, ax, eval, splits)
    }

    /// Every meeting of the loops `rims` of face `fi` with its closed spline's boundary line, in
    /// order along the line.
    fn spline_meetings(&self, fi: usize, rims: &[usize], ax: &Axis, eval: &SurfaceEval) -> R<Vec<SplineMeeting>> {
        let Kind::Iso { start, line, dir } = &ax.kind else { return Err("a spline seam without its boundary line".into()) };
        let across = 1 - dir;
        let Some((lo, hi)) = eval.domain().range.get(across).copied().flatten() else {
            return Err("a closed spline with no range across it".into());
        };
        let mut meetings = Vec::new();
        for &rim in rims {
            let Some(Bound::Edges(es)) = self.faces.get(fi).and_then(|f| f.loops.get(rim)) else { return Err("loop reference".into()) };
            for &u in es {
                super::go_on()?;
                let vertex = self.start(u)?;
                if let Some(at) = self.seam_position(self.vpoint(vertex)?, *start, *dir, eval) {
                    meetings.push(SplineMeeting { across: at, rim, edge: u.0, parameter: 0.0, vertex: Some(vertex), order: meetings.len() });
                }
            }
            for &(e, _) in es {
                super::go_on()?;
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                // The edge's ends that are meetings already, each with the reach it was taken by.
                let mut ends = Vec::new();
                for &v in &edge.vertices {
                    let p = self.vpoint(v)?;
                    ends.push((p, self.seam_reach(p, *start, *dir, eval).map_or(self.tol, |(_, reach)| reach)));
                }
                let mut roots = crate::kernel::curve_meetings(&edge.curve, edge.interval, line, [lo, hi], self.tol)?;
                // Fitted edges need not meet the surface in 3D. Keep the projected crossings
                // the reader already uses for them, alongside the geometric meetings. This
                // changes neither their reach nor the projection walk's resolution.
                for t in self.crossing_candidates(e, *dir, *start, ax.period, eval)?.into_iter().flatten() {
                    let p = c.point(t).ok_or("edge point")?;
                    let q = eval.project(p, None, f64::INFINITY).ok_or("a crossing off its surface")?;
                    if let Some(at) = q.get(across) {
                        roots.push([t, *at]);
                    }
                }
                roots.sort_by(|a, b| a[0].total_cmp(&b[0]));
                for [mut t, at] in roots {
                    super::go_on()?;
                    let p = c.point(t).ok_or("edge point")?;
                    // A meeting within an end's reach is that end's vertex, already collected
                    // above. A vertex's reach is the file's tolerance or, where the vertex lies off
                    // the surface, its distance from it: a split nearer than that would leave an
                    // edge shorter than its own end vertex is exact.
                    if ends.iter().any(|&(q, reach)| q.dist(p) <= reach) {
                        continue;
                    }
                    // Keep a meeting at a knot exactly at that knot, as `crossing` does. The
                    // projection/intersection solve may put it a rounding to either side.
                    if let BCurve::Spline { knots, .. } | BCurve::RationalSpline { knots, .. } = &edge.curve {
                        t = knots
                            .iter()
                            .copied()
                            .filter(|&k| k > edge.interval[0] && k < edge.interval[1])
                            .filter(|&k| edge.interval.iter().all(|&end| c.point(k).zip(c.point(end)).is_some_and(|(p, q)| p.dist(q) > self.tol)))
                            .filter(|&k| c.point(k).is_some_and(|q| q.dist(p) <= self.tol && self.seam_position(q, *start, *dir, eval).is_some()))
                            .min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
                            .unwrap_or(t);
                    }
                    let clear = edge.interval.iter().all(|&end| c.point(t).zip(c.point(end)).is_some_and(|(p, q)| p.dist(q) > self.tol));
                    if t > edge.interval[0] && t < edge.interval[1] && clear {
                        meetings.push(SplineMeeting { across: at, rim, edge: e, parameter: t, vertex: None, order: meetings.len() });
                    }
                }
            }
        }
        meetings.sort_by(|a, b| a.across.total_cmp(&b.across).then(a.order.cmp(&b.order)));
        Ok(meetings)
    }

    /// Whether the rim that `at` is a meeting of only touches the line there
    /// ([`Self::only_touches`]).
    fn touches_at(&self, fi: usize, at: &SplineMeeting, meetings: &[SplineMeeting], seam: &SeamLine<'_>) -> R<bool> {
        let Some(Bound::Edges(es)) = self.faces.get(fi).and_then(|f| f.loops.get(at.rim)) else { return Err("loop reference".into()) };
        self.only_touches(at, es, meetings, seam)
    }

    /// Whether any of `meetings` is a touch ([`Self::only_touches`]).
    fn any_touch(&self, fi: usize, meetings: &[SplineMeeting], seam: &SeamLine<'_>) -> R<bool> {
        for at in meetings {
            super::go_on()?;
            if self.touches_at(fi, at, meetings, seam)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether an edge loop of face `fi` that is none of `rims` (a hole) only touches the line of
    /// `ax`. One whose meetings are not told is taken not to: it is read as before.
    fn another_loop_touches(&self, fi: usize, rims: &[usize], ax: &Axis, eval: &SurfaceEval, seam: &SeamLine<'_>) -> R<bool> {
        for li in self.edge_loops(fi)? {
            if rims.contains(&li) {
                continue;
            }
            match self.spline_meetings(fi, &[li], ax, eval).and_then(|found| self.any_touch(fi, &found, seam)) {
                Ok(true) => return Ok(true),
                Ok(false) => {}
                Err(_) => super::go_on()?,
            }
        }
        Ok(false)
    }

    /// The loops of face `fi` that are made of edges.
    fn edge_loops(&self, fi: usize) -> R<Vec<usize>> {
        let face = self.faces.get(fi).ok_or("face reference")?;
        Ok(face.loops.iter().enumerate().filter(|(_, l)| matches!(l, Bound::Edges(_))).map(|(li, _)| li).collect())
    }

    /// Give face `fi` its closed spline started on another line.
    fn start_surface_anew(&mut self, fi: usize, surface: BSurface) -> R<()> {
        let face = self.faces.get_mut(fi).ok_or("face reference")?;
        face.surface = surface;
        face.extent = None;
        // A producer's pcurves are on the parameters the surface had.
        face.given = None;
        Ok(())
    }

    /// The closed spline of face `fi` started on another of its lines: the first of
    /// [`OTHER_STARTS`] that is clear ([`Self::started_at`]). `None` where there is none, and for a
    /// spline closed both ways, whose seam has two ends to choose from on each rim
    /// ([`Self::seam_edge`]).
    fn started_clear_of_touches<const N: usize>(&self, fi: usize, rims: [usize; N], ax: &Axis, eval: &SurfaceEval) -> R<Option<Restart<N>>> {
        let Kind::Iso { dir, .. } = ax.kind else { return Ok(None) };
        let face = self.faces.get(fi).ok_or("face reference")?;
        let domain = eval.domain();
        let (Some((lo, hi)), None) = (domain.range.get(dir).copied().flatten(), domain.period.get(1 - dir).copied().flatten()) else {
            return Ok(None);
        };
        let Some((_, u_knots, v_knots, _)) = extend::grid(&face.surface) else { return Ok(None) };
        let knots = if dir == 0 { u_knots } else { v_knots };
        for part in OTHER_STARTS {
            super::go_on()?;
            // At a knot where one is near: started beside it, the surface has a span of no width
            // to speak of.
            let middle = lo + part * ax.period;
            let at = knots
                .iter()
                .copied()
                .filter(|&k| k > lo && k < hi && (k - middle).abs() <= SEAM_SPREAD * ax.period)
                .min_by(|a, b| (a - middle).abs().total_cmp(&(b - middle).abs()))
                .unwrap_or(middle);
            match self.started_at(fi, rims, dir, at, hi) {
                Ok(None) => {}
                Ok(found) => return Ok(found),
                // A line that cannot be measured is not clear. The face still reads without it.
                Err(_) => super::go_on()?,
            }
        }
        Ok(None)
    }

    /// The closed spline of face `fi` started at `at` of its parameter `dir`
    /// ([`super::reseam::reseamed`], the same points in either direction it closes in), where each
    /// of the `rims` crosses that line at one place and no other loop of the face meets it. `None`
    /// where that is not so, and where the surface is creased along its old start (that becomes a
    /// line inside the surface, at the end `hi` of its old range, where the kernel's check refuses
    /// a crease).
    fn started_at<const N: usize>(&self, fi: usize, rims: [usize; N], dir: usize, at: f64, hi: f64) -> R<Option<Restart<N>>> {
        let face = self.faces.get(fi).ok_or("face reference")?;
        let Some(surface) = super::reseam::reseamed(&face.surface, dir, at) else { return Ok(None) };
        let eval = SurfaceEval::new(&surface).map_err(|e| e.to_string())?;
        let [Some((u0, u1)), Some((v0, v1))] = eval.domain().range else { return Ok(None) };
        let Some(ax) = spline_axis_in(&surface, &eval, dir)? else { return Ok(None) };
        let Some(creases) = crate::kernel::spline_creases(&surface, [[u0, u1], [v0, v1]])? else { return Ok(None) };
        if creases.get(dir).is_none_or(|(_, creased)| creased.iter().any(|k| (k - hi).abs() <= 1e-9 * ax.period)) {
            return Ok(None);
        }
        let Kind::Iso { start, .. } = ax.kind else { return Ok(None) };
        // A point the face is bounded by is on the line too, unless it is the pole the line ends at.
        for l in &face.loops {
            let Bound::Vertex(v) = l else { continue };
            let x = self.vertices.get(*v as usize).ok_or("vertex reference")?;
            let p = Vec3::from(x.point);
            let at_pole = ax.poles.iter().flatten().any(|q| q.dist(p) <= self.tol.max(x.tolerance));
            if !at_pole && self.seam_position(p, start, dir, &eval).is_some() {
                return Ok(None);
            }
        }
        let meetings = self.spline_meetings(fi, &self.edge_loops(fi)?, &ax, &eval)?;
        let Some(at) = self.one_crossing_each(fi, rims, &meetings, &ax, &eval)? else { return Ok(None) };
        Ok(Some(Restart { surface, eval, ax, at }))
    }

    /// The one place each of the `rims` crosses the line of `ax` at, where that is all that
    /// happens on it: no touch, no meeting with another loop, and none at a pole. One place may be
    /// found more than once, by the vertices, the curve intersector and the projection; the first
    /// is taken, a vertex where there is one.
    fn one_crossing_each<const N: usize>(
        &self,
        fi: usize,
        rims: [usize; N],
        meetings: &[SplineMeeting],
        ax: &Axis,
        eval: &SurfaceEval,
    ) -> R<Option<[SplineMeeting; N]>> {
        let Some(seam) = SeamLine::new(ax, eval)? else { return Ok(None) };
        let mut found = Vec::new();
        let mut places: Vec<(usize, Vec3)> = Vec::new();
        for rim in rims {
            let Some(at) = meetings.iter().filter(|m| m.rim == rim).min_by_key(|m| m.order) else { return Ok(None) };
            let Some(p) = seam.line.point(at.across) else { return Ok(None) };
            let clear = |q: Vec3| q.dist(p) > self.tol;
            if !(places.iter().all(|(_, q)| clear(*q)) && ax.poles.iter().flatten().all(|q| clear(*q))) {
                return Ok(None);
            }
            found.push(*at);
            places.push((rim, p));
        }
        let one_place = |m: &SplineMeeting| {
            let Some(p) = seam.line.point(m.across) else { return false };
            places.iter().any(|(rim, q)| *rim == m.rim && q.dist(p) <= self.tol)
        };
        if !meetings.iter().all(one_place) || self.any_touch(fi, meetings, &seam)? {
            return Ok(None);
        }
        Ok(found.try_into().ok())
    }

    /// The vertex at a meeting of a rim and the seam's line: its own, or one made there by
    /// splitting its edge.
    fn vertex_at(&mut self, at: &SplineMeeting) -> R<u32> {
        match at.vertex {
            Some(v) => Ok(v),
            None => self.split_edge(at.edge, at.parameter),
        }
    }

    /// Join the two `rims` of face `fi` by a seam between the meetings `pair`, each rim split
    /// there where it has no vertex.
    fn join_at_meetings(
        &mut self,
        fi: usize,
        [la, lb]: [usize; 2],
        pair: [SplineMeeting; 2],
        ax: &Axis,
        eval: &SurfaceEval,
        splits: &mut usize,
    ) -> R<()> {
        let mut vertices = Vec::new();
        for at in pair {
            if at.vertex.is_none() {
                *splits += 1;
                if *splits > MAX_SPLITS {
                    return Err(format!("more than {MAX_SPLITS} edges split for seams"));
                }
            }
            vertices.push(self.vertex_at(&at)?);
        }
        let [a, b] = vertices.as_slice() else { return Err("two seam ends".into()) };
        self.join_by_seam(fi, la, lb, self.use_at(fi, la, *a)?, self.use_at(fi, lb, *b)?, ax, eval)
    }

    /// Whether the rim of uses `es` only touches the seam's line at the meeting `at`, leaving it
    /// on the side it came from. Inside an edge that is read from the edge on both sides of the
    /// meeting. At a vertex it is read from the edge into it and the edge out of it, which may
    /// each touch the line while the rim crosses it; a touch there counts only where one of them
    /// runs along the line, for elsewhere the seam completion can start its next seam at the
    /// vertex. A rim that runs along the line for a stretch does not only touch it.
    fn only_touches(&self, at: &SplineMeeting, es: &[(u32, bool)], meetings: &[SplineMeeting], seam: &SeamLine<'_>) -> R<bool> {
        // The side the edge leaves the line on, from the parameter `from` (`None`: its other end)
        // towards its last or first end, and whether it runs along the line where it leaves.
        let leaves = |e: u32, from: Option<f64>, to_last: bool| -> R<(Option<bool>, bool)> {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
            let [lo, hi] = edge.interval;
            let (other, end) = if to_last { (lo, hi) } else { (hi, lo) };
            let from = from.unwrap_or(other);
            let stops: Vec<f64> = meetings.iter().filter(|m| m.edge == e && m.vertex.is_none()).map(|m| m.parameter).collect();
            Ok((seam.leaves(&c, from, end, &stops, self.tol)?, seam.along(&c, from, at.across)))
        };
        let Some(vertex) = at.vertex else {
            let (before, _) = leaves(at.edge, Some(at.parameter), false)?;
            let (after, _) = leaves(at.edge, Some(at.parameter), true)?;
            return Ok(before.is_some() && before == after);
        };
        let mut found = None;
        for (k, u) in es.iter().enumerate() {
            if self.start(*u)? == vertex {
                if found.is_some() {
                    // A rim through the vertex twice: which two edges meet there is not told.
                    return Ok(false);
                }
                found = Some((k, *u));
            }
        }
        let Some((k, (out, out_forward))) = found else { return Ok(false) };
        let Some(&(into, into_forward)) = k.checked_sub(1).map_or(es.last(), |i| es.get(i)) else { return Ok(false) };
        let (before, along_before) = leaves(into, None, !into_forward)?;
        let (after, along_after) = leaves(out, None, out_forward)?;
        Ok(before.is_some() && before == after && (along_before || along_after))
    }

    /// The across-seam parameter of a point on the seam, using the same vertex reach as
    /// `seam_start`: the file's tolerance or its own measured distance from the surface.
    fn seam_position(&self, p: Vec3, start: f64, d: usize, eval: &SurfaceEval) -> Option<f64> {
        self.seam_reach(p, start, d, eval).map(|(across, _)| across)
    }

    /// [`Self::seam_position`] with the reach by which the point is on the seam.
    fn seam_reach(&self, p: Vec3, start: f64, d: usize, eval: &SurfaceEval) -> Option<(f64, f64)> {
        let q = eval.project(p, None, f64::INFINITY)?;
        let on = if d == 0 { [start, q[1]] } else { [q[0], start] };
        let c = eval.point(on)?;
        if c.dist(p) <= self.tol {
            return Some((*q.get(1 - d)?, self.tol));
        }
        let foot = eval.point(q)?;
        let reach = self.tol.max(foot.dist(p)).min(super::MAX_TOLERANCE);
        if c.dist(foot) <= reach { Some((*q.get(1 - d)?, reach)) } else { None }
    }

    /// The parameter inside edge `e`'s interval where its curve reaches the value `target` of
    /// the surface's parameter `d` (0: u, an angle about the axis; 1: v), if it does, further
    /// than the tolerance from both of its ends.
    fn crossing(&self, e: u32, d: usize, target: f64, period: f64, eval: &SurfaceEval) -> R<Option<f64>> {
        Ok(self.crossing_candidates(e, d, target, period, eval)?.into_iter().next().flatten())
    }

    /// The existing projection walk's candidates, including a rejected near-end crossing.
    /// Keeping that rejection preserves `crossing`'s first-candidate semantics for its other
    /// callers; spline bands need every candidate, not just the first one.
    fn crossing_candidates(&self, e: u32, d: usize, target: f64, period: f64, eval: &SurfaceEval) -> R<Vec<Option<f64>>> {
        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
        let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
        let [lo, hi] = edge.interval;
        let at = d;
        let d = |t: f64| {
            c.point(t).and_then(|p| eval.project(p, None, f64::INFINITY)).and_then(|q| q.get(at).copied()).map(|x| wrap_by(x - target, period))
        };
        // A jump across the half period is the wrap, not a crossing.
        let near = period / TAU;
        let n = 64;
        let mut prev: Option<(f64, f64)> = None;
        let mut out = Vec::new();
        for k in 0..=n {
            super::go_on()?;
            let t = lo + (hi - lo) * k as f64 / n as f64;
            let Some(x) = d(t) else { continue };
            if let Some((t0, x0)) = prev
                && x0.signum() != x.signum()
                && x0.abs() < near
                && x.abs() < near
            {
                let (mut a, mut b, mut fa) = (t0, t, x0);
                for _ in 0..100 {
                    let m = 0.5 * (a + b);
                    let Some(fm) = d(m) else { break };
                    if fm.signum() == fa.signum() {
                        a = m;
                        fa = fm;
                    } else {
                        b = m;
                    }
                }
                let mut t = 0.5 * (a + b);
                // The solve runs through the surface's projection, whose parameter carries its
                // own rounding, so a crossing it lands a rounding away from where the edge's own
                // form has a knot is read as that knot exactly. A knot is the crossing where it
                // lies on the seam line itself, within the record's tolerance (the check a
                // vertex of the loop is read by), and clear of the edge's ends by more than
                // that tolerance along it, as the refined root itself must be; the nearest such
                // knot takes the split, and without one the root keeps it. The split vertex
                // then lies where the form has it, and the trims and the pcurves made beside
                // the split agree with it exactly; a rounding apart, a loop that runs a whole
                // turn of a form that closes comes off the pcurve maker a rounding wider than
                // the form's range, and the clamp that then puts its end on the range leaves
                // the rounding as a gap the record's check names. A spline's knots are its
                // own; a circle's form is four quarter arcs, its knots the quarter turns of
                // its parameter.
                let inside = |k: f64| {
                    k > lo
                        && k < hi
                        && c.point(k).zip(c.point(lo)).is_some_and(|(p, q)| p.dist(q) > self.tol)
                        && c.point(k).zip(c.point(hi)).is_some_and(|(p, q)| p.dist(q) > self.tol)
                };
                let on_seam = |k: f64| {
                    let Some(p) = c.point(k) else { return false };
                    let Some(mut q) = eval.project(p, None, f64::INFINITY) else { return false };
                    if let Some(x) = q.get_mut(at) {
                        *x = target;
                    }
                    eval.point(q).is_some_and(|s| s.dist(p) <= self.tol)
                };
                let candidates: Vec<f64> = match &edge.curve {
                    BCurve::Spline { knots, .. } | BCurve::RationalSpline { knots, .. } => knots.to_vec(),
                    BCurve::Circle { .. } => {
                        let first = (lo / FRAC_PI_2).floor() as i64;
                        let last = (hi / FRAC_PI_2).ceil() as i64;
                        (first..last).map(|k| k as f64 * FRAC_PI_2).collect()
                    }
                    _ => Vec::new(),
                };
                let root = t;
                t = candidates
                    .into_iter()
                    .filter(|k| inside(*k) && on_seam(*k))
                    .min_by(|x, y| (x - root).abs().total_cmp(&(y - root).abs()))
                    .unwrap_or(root);
                // Inside the edge by more than the tolerance along it, measured in length: a split
                // nearer an end would leave an edge no longer than its tolerance (the end vertex
                // is then the one on the line, within the tolerance).
                let clear = |end: f64| c.point(t).zip(c.point(end)).is_some_and(|(p, q)| p.dist(q) > self.tol);
                out.push((t > lo && t < hi && clear(lo) && clear(hi)).then_some(t));
            }
            prev = Some((t, x));
        }
        Ok(out)
    }

    /// The first edge of `es` that crosses the value `target` of the surface's parameter `d`
    /// inside its interval: the edge, the crossing's parameter on it and its point.
    fn meets(&self, es: &[(u32, bool)], d: usize, target: f64, period: f64, eval: &SurfaceEval) -> R<Option<(u32, f64, Vec3)>> {
        for &(e, _) in es {
            if let Some(t) = self.crossing(e, d, target, period, eval)? {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let p = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?.point(t).ok_or("edge point")?;
                return Ok(Some((e, t, p)));
            }
        }
        Ok(None)
    }

    /// The index of the use of loop `li` of face `fi` that starts at vertex `v`.
    fn use_at(&self, fi: usize, li: usize, v: u32) -> R<usize> {
        let Some(Bound::Edges(es)) = self.faces.get(fi).and_then(|f| f.loops.get(li)) else { return Err("loop reference".into()) };
        for (k, u) in es.iter().enumerate() {
            if self.start(*u)? == v {
                return Ok(k);
            }
        }
        Err("the split vertex is not on its loop".into())
    }

    /// The angles about the axis a seam of face `fi` between its loops `la` and `lb` must not
    /// take. A seam is an edge of the face only where it meets each of the two loops once and no
    /// other loop at all, and that is decided on the Bézier pieces of the edges' NURBS forms:
    /// each piece lies within the angles of its control points (the convex hull; a hull clear of
    /// the axis spans less than half a turn about it), and its angle runs one way where the
    /// Bernstein coefficients of its angular speed all have one sign. Blocked: every piece of the
    /// other loops; of the two loops, a piece whose angle is not monotone, and where two pieces
    /// reach the same angles (save two pieces one after the other running the same way, which
    /// meet at their shared end only). Each blocked arc is widened by its rounding and by the
    /// tolerance at the piece's smallest radius (`tol / r`), so a vertex that lies off its curve's
    /// end by a rounding, or a loop within the tolerance of the seam, is not clear. `None` round a
    /// torus's tube, where the loops wind in v and the angle about the axis does not part them
    /// ([`Self::tube_blocked`] takes the angle round the tube).
    fn blocked_angles(&self, fi: usize, la: usize, lb: usize, ax: &Axis) -> R<Option<Blocked>> {
        if ax.kind.winds_in() != 0 {
            return Ok(None);
        }
        let frame = Perpendicular::new(ax);
        let face = self.faces.get(fi).ok_or("face reference")?;
        let mut arcs = Vec::new();
        for (li, l) in face.loops.iter().enumerate() {
            let es = match l {
                Bound::Vertex(v) => {
                    // A vertex loop at a pole (a cone's tip) is every angle at once: a seam to the
                    // pole ends there and crosses nothing.
                    let x = self.vertices.get(*v as usize).ok_or("vertex reference")?;
                    if !ax.poles.iter().flatten().any(|p| Vec3::from(x.point).dist(*p) <= self.tol.max(x.tolerance)) {
                        arcs.push(frame.point_arc(self.vpoint(*v)?, self.tol));
                    }
                    continue;
                }
                Bound::Edges(es) => es,
            };
            // The loop's pieces in its order, each with the way its angle runs along the loop.
            let mut pieces: Vec<Piece> = Vec::new();
            for &(e, forward) in es {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let mut own = frame.pieces(&edge.curve, edge.interval, self.tol);
                if !forward {
                    own.reverse();
                    for p in &mut own {
                        p.runs = p.runs.map(|r| -r);
                    }
                }
                pieces.extend(own);
            }
            if li != la && li != lb {
                arcs.extend(pieces.iter().map(Piece::blocked));
                continue;
            }
            arcs.extend(pieces.iter().filter(|p| p.runs.is_none()).map(Piece::blocked));
            // Too many to weigh: no angle is known to be clear.
            arcs.extend(shared_arcs(&pieces, ALL_PAIRS, MOST_PAIRS).unwrap_or_else(|| vec![[0.0, TAU]]));
        }
        Ok(Some(Blocked { arcs }))
    }

    /// The angles round a torus's tube (ring radius `major` about `frame`'s axis) that the
    /// loops of face `fi` other than its rims `la` and `lb` can reach. A seam round the axis at
    /// such a tube angle may cross one of them (a branch's hole at the outside of a bend). Each
    /// Bézier piece of those loops lies within its control points' hull ([`Perpendicular::tube_span`]).
    fn tube_blocked(&self, fi: usize, la: usize, lb: usize, frame: &Perpendicular, major: f64) -> R<Blocked> {
        let face = self.faces.get(fi).ok_or("face reference")?;
        let mut arcs = Vec::new();
        for (_, l) in face.loops.iter().enumerate().filter(|(li, _)| *li != la && *li != lb) {
            let es = match l {
                Bound::Vertex(v) => {
                    arcs.push(frame.tube_span(&[self.vpoint(*v)?], major, self.tol));
                    continue;
                }
                Bound::Edges(es) => es,
            };
            for &(e, _) in es {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                for piece in frame.pieces(&edge.curve, edge.interval, self.tol) {
                    let points: Vec<Vec3> = piece.points.iter().map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])).collect();
                    arcs.push(frame.tube_span(&points, major, self.tol));
                }
            }
        }
        Ok(Blocked { arcs })
    }

    /// The use of loop `li` of face `fi` that starts on the closed spline's boundary line at
    /// `start` (the column at u = `start`, or the row at v = `start` for one closed in v), or on a
    /// revolution's meridian at angle `start`: a vertex there within the tolerance (or one whose
    /// foot on the surface is there, within the vertex's own distance from the surface), else one
    /// made by splitting the loop's edge that crosses it.
    fn seam_start(&mut self, fi: usize, li: usize, start: f64, ax: &Axis, eval: &SurfaceEval) -> R<usize> {
        let Some(Bound::Edges(es)) = self.faces.get(fi).and_then(|f| f.loops.get(li)) else { return Err("loop reference".into()) };
        let es = es.clone();
        let d = ax.kind.winds_in();
        // A vertex is on the line within the tolerance, or its foot on the surface is within
        // the vertex's own distance from the surface of it (at most the largest tolerance the
        // record takes): a fitted surface a little off its edges puts each loop's vertex that
        // far off every line of it, the seam's too, and the loop then crosses the line within
        // that distance of the vertex, too near it for a split. The seam starts on the line at
        // the vertex's place along it, the vertex's tolerance raised to cover the gap, as a new
        // edge's covers its ends.
        for (k, u) in es.iter().enumerate() {
            if self.seam_position(self.vpoint(self.start(*u)?)?, start, d, eval).is_some() {
                return Ok(k);
            }
        }
        for &(e, _) in &es {
            if let Some(t) = self.crossing(e, d, start, ax.period, eval)? {
                let v = self.split_edge(e, t)?;
                let Some(Bound::Edges(now)) = self.faces.get(fi).and_then(|f| f.loops.get(li)) else { return Err("loop reference".into()) };
                for (k, u) in now.iter().enumerate() {
                    if self.start(*u)? == v {
                        return Ok(k);
                    }
                }
                return Err("the split vertex is not on its loop".into());
            }
        }
        Err(unsupported("a loop around a closed surface that never reaches the line its seam runs on"))
    }

    /// The parameter inside edge `e` of point `p`, found at parameter `x` of the edge's NURBS
    /// form ([`nurbs_form`]). A spline is its own form; a line's, circle's or ellipse's point is
    /// found on the edge's own curve, where it is the one nearest. `None` where that is not
    /// within the tolerance of `p` or not inside the edge's interval.
    fn edge_parameter(&self, e: u32, x: f64, p: Vec3) -> R<Option<f64>> {
        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
        let [lo, hi] = edge.interval;
        let t = match &edge.curve {
            BCurve::Spline { .. } | BCurve::RationalSpline { .. } => x,
            curve => {
                let c = CurveEval::new(curve).map_err(|m| m.to_string())?;
                let Some(t) = crate::topology::project(&c, lo, hi, &[], p, false) else { return Ok(None) };
                if !c.point(t).is_some_and(|q| q.dist(p) <= self.tol) {
                    return Ok(None);
                }
                t
            }
        };
        Ok((lo < t && t < hi).then_some(t))
    }

    /// Split edge `e` at `t` inside its interval: it keeps [min, t], a new edge takes
    /// [t, max], and every loop using it uses both. Returns the new vertex.
    pub(crate) fn split_edge(&mut self, e: u32, t: f64) -> R<u32> {
        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
        let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
        let p = c.point(t).ok_or("split point")?;
        let (curve, [lo, hi], [a, b], tolerance) = (edge.curve.clone(), edge.interval, edge.vertices, edge.tolerance);
        let (pcurve_tolerance, origin) = (edge.pcurve_tolerance, edge.origin);
        if !(t > lo && t < hi) {
            return Err("a split outside its edge".into());
        }
        let v = index(self.vertices.len())?;
        self.vertices.push(Vertex { point: arr(p), tolerance: self.tol });
        let e2 = index(self.edges.len())?;
        if let Some(x) = self.edges.get_mut(e as usize) {
            x.interval = [lo, t];
            x.vertices = [a, v];
        }
        self.edges.push(EdgeB { curve, interval: [t, hi], vertices: [v, b], tolerance, pcurve_tolerance, form: None, origin });
        for f in &mut self.faces {
            for l in &mut f.loops {
                let Bound::Edges(es) = l else { continue };
                if !es.iter().any(|u| u.0 == e) {
                    continue;
                }
                let mut out = Vec::with_capacity(es.len() + 1);
                for &(x, forward) in es.iter() {
                    if x != e {
                        out.push((x, forward));
                    } else if forward {
                        out.extend([(e, true), (e2, true)]);
                    } else {
                        out.extend([(e2, false), (e, false)]);
                    }
                }
                *es = out;
            }
        }
        Ok(v)
    }
}

/// Remove loop `gone` from a face whose loop `kept` absorbed it, keeping its outer loop marked.
fn remove_loop(face: &mut super::FaceB, gone: usize, kept: usize) {
    if gone >= face.loops.len() {
        return;
    }
    face.loops.remove(gone);
    face.outer = match face.outer {
        Some(o) if o == gone => Some(if kept > gone { kept - 1 } else { kept }),
        Some(o) if o > gone => Some(o - 1),
        o => o,
    };
}

/// The seam between rims round a torus's tube (axis `ax`): the circle about the axis through
/// `pa`, with angle 0 there and growing with the torus's u, how far back round it `pb` lies, and
/// its radius. The face lies to the left of its loops in (u, v), so from the loop running round
/// the tube up (+v) it lies towards −u: the seam runs from `pa` back to `pb`.
fn round_the_axis(pa: Vec3, pb: Vec3, ax: &Axis) -> R<(BCurve, f64, f64)> {
    let da = pa - ax.origin;
    let (z, x) = crate::kernel::square_frame(ax.z, da).ok_or("a torus seam on its axis")?;
    let h = da.dot(z);
    let r = (da - z * h).len();
    let y = z.cross(x);
    let db = pb - ax.origin;
    let back = (-(det::atan2(db.dot(y), db.dot(x)))).rem_euclid(TAU);
    if !(back > 1e-9) {
        return Err("a seam of no length".into());
    }
    let centre = ax.origin + z * h;
    Ok((BCurve::Circle { frame: Frame { origin: arr(centre), x_axis: arr(x), y_axis: arr(y) }, radius: r }, back, r))
}

/// A curve's NURBS form over `interval`, and the interval on it: a spline is its own, a line,
/// circle or ellipse its form ([`crate::kernel::form::curve`]).
fn nurbs_form(curve: &BCurve, interval: [f64; 2]) -> Option<(BCurve, [f64; 2])> {
    match curve {
        BCurve::Spline { .. } | BCurve::RationalSpline { .. } => Some((curve.clone(), interval)),
        other => crate::kernel::form::curve(other, interval),
    }
}

/// Move a NURBS curve square onto the plane through `origin` with unit `normal`, control point by
/// control point: the curve's own projection, since that is affine. Returns how far off the plane
/// its control points were at most, so no point of the curve was further, and the length of their
/// polygon, which the curve's is no longer than, each rounded up. `None` for a curve in no NURBS
/// form.
fn on_plane(curve: &mut BCurve, origin: Vec3, normal: Vec3) -> Option<(f64, f64)> {
    let (mut gap, mut length, mut last, mut points_placed) = (0.0_f64, 0.0, None::<Vec3>, 0_usize);
    let mut place = |p: Vec3| {
        let off = (p - origin).dot(normal);
        let foot = p - normal * off;
        gap = gap.max(off.abs() + gamma(16) * (p - origin).len());
        length += last.replace(foot).map_or(0.0, |l| (foot - l).len());
        points_placed += 1;
        foot
    };
    match curve {
        BCurve::Spline { points, .. } => {
            for p in points {
                *p = arr(place(Vec3::from(*p)));
            }
        }
        BCurve::RationalSpline { homogeneous, .. } => {
            for h in homogeneous {
                let [x, y, z] = arr(place(Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])));
                *h = [x * h[3], y * h[3], z * h[3], h[3]];
            }
        }
        _ => return None,
    }
    let length = length * (1.0 + gamma(points_placed.saturating_add(16)));
    (gap.is_finite() && length.is_finite()).then_some((gap, length))
}

/// Directions square to an axis, to measure angles about it.
pub(crate) struct Perpendicular {
    origin: Vec3,
    x: Vec3,
    y: Vec3,
}

impl Perpendicular {
    fn new(ax: &Axis) -> Self {
        Self::about(ax.origin, ax.z)
    }

    /// Directions square to the axis through `origin` along unit `z`.
    pub(crate) fn about(origin: Vec3, z: Vec3) -> Self {
        let pick = if z.x.abs() <= z.y.abs() && z.x.abs() <= z.z.abs() {
            Vec3::new(1.0, 0.0, 0.0)
        } else if z.y.abs() <= z.z.abs() {
            Vec3::new(0.0, 1.0, 0.0)
        } else {
            Vec3::new(0.0, 0.0, 1.0)
        };
        let x = (pick - z * pick.dot(z)).normalized().unwrap_or(Vec3::new(1.0, 0.0, 0.0));
        Perpendicular { origin, x, y: z.cross(x) }
    }

    /// `p`'s angle about the axis, right-handed.
    fn angle(&self, p: Vec3) -> f64 {
        let d = p - self.origin;
        det::atan2(d.dot(self.y), d.dot(self.x))
    }

    /// `p`'s angle round the tube of the torus about this axis with ring radius `major`: 0 on
    /// the outside of the ring, a quarter turn towards the axis direction.
    fn tube_angle(&self, p: Vec3, major: f64) -> f64 {
        let d = p - self.origin;
        det::atan2(d.dot(self.x.cross(self.y)), det::hypot(d.dot(self.x), d.dot(self.y)) - major)
    }

    /// The arc of angles round that tube ([`Self::tube_angle`]) that the convex hull of
    /// `points` can reach, from a box round it in (distance from the axis, height): the height
    /// is linear, the distance is at most the points' largest (it is convex) and at least their
    /// smallest along the direction of their mean. The box is widened by `tol` and its rounding.
    /// The whole turn where there are no points or the box reaches the tube's centre circle.
    fn tube_span(&self, points: &[Vec3], major: f64, tol: f64) -> [f64; 2] {
        let whole = [0.0, TAU];
        let z = self.x.cross(self.y);
        let radial = |p: &Vec3| {
            let d = *p - self.origin;
            d - z * d.dot(z)
        };
        let Some(mean) = points.iter().fold(Vec3::ZERO, |sum, p| sum + radial(p)).normalized() else { return whole };
        let (mut near, mut far, mut low, mut high, mut size) = (f64::INFINITY, 0.0f64, f64::INFINITY, f64::NEG_INFINITY, major.abs());
        for p in points {
            let (r, h) = (radial(p), (*p - self.origin).dot(z));
            (near, far) = (near.min(r.dot(mean)), far.max(r.len()));
            (low, high) = (low.min(h), high.max(h));
            size = size.max((*p - self.origin).len());
        }
        let pad = tol.max(0.0) + gamma(16) * size;
        let across = [near - major - pad, far - major + pad];
        let up = [low - pad, high + pad];
        let holds_centre = |[a, b]: [f64; 2]| !(a > 0.0 || b < 0.0);
        if !across.iter().chain(&up).all(|v| v.is_finite()) || (holds_centre(across) && holds_centre(up)) {
            return whole;
        }
        // A box clear of the origin spans less than half a turn about it, its corners its ends.
        let first = det::atan2(up[0], across[0]);
        let (mut lo, mut hi) = (0.0f64, 0.0f64);
        for x in across {
            for y in up {
                let turn = wrap(det::atan2(y, x) - first);
                (lo, hi) = (lo.min(turn), hi.max(turn));
            }
        }
        [first + lo, first + hi]
    }

    /// The Bézier pieces of a curve's NURBS form on `interval` (a line, circle or ellipse on its
    /// form, [`crate::kernel::form::curve`]): each piece's arc of angles and the way its angle
    /// runs, a piece that reaches half a turn in halves ([`MAX_HALVINGS`]); the whole turn where a
    /// hull is still not clear of the axis.
    pub(crate) fn pieces(&self, curve: &BCurve, interval: [f64; 2], tol: f64) -> Vec<Piece> {
        let whole =
            || vec![Piece { arc: [0.0, TAU], pad: 0.0, runs: None, on: interval, heights: [f64::NEG_INFINITY, f64::INFINITY], points: Vec::new() }];
        let Some((form, [a, b])) = nurbs_form(curve, interval) else { return whole() };
        let (knots, homogeneous): (&Vec<f64>, Vec<[f64; 4]>) = match &form {
            BCurve::Spline { knots, points } => (knots, points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()),
            BCurve::RationalSpline { knots, homogeneous } => (knots, homogeneous.clone()),
            _ => return whole(),
        };
        let Some(degree) = knots.len().checked_sub(homogeneous.len() + 1) else { return whole() };
        let (Some(&k0), Some(&k1)) = (knots.get(degree), knots.get(homogeneous.len())) else { return whole() };
        // The interval within the knots (a file's end parameter a rounding past them).
        let (a, b) = (a.min(b).max(k0), a.max(b).min(k1));
        if !(a < b) || degree == 0 {
            return whole();
        }
        // The knot spans inside the interval: one Bézier piece each.
        let mut cuts = vec![a];
        cuts.extend(knots.iter().copied().filter(|k| *k > a && *k < b));
        cuts.push(b);
        cuts.dedup();
        // A piece that reaches half a turn about the axis, or comes within the tolerance of it (a
        // closed spline of two pieces, each half way round: a cylinder's end as some exporters
        // write it), has no arc of its own: halved, exactly, until each part has.
        let mut todo: Vec<(f64, f64, u32)> = cuts.windows(2).rev().filter_map(|w| if let &[s, t] = w { Some((s, t, 0)) } else { None }).collect();
        let mut out = Vec::new();
        while let Some((s, t, halvings)) = todo.pop() {
            let Ok((_, piece)) = solidcore::eval::pcurve::segment(degree, knots, &homogeneous, s, t) else { return whole() };
            if piece.len() != degree + 1 || piece.iter().any(|h| !(h[3] > 0.0)) {
                return whole();
            }
            let points: Vec<Vec3> = piece.iter().map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])).collect();
            let Some((arc, pad)) = self.span(&points, tol) else {
                let middle = 0.5 * (s + t);
                if halvings >= MAX_HALVINGS || !(s < middle && middle < t) {
                    return whole();
                }
                todo.push((middle, t, halvings + 1));
                todo.push((s, middle, halvings + 1));
                continue;
            };
            // The homogeneous coordinates square to the axis: the angle of the piece's points.
            let flat: Vec<[f64; 2]> = piece
                .iter()
                .map(|h| {
                    let d = Vec3::new(h[0], h[1], h[2]) - self.origin * h[3];
                    [d.dot(self.x), d.dot(self.y)]
                })
                .collect();
            let z = self.x.cross(self.y);
            let height = |p: &Vec3| (*p - self.origin).dot(z);
            let heights = points.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| [lo.min(height(p)), hi.max(height(p))]);
            out.push(Piece { arc, pad, runs: angular_sign(&flat), on: [s, t], heights, points: piece });
        }
        out
    }

    /// The arc of angles `[from, to]` (to − from under π) that points spanning less than half a
    /// turn reach, measured from the first, and how far to widen it where it blocks a seam: its
    /// rounding (each angle's `atan2` and coordinates, `γ` of the operations at the points'
    /// distance over their radius) and `tol` at the smallest radius the points' hull reaches (the
    /// least radius times the cosine of half the arc, as their convex hull lies within the wedge).
    /// `None` when a point is not finite or on the axis, or they reach half a turn, or their hull
    /// comes within `tol` of the axis: there `tol` is every angle, so the points have no arc (a
    /// piece going half way round whose end angle is a rounding short of it would get its arc
    /// widened to the whole turn).
    pub(crate) fn span(&self, points: &[Vec3], tol: f64) -> Option<([f64; 2], f64)> {
        let first = *points.first()?;
        let a0 = self.angle(first);
        let (mut lo, mut hi, mut least, mut far) = (0.0f64, 0.0f64, f64::INFINITY, 0.0f64);
        for p in points {
            if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
                return None;
            }
            let d = *p - self.origin;
            let r = det::hypot(d.dot(self.x), d.dot(self.y));
            if !(r > 0.0) {
                return None;
            }
            let t = wrap(self.angle(*p) - a0);
            if !t.is_finite() {
                return None;
            }
            (lo, hi, least, far) = (lo.min(t), hi.max(t), least.min(r), far.max(d.len() / r));
        }
        if !(hi - lo < PI) {
            return None;
        }
        let r = least * det::cos(0.5 * (hi - lo));
        let pad = gamma(16) * (PI + far) + if tol > 0.0 { tol / r } else { 0.0 };
        (pad.is_finite() && r > tol.max(0.0)).then_some(([a0 + lo, a0 + hi], pad))
    }

    /// A vertex loop's point as a blocked arc: its angle, widened as [`Self::span`] widens one.
    fn point_arc(&self, p: Vec3, tol: f64) -> [f64; 2] {
        match self.span(&[p], tol) {
            Some((arc, pad)) => padded(arc, pad),
            None => [0.0, TAU],
        }
    }
}

/// How a Bézier piece of a loop meets the ruling at angle `theta` that a seam would run along
/// ([`Assembly::wound_band_seam`]).
pub(crate) enum Meets {
    /// Not at all: the ruling's angle is clear of the piece's, padded.
    Clear,
    /// At one point, `d` along the ruling from the vertex: `p`, at parameter `x` of the edge's form.
    Once { d: f64, p: Vec3, x: f64 },
    /// Anywhere over the heights of the piece's hull, or of the hull of the part of it that comes
    /// within its pad of the ruling's angle, from this far along the ruling (none where that hull
    /// lies behind the vertex by more than the tolerance).
    Hull(Option<f64>),
}

/// How `piece`, with its use's NURBS `form`, meets the ruling at angle `theta`, `height` giving a
/// point's height along the axis and `along` a height's distance along the ruling. A monotone
/// piece under half a turn meets it once where its angle reaches `theta` between its ends. One
/// within its pad of the ruling's angle without crossing it between its ends (a near miss), and
/// one whose angle is not monotone, may meet it anywhere over the heights of their hull: the
/// angle of the nearer end says nothing of where in between the piece comes near. A near miss
/// whose angle is monotone comes within its pad only between its nearer end and where its angle
/// is the pad away, past which it runs farther off: it may meet the ruling over the heights of
/// that part's hull alone ([`Piece::heights_between`]), the whole piece's where the part cannot
/// be cut out or the piece stays within its pad.
pub(crate) fn meets(
    frame: &Perpendicular,
    form: &Option<CurveEval>,
    piece: &Piece,
    theta: f64,
    height: impl Fn(Vec3) -> f64,
    along: impl Fn(f64) -> f64,
    tol: f64,
) -> R<Meets> {
    if (Blocked { arcs: vec![piece.blocked()] }).clear(theta) {
        return Ok(Meets::Clear);
    }
    let crossing = match (piece.runs, form) {
        (Some(_), Some(c)) => ruling_crossing(frame, c, piece.on, theta)?,
        _ => None,
    };
    Ok(match crossing {
        Some((true, p, x)) => Meets::Once { d: along(height(p)), p, x },
        near => {
            let within = match (near, form) {
                (Some((false, end, x)), Some(c)) => {
                    // Where the angle is the pad away from the ruling's, on the nearer end's side.
                    let side = wrap(frame.angle(end) - theta);
                    match ruling_crossing(frame, c, piece.on, theta + piece.pad.copysign(side))? {
                        Some((true, _, leaves)) => piece.heights_between(x, leaves, &height),
                        _ => None,
                    }
                }
                _ => None,
            };
            let [lo, hi] = within.unwrap_or(piece.heights).map(along);
            let (lo, hi) = (lo.min(hi), lo.max(hi));
            Meets::Hull((hi > -tol).then_some(lo.max(0.0)))
        }
    })
}

/// A use of a loop round a wound band ([`Assembly::wound_band_seam`]): its edge and way, its
/// edge's NURBS form ready to evaluate, and the form's pieces along the loop.
struct WoundUse {
    edge: u32,
    forward: bool,
    form: Option<CurveEval>,
    pieces: Vec<Piece>,
}

/// Where the ruling at angle `theta` meets a Bézier piece (parameters `on` of the NURBS form `c`)
/// whose angle is monotone and spans under half a turn: `(true, point, parameter)` where the
/// angle reaches `theta` between the piece's ends, else `(false, end, parameter)` with the end
/// whose angle is nearer: the ruling passes within the piece's pad of it, somewhere over its
/// hull's heights. The geometry is the kernel's ([`crate::kernel::angle_crossing`]).
fn ruling_crossing(frame: &Perpendicular, c: &CurveEval, on: [f64; 2], theta: f64) -> R<Option<(bool, Vec3, f64)>> {
    Ok(crate::kernel::angle_crossing(c, frame.origin, frame.x, frame.y, on, theta))
}

/// A Bézier piece of a loop's edge: the arc of angles about the axis it lies within, and the
/// way its angle runs along the loop (1 up, -1 down; `None` where it is not certainly one way).
pub(crate) struct Piece {
    arc: [f64; 2],
    /// How far its arc is widened where it blocks a seam ([`Perpendicular::span`]).
    pad: f64,
    runs: Option<i8>,
    /// Its parameters on the curve's NURBS form ([`Perpendicular::pieces`]), lowest first.
    on: [f64; 2],
    /// The heights along the axis its control points reach (its hull's), lowest first.
    heights: [f64; 2],
    /// Its Bézier control points on `on`, homogeneous with positive weights (none for an edge
    /// taken to reach the whole turn).
    points: Vec<[f64; 4]>,
}

impl Piece {
    /// Its control points were found to lie clear of the axis: it comes near no pole there.
    pub(crate) fn clear_of_axis(&self) -> bool {
        !self.points.is_empty()
    }

    /// The arc the piece blocks: its own, widened by its pad.
    pub(crate) fn blocked(&self) -> [f64; 2] {
        padded(self.arc, self.pad)
    }

    /// The heights (`height` of a point, lowest first) the part of the piece between parameters
    /// `a` and `b` of its form reaches: those of that part's own control points, the piece cut
    /// there as the kernel cuts a spline ([`solidcore::eval::pcurve::segment`], the piece being
    /// a Bézier curve on `on`). `None` where the piece has no control points or the part is
    /// empty or cannot be cut out.
    fn heights_between(&self, a: f64, b: f64, height: impl Fn(Vec3) -> f64) -> Option<[f64; 2]> {
        let degree = self.points.len().checked_sub(1).filter(|d| *d > 0)?;
        let [s, t] = self.on;
        let (a, b) = (a.min(b).max(s), a.max(b).min(t));
        if !(a < b) {
            return None;
        }
        let knots: Vec<f64> = std::iter::repeat_n(s, degree + 1).chain(std::iter::repeat_n(t, degree + 1)).collect();
        let (_, part) = solidcore::eval::pcurve::segment(degree, &knots, &self.points, a, b).ok()?;
        if part.len() != degree + 1 || part.iter().any(|h| !(h[3] > 0.0)) {
            return None;
        }
        let heights = part.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], h| {
            let z = height(Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]));
            [lo.min(z), hi.max(z)]
        });
        heights.iter().all(|z| z.is_finite()).then_some(heights)
    }
}

/// `arc` widened by `pad` at both ends; the whole turn where that reaches round.
fn padded([a, b]: [f64; 2], pad: f64) -> [f64; 2] {
    if !(b - a + 2.0 * pad < TAU) {
        return [0.0, TAU];
    }
    [a - pad, b + pad]
}

/// The sign of the angular speed of the planar Bézier curve with homogeneous control points
/// `a` (x·w, y·w about the axis; the angle of the point is the angle of these): `A × A'`, a
/// polynomial of degree 2n − 1 whose Bernstein coefficients are
/// `Σ_{i+j=k} C(n,i) C(n−1,j) / C(2n−1,k) · n (a_i × (a_{j+1} − a_j))`. All of one strict sign:
/// the angle runs that way over the whole piece. A coefficient's sign counts only where it
/// exceeds its rounding, `γ_K` of the sum of its terms' magnitudes (a ruling's coefficients
/// are 0, computed as a rounding either way): otherwise `None`.
pub(crate) fn angular_sign(a: &[[f64; 2]]) -> Option<i8> {
    let n = a.len().checked_sub(1).filter(|n| *n > 0)?;
    let binomial = |n: usize, k: usize| -> f64 { (0..k).fold(1.0, |acc, i| acc * (n - i) as f64 / (i + 1) as f64) };
    // Each coefficient: n + 1 terms of a binomial ratio (3n operations at most), a difference, a
    // cross product and the sum.
    let bound = gamma(6 * n + 8);
    let mut sign = 0i8;
    for k in 0..2 * n {
        let (mut c, mut size) = (0.0, 0.0);
        for i in 0..=n.min(k) {
            let j = k - i;
            if j > n - 1 {
                continue;
            }
            let (Some(&ai), Some(&aj), Some(&aj1)) = (a.get(i), a.get(j), a.get(j + 1)) else { return None };
            let f = binomial(n, i) * binomial(n - 1, j) / binomial(2 * n - 1, k) * n as f64;
            let (d0, d1) = (aj1[0] - aj[0], aj1[1] - aj[1]);
            c += f * (ai[0] * d1 - ai[1] * d0);
            size += f * (ai[0].abs() * (aj1[1].abs() + aj[1].abs()) + ai[1].abs() * (aj1[0].abs() + aj[0].abs()));
        }
        if !(c.is_finite() && size.is_finite()) {
            return None;
        }
        let s = if c > bound * size {
            1
        } else if c < -bound * size {
            -1
        } else {
            return None;
        };
        if sign != 0 && s != sign {
            return None;
        }
        sign = s;
    }
    Some(sign)
}

/// The angles two of a loop's `pieces` reach, each widened by the larger pad, save where two one
/// after the other running the same way meet at their shared end only. `all` and `most`: see
/// [`overlapping_pairs`].
fn shared_arcs(pieces: &[Piece], all: usize, most: usize) -> Option<Vec<[f64; 2]>> {
    let n = pieces.len();
    let mut arcs = Vec::new();
    for (i, j) in overlapping_pairs(pieces, all, most)? {
        let (Some(p), Some(q)) = (pieces.get(i), pieces.get(j)) else { continue };
        let next = j == i + 1 || (i == 0 && j + 1 == n);
        if next && p.runs.is_some() && p.runs == q.runs {
            continue;
        }
        arcs.extend(overlap(p.arc, q.arc).into_iter().map(|a| padded(a, p.pad.max(q.pad))));
    }
    Some(arcs)
}

/// Pairs of pieces [`overlapping_pairs`] names one by one, before it names only those that count.
const ALL_PAIRS: usize = 200_000;
/// Most pairs it names at all.
const MOST_PAIRS: usize = 2_000_000;
/// How many pieces that reach as far as a piece, with as wide a pad, make it needless: more than
/// the piece's own copy a turn away and the two pieces next to another on its loop, which
/// [`shared_arcs`] may pass over.
const REACHED_BY_OTHERS: u8 = 4;

/// The pairs `(i, j)`, `i < j`, of pieces whose arcs may share an angle ([`overlap`]), found by a
/// sweep over the arcs' starts instead of every pair: each arc (under half a turn) is laid on the
/// line from its start taken in `[0, 2π)`, and once more a turn before and after, so two arcs
/// that meet across a whole turn meet there too; sorted by start, an arc meets those still open
/// when it starts (an end at its start included). Every pair [`overlap`] finds is among them; the
/// work is the sort and the pairs, not the square of the pieces.
///
/// A rim that runs to and fro over the same angles has nearly the square of its pieces in pairs.
/// Past `all` of them only the pairs that count are named: the angles an arc shares with those
/// open at its start all begin there, so the one that reaches farthest, with the widest pad,
/// blocks what the others do, and an open arc that [`REACHED_BY_OTHERS`] others reach past is left
/// out. What the pairs block together stays the same. `None` past `most` pairs.
fn overlapping_pairs(pieces: &[Piece], all: usize, most: usize) -> Option<Vec<(usize, usize)>> {
    let mut laid: Vec<(f64, f64, usize)> = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        let [a, b] = p.arc;
        let start = a.rem_euclid(TAU);
        if !(start.is_finite() && (b - a).is_finite()) {
            continue;
        }
        for shift in [-TAU, 0.0, TAU] {
            laid.push((start + shift, start + shift + (b - a), i));
        }
    }
    laid.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut open: Vec<(f64, usize)> = Vec::new();
    let mut pairs = std::collections::BTreeSet::new();
    for &(start, end, i) in &laid {
        open.retain(|(e, _)| *e >= start);
        for &(_, j) in &open {
            if i != j {
                pairs.insert((i.min(j), i.max(j)));
            }
        }
        if pairs.len() > all {
            return pairs_that_count(pieces, &laid, most);
        }
        open.push((end, i));
    }
    Some(pairs.into_iter().collect())
}

/// [`overlapping_pairs`] past the pairs it names one by one, over the arcs `laid` by their starts.
fn pairs_that_count(pieces: &[Piece], laid: &[(f64, f64, usize)], most: usize) -> Option<Vec<(usize, usize)>> {
    // Each open arc: its end, its pad, its piece, and how many open arcs reach past it.
    let mut open: Vec<(f64, f64, usize, u8)> = Vec::new();
    let mut pairs = Vec::new();
    for &(start, end, i) in laid {
        let pad = pieces.get(i)?.pad;
        open.retain(|(e, ..)| *e >= start);
        pairs.extend(open.iter().filter(|o| o.2 != i).map(|o| (i.min(o.2), i.max(o.2))));
        if pairs.len() > most {
            return None;
        }
        let mut past = 0u8;
        for (e, p, _, by) in &mut open {
            if *e >= end && *p >= pad {
                past = past.saturating_add(1);
            } else if *e <= end && *p <= pad {
                *by = by.saturating_add(1);
            }
        }
        open.retain(|(.., by)| *by < REACHED_BY_OTHERS);
        if past < REACHED_BY_OTHERS {
            open.push((end, pad, i, past));
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    Some(pairs)
}

/// The angles two arcs both reach (none, one arc, or two where they meet round both ends).
fn overlap(p: [f64; 2], q: [f64; 2]) -> Vec<[f64; 2]> {
    let w1 = p[1] - p[0];
    let s = (q[0] - p[0]).rem_euclid(TAU);
    let e = s + (q[1] - q[0]);
    let mut out = Vec::new();
    for shift in [0.0, -TAU] {
        let (lo, hi) = ((s + shift).max(0.0), (e + shift).min(w1));
        if lo <= hi {
            out.push([p[0] + lo, p[0] + hi]);
        }
    }
    out
}

/// Arcs of angle about an axis that a face's other loops can reach ([`Assembly::blocked_angles`]).
pub(crate) struct Blocked {
    pub(crate) arcs: Vec<[f64; 2]>,
}

impl Blocked {
    /// `angle` is outside every arc.
    pub(crate) fn clear(&self, angle: f64) -> bool {
        self.arcs.iter().all(|[a, b]| (angle - a).rem_euclid(TAU) > b - a)
    }

    /// The middle of the widest range of angles no arc reaches, if any is left (with no arcs,
    /// the frame's angle 0).
    pub(crate) fn widest_clear(&self) -> Option<f64> {
        if self.arcs.is_empty() {
            return Some(0.0);
        }
        // The arcs from 0 up, merged where they overlap; the gaps between them round the turn.
        let mut arcs: Vec<[f64; 2]> = self
            .arcs
            .iter()
            .map(|[a, b]| {
                let s = a.rem_euclid(TAU);
                [s, s + (b - a)]
            })
            .collect();
        arcs.sort_by(|x, y| x[0].total_cmp(&y[0]));
        let mut merged: Vec<[f64; 2]> = Vec::new();
        for [a, b] in arcs {
            match merged.last_mut() {
                Some(last) if a <= last[1] => last[1] = last[1].max(b),
                _ => merged.push([a, b]),
            }
        }
        // The last arc may run past a turn over the first ones.
        while merged.len() > 1 {
            let (Some(last), Some(head)) = (merged.last().copied(), merged.first().copied()) else { break };
            if last[1] - TAU < head[0] {
                break;
            }
            merged.pop();
            if let Some(h) = merged.first_mut() {
                *h = [last[0] - TAU, h[1].max(last[1] - TAU)];
            }
        }
        // The first arc, run back from 0 by the one it took in, may now reach over the arcs
        // after it: those are part of it, not the start of a gap.
        let mut joined: Vec<[f64; 2]> = Vec::new();
        for [a, b] in merged {
            match joined.last_mut() {
                Some(last) if a <= last[1] => last[1] = last[1].max(b),
                _ => joined.push([a, b]),
            }
        }
        let merged = joined;
        let first = *merged.first()?;
        let mut best: Option<(f64, f64)> = None;
        for (k, m) in merged.iter().enumerate() {
            let next = merged.get(k + 1).map_or(first[0] + TAU, |n| n[0]);
            let width = next - m[1];
            if width > 0.0 && best.is_none_or(|(w, _)| width > w) {
                best = Some((width, m[1] + 0.5 * width));
            }
        }
        best.map(|(_, middle)| middle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An arc that runs past the whole turn over the first arcs takes them in, and with them
    /// every arc its far end reaches: [−30°, 120°] over [0°, 6°] and [30°, 36°]. Beside
    /// [150°, 290°] that leaves 120° to 150° and 290° to 330° clear, so the widest clear range
    /// has its middle at 310°. The arc at 30° was left standing as the start of a range from
    /// 36° to 150°, whose middle, 93°, lies in the first arc (found in review of #7075).
    #[test]
    fn the_widest_clear_range_is_clear_of_an_arc_that_wraps_over_others() {
        let arcs: Vec<[f64; 2]> = [[-30.0_f64, 120.0], [0.0, 6.0], [30.0, 36.0], [150.0, 290.0]].iter().map(|a| a.map(f64::to_radians)).collect();
        for turn in 0..4 {
            let mut arcs = arcs.clone();
            arcs.rotate_left(turn);
            let blocked = Blocked { arcs };
            let middle = blocked.widest_clear().unwrap();
            assert!(blocked.clear(middle), "{turn}: {} degrees lies in an arc", middle.to_degrees());
            assert!((middle - 310.0_f64.to_radians()).abs() < 1e-12, "{turn}: {} degrees", middle.to_degrees());
        }
    }

    /// A spindle torus's inner sheet is an arc of a circle centred beyond the axis: here the
    /// circle of radius 5 about (−3, 0) in (ρ, z), from (0, −4) to (0, 4), one rational
    /// quadratic whose middle control is where the end tangents meet, ρ = −3 + 5 / (3/5) = 16/3,
    /// with the weight 3/5. An ellipsoid of radii 5 and 8 in two quarters, its knot at a third,
    /// has at a quarter and a half of its parameter two points of equal ρ and opposite heights,
    /// and such a pair gives the circle formula one centre beyond the axis: it is no circle.
    #[test]
    fn only_a_circle_s_arc_is_a_spindle_torus_s_inner_sheet() {
        let sheet = |knots: Vec<f64>, controls: &[(f64, f64, f64)], pole: f64| {
            let profile = BCurve::RationalSpline { knots, homogeneous: controls.iter().map(|&(x, z, w)| [x * w, 0.0, z * w, w]).collect() };
            let ax = Axis {
                origin: Vec3::new(0.0, 0.0, 0.0),
                z: Vec3::new(0.0, 0.0, 1.0),
                kind: Kind::Revolved(profile.clone()),
                poles: [Some(Vec3::new(0.0, 0.0, -pole)), Some(Vec3::new(0.0, 0.0, pole))],
                period: TAU,
            };
            spindle_inner_sheet(&profile, &ax, 1e-7)
        };
        assert!(sheet(vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], &[(0.0, -4.0, 1.0), (16.0 / 3.0, 0.0, 0.6), (0.0, 4.0, 1.0)], 4.0));
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let ellipse = [(0.0, -8.0, 1.0), (5.0, -8.0, h), (5.0, 0.0, 1.0), (5.0, 8.0, h), (0.0, 8.0, 1.0)];
        assert!(!sheet(vec![0.0, 0.0, 0.0, 1.0 / 3.0, 1.0 / 3.0, 1.0, 1.0, 1.0], &ellipse, 8.0));
    }

    #[test]
    fn geometric_seam_meetings_keep_two_crossings_inside_one_projection_bracket() {
        // y=(t-a)(t-b), z=20t: a=129/256 and b=131/256 are both between 32/64
        // and 33/64. The old 64 brackets see positive y at both ends, missing both.
        let (a, b) = (129.0 / 256.0, 131.0 / 256.0);
        let curve = BCurve::Spline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![[10.0, a * b, 0.0], [10.0, a * b - 0.5 * (a + b), 10.0], [10.0, (1.0 - a) * (1.0 - b), 20.0]],
        };
        let line = BCurve::Spline { knots: vec![0.0, 0.0, 20.0, 20.0], points: vec![[10.0, 0.0, 0.0], [10.0, 0.0, 20.0]] };
        let meetings = crate::kernel::curve_meetings(&curve, [0.0, 1.0], &line, [0.0, 20.0], 1e-7).unwrap();
        assert_eq!(meetings.len(), 2, "{meetings:?}");
        for root in [a, b] {
            assert!(meetings.iter().any(|m| (m[0] - root).abs() < 1e-8 && (m[1] - 20.0 * root).abs() < 1e-7), "{root}: {meetings:?}");
        }
    }

    #[test]
    fn a_rim_that_only_touches_the_seam_line_is_told_from_one_that_crosses_it() {
        // The side x=10 of a square tube, its boundary column at y=0. Every edge lies in that side.
        let profile = [[10.0, 0.0], [10.0, 10.0], [-10.0, 10.0], [-10.0, -10.0], [10.0, -10.0], [10.0, 0.0]];
        let surface = BSurface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0],
            v_knots: vec![0.0, 0.0, 20.0, 20.0],
            points: profile.into_iter().map(|[x, y]| vec![[x, y, 0.0], [x, y, 20.0]]).collect(),
        };
        let eval = SurfaceEval::new(&surface).unwrap();
        let ax = spline_axis(&surface, &eval).unwrap().unwrap();
        let seam = SeamLine::new(&ax, &eval).unwrap().unwrap();
        // A parabola through three controls (y, z), z = 8 to 18 in even steps: z = 8 + 10t.
        let bow = |y: [f64; 3]| BCurve::Spline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![[10.0, y[0], 8.0], [10.0, y[1], 13.0], [10.0, y[2], 18.0]],
        };
        let mut asm = Assembly::new(1e-5, None);
        let mut add = |curve: BCurve, on: [f64; 2], ends: [[f64; 2]; 2]| {
            let [a, b] = ends.map(|[y, z]| asm.add_vertex([10.0, y, z]).unwrap());
            asm.add_edge(1, curve, on, [a, b]).unwrap().0
        };
        // y = (2t-1)² touches the column at t = 1/2; y = 2t-1 crosses it there.
        let touching = add(bow([1.0, -1.0, 1.0]), [0.0, 1.0], [[1.0, 8.0], [1.0, 18.0]]);
        let crossing = add(bow([-1.0, 0.0, 1.0]), [0.0, 1.0], [[-1.0, 8.0], [1.0, 18.0]]);
        let touches = |edge: u32, found: &[f64]| -> Vec<bool> {
            let meeting = |(order, &t): (usize, &f64)| SplineMeeting { across: 8.0 + 10.0 * t, rim: 0, edge, parameter: t, vertex: None, order };
            let all: Vec<SplineMeeting> = found.iter().enumerate().map(meeting).collect();
            all.iter().map(|m| asm.only_touches(m, &[(edge, true)], &all, &seam).unwrap()).collect()
        };
        assert_eq!(touches(touching, &[0.5]), [true]);
        assert_eq!(touches(crossing, &[0.5]), [false]);
        // Found at both ends of the stretch within the tolerance, or twice a rounding apart.
        assert_eq!(touches(touching, &[0.499, 0.501]), [true, true]);
        assert_eq!(touches(touching, &[0.5, 0.5 + 1e-9]), [true, true]);
        assert_eq!(touches(crossing, &[0.5, 0.5 + 1e-11]), [false, false]);
    }

    #[test]
    fn a_vertex_where_each_edge_only_touches_the_seam_line_can_still_be_a_crossing() {
        let profile = [[10.0, 0.0], [10.0, 10.0], [-10.0, 10.0], [-10.0, -10.0], [10.0, -10.0], [10.0, 0.0]];
        let surface = BSurface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0],
            v_knots: vec![0.0, 0.0, 20.0, 20.0],
            points: profile.into_iter().map(|[x, y]| vec![[x, y, 0.0], [x, y, 20.0]]).collect(),
        };
        let eval = SurfaceEval::new(&surface).unwrap();
        let ax = spline_axis(&surface, &eval).unwrap().unwrap();
        let seam = SeamLine::new(&ax, &eval).unwrap().unwrap();
        // Up to the vertex (10, 0, 13) and on from it, each a parabola (y, z).
        let edge = |y: [f64; 3], z: [f64; 3]| BCurve::Spline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: (0..3).map(|i| [10.0, y[i], z[i]]).collect(),
        };
        let (low, high) = ([8.0, 10.5, 13.0], [13.0, 15.5, 18.0]);
        for (case, before, after, expected) in [
            // y = (1-t)² then y = t²: both leave the column along it, to the same side.
            ("a smooth touch", [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], true),
            // The second to the other side: the rim crosses, though each edge only touches.
            ("a smooth crossing", [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], false),
            // A corner on the column, clear of it on both edges, can take the seam's end.
            ("a corner", [1.0, 0.5, 0.0], [0.0, 0.5, 1.0], false),
            // The second runs along the column.
            ("along the column", [1.0, 0.0, 0.0], [0.0, 0.0, 0.0], false),
        ] {
            let mut asm = Assembly::new(1e-5, None);
            let a = asm.add_vertex([10.0, before[0], 8.0]).unwrap();
            let v = asm.add_vertex([10.0, 0.0, 13.0]).unwrap();
            let b = asm.add_vertex([10.0, after[2], 18.0]).unwrap();
            let into = asm.add_edge(1, edge(before, low), [0.0, 1.0], [a, v]).unwrap();
            let out = asm.add_edge(2, edge(after, high), [0.0, 1.0], [v, b]).unwrap();
            let at = SplineMeeting { across: 13.0, rim: 0, edge: out.0, parameter: 0.0, vertex: Some(v), order: 0 };
            assert_eq!(asm.only_touches(&at, &[into, out], &[at], &seam).unwrap(), expected, "{case}");
        }
    }

    /// The ends of the seam of face `fi`, the edge its first loop uses twice, by height.
    fn seam_ends(asm: &Assembly<'_>, fi: usize) -> [[f64; 3]; 2] {
        let Bound::Edges(es) = &asm.faces[fi].loops[0] else { panic!("a loop of edges") };
        let twice = both_ways(es);
        assert_eq!(twice.len(), 1, "{es:?}");
        let mut ends = asm.edges[twice[0] as usize].vertices.map(|v| asm.vertices[v as usize].point);
        ends.sort_by(|a, b| a[2].total_cmp(&b[2]));
        ends
    }

    fn assert_near(found: [[f64; 3]; 2], expected: [[f64; 3]; 2], case: &str) {
        let near = found.iter().flatten().zip(expected.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6);
        assert!(near, "{case}: {found:?}, expected {expected:?}");
    }

    /// A square pyramid, 20 mm wide at z = 0 and 20 mm high, as one spline closed around its axis;
    /// its start line runs up the middle of the side x = 10 - z/2. The face is the part above a
    /// rim, which runs round three sides at z = 12 and comes down on that side to z = 4 along a
    /// cubic with z = 4 + 8t.
    ///
    /// With y = -32 (t-1/4)(t-1/2)(t-3/4) the cubic crosses the line at the heights 6, 8, and 10.
    /// From the apex the face is on the line down to 10: a seam from 6 would leave it twice.
    ///
    /// With y = -(64/3) (t-1/4)^2 (t-3/4) it touches the line at 6 and crosses it at 10. The
    /// surface is started across from there, where the rim is at (-4, 0, 12).
    #[test]
    fn a_spline_caps_seam_ends_at_the_crossing_nearest_its_pole() {
        let profile = [[10.0, 0.0], [10.0, 10.0], [-10.0, 10.0], [-10.0, -10.0], [10.0, -10.0], [10.0, 0.0]];
        let apex = [0.0, 0.0, 20.0];
        let crossing = [3.0, -13.0 / 3.0, 13.0 / 3.0, -3.0];
        let touching = [1.0, -19.0 / 9.0, 11.0 / 3.0, -3.0];
        for (case, y, apex_first, low, start_x) in [
            ("three crossings", crossing, false, [5.0, 0.0, 10.0], 10.0),
            ("three crossings, apex first", crossing, true, [5.0, 0.0, 10.0], 10.0),
            ("a touch and a crossing", touching, false, [-4.0, 0.0, 12.0], -10.0),
            ("a touch and a crossing, apex first", touching, true, [-4.0, 0.0, 12.0], -10.0),
        ] {
            let surface = BSurface::Spline {
                u_knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0],
                v_knots: vec![0.0, 0.0, 20.0, 20.0],
                points: profile.iter().map(|&[x, y]| if apex_first { vec![apex, [x, y, 0.0]] } else { vec![[x, y, 0.0], apex] }).collect(),
            };
            let mut asm = Assembly::new(1e-5, None);
            let corners =
                [[8.0, y[0], 4.0], [4.0, -3.0, 12.0], [4.0, -4.0, 12.0], [-4.0, -4.0, 12.0], [-4.0, 4.0, 12.0], [4.0, 4.0, 12.0], [8.0, 8.0, 4.0]];
            let vertices = corners.map(|p| asm.add_vertex(p).unwrap());
            let mut rim = Vec::new();
            for k in 0..7 {
                let next = (k + 1) % 7;
                let curve = if k == 0 {
                    BCurve::Spline {
                        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                        points: (0..4).map(|i| [8.0 - 4.0 * i as f64 / 3.0, y[i], 4.0 + 8.0 * i as f64 / 3.0]).collect(),
                    }
                } else {
                    BCurve::Line { start: corners[k], end: corners[next] }
                };
                rim.push(asm.add_edge(k as u64 + 1, curve, [0.0, 1.0], [vertices[k], vertices[next]]).unwrap());
            }
            // The rim as written runs back round the axis; the apex is left of it where v starts.
            if !apex_first {
                super::super::reverse(&mut rim);
            }
            let face = asm.add_face(9, surface, vec![Bound::Edges(rim)], Some(0), true).unwrap();
            assert_eq!(asm.add_seams(&mut [vec![(face, true)]]), Ok((1, 0)), "{case}");
            assert_near(seam_ends(&asm, 0), [low, apex], case);
            let BSurface::Spline { points, .. } = &asm.faces[0].surface else { panic!("a spline") };
            let start = if apex_first { points[0][1] } else { points[0][0] };
            assert_eq!(start, [start_x, 0.0, 0.0], "{case}");
        }
    }

    /// A square tube with a round hole, radius 3, in the side its start line (10, 0, z) runs up.
    /// Centred at y = 3 the hole only touches the line, and the surface is started across from it,
    /// at x = -10. Centred at y = 1 it crosses the line, and at y = 5 it is clear of it: the seam
    /// stays on the start line.
    #[test]
    fn a_hole_that_only_touches_a_spline_bands_start_line_moves_the_seam() {
        let square = [[10.0, -10.0], [10.0, 10.0], [-10.0, 10.0], [-10.0, -10.0]];
        let profile = [[10.0, 0.0], [10.0, 10.0], [-10.0, 10.0], [-10.0, -10.0], [10.0, -10.0], [10.0, 0.0]];
        for (centre, x) in [(3.0, -10.0), (1.0, 10.0), (5.0, 10.0)] {
            let surface = BSurface::Spline {
                u_knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0],
                v_knots: vec![0.0, 0.0, 20.0, 20.0],
                points: profile.iter().map(|&[x, y]| vec![[x, y, 0.0], [x, y, 20.0]]).collect(),
            };
            let mut asm = Assembly::new(1e-5, None);
            let mut loops = Vec::new();
            for z in [0.0, 20.0] {
                let corners = square.map(|[x, y]| [x, y, z]);
                let vertices = corners.map(|p| asm.add_vertex(p).unwrap());
                let mut rim = Vec::new();
                for k in 0..4 {
                    let next = (k + 1) % 4;
                    let line = BCurve::Line { start: corners[k], end: corners[next] };
                    rim.push(asm.add_edge(k as u64 + 1, line, [0.0, 1.0], [vertices[k], vertices[next]]).unwrap());
                }
                if z > 0.0 {
                    super::super::reverse(&mut rim);
                }
                loops.push(Bound::Edges(rim));
            }
            let v = asm.add_vertex([10.0, centre + 3.0, 10.0]).unwrap();
            let frame = Frame { origin: [10.0, centre, 10.0], x_axis: [0.0, 1.0, 0.0], y_axis: [0.0, 0.0, 1.0] };
            let (e, along) = asm.add_edge(8, BCurve::Circle { frame, radius: 3.0 }, [0.0, TAU], [v, v]).unwrap();
            loops.push(Bound::Edges(vec![(e, !along)]));
            let face = asm.add_face(9, surface, loops, Some(0), true).unwrap();
            let case = format!("a hole centred at y = {centre}");
            assert_eq!(asm.add_seams(&mut [vec![(face, true)]]), Ok((1, 0)), "{case}");
            assert_eq!(asm.faces[0].loops.len(), 2, "{case}");
            assert_near(seam_ends(&asm, 0), [[x, 0.0, 0.0], [x, 0.0, 20.0]], &case);
        }
    }

    #[test]
    fn a_fitted_notch_edge_keeps_its_projected_seam_crossings() {
        let profile = [[10.0, 0.0], [10.0, 10.0], [-10.0, 10.0], [-10.0, -10.0], [10.0, -10.0], [10.0, 0.0]];
        let surface = BSurface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0],
            v_knots: vec![0.0, 0.0, 20.0, 20.0],
            points: profile.into_iter().map(|[x, y]| vec![[x, y, 0.0], [x, y, 20.0]]).collect(),
        };
        let eval = SurfaceEval::new(&surface).unwrap();
        // The edge is ten file tolerances off the wall: it has no 3D meeting with the
        // boundary column, but its feet on the wall cross it at t=1/4 and 3/4.
        let curve = BCurve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: vec![[10.0001, 3.0, 18.0], [10.0001, -7.0 / 3.0, 44.0 / 3.0], [10.0001, -7.0 / 3.0, 34.0 / 3.0], [10.0001, 3.0, 8.0]],
        };
        let mut asm = Assembly::new(1e-5, None);
        let a = asm.add_vertex([10.0001, 3.0, 18.0]).unwrap();
        let b = asm.add_vertex([10.0001, 3.0, 8.0]).unwrap();
        let (edge, _) = asm.add_edge(1, curve.clone(), [0.0, 1.0], [a, b]).unwrap();
        let ax = spline_axis(&surface, &eval).unwrap().unwrap();
        let Kind::Iso { line, .. } = ax.kind else { panic!("a closed spline's axis") };
        assert!(crate::kernel::curve_meetings(&curve, [0.0, 1.0], &line, [0.0, 20.0], asm.tol).unwrap().is_empty());
        let roots: Vec<f64> = asm.crossing_candidates(edge, 0, 0.0, 5.0, &eval).unwrap().into_iter().flatten().collect();
        for root in [0.25, 0.75] {
            assert!(roots.iter().any(|t| (t - root).abs() < 1e-8), "{root}: {roots:?}");
        }
        assert!((asm.crossing(edge, 0, 0.0, 5.0, &eval).unwrap().unwrap() - 0.25).abs() < 1e-8);
    }

    #[test]
    fn a_spline_rim_with_an_excursion_between_eighths_is_not_a_pole() {
        // The lower rim is at the origin except for a linear out-and-back between 1/32
        // and 3/32. The displacement at the middle knot is 1e-4 mm, above the 1e-9 mm
        // pole tolerance at the origin. None of the eighths is inside that interval.
        let surface = |excursion| BSurface::Spline {
            u_knots: vec![0.0, 0.0, 1.0 / 32.0, 1.0 / 16.0, 3.0 / 32.0, 0.5, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![
                vec![[0.0; 3], [1.0, 0.0, 1.0]],
                vec![[0.0; 3], [0.5, 0.5, 1.0]],
                vec![[excursion, 0.0, 0.0], [0.0, 1.0, 1.0]],
                vec![[0.0; 3], [-1.0, 0.0, 1.0]],
                vec![[0.0; 3], [0.0, -1.0, 1.0]],
                vec![[0.0; 3], [1.0, 0.0, 1.0]],
            ],
        };
        for (excursion, pole) in [(0.0, Some(Vec3::new(0.0, 0.0, 0.0))), (1e-4, None)] {
            let s = surface(excursion);
            let eval = SurfaceEval::new(&s).unwrap();
            assert_eq!(eval.point([1.0 / 16.0, 0.0]), Some(Vec3::new(excursion, 0.0, 0.0)));
            assert_eq!(spline_axis(&s, &eval).unwrap().unwrap().poles, [pole, None]);
        }
    }

    #[test]
    fn a_rational_spline_rim_inside_pole_tolerance_can_have_controls_outside() {
        // The middle control is 3r from the origin with weight 1/4. Its rational basis
        // coefficient peaks at 1/5 at u = 1/2, so the entire rim stays within 3r/5.
        let r = 1e-9;
        let s = BSurface::RationalSpline {
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: vec![
                vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 1.0, 1.0]],
                vec![[0.75 * r, 0.0, 0.0, 0.25], [-1.0, 0.0, 1.0, 1.0]],
                vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 1.0, 1.0]],
            ],
        };
        let origin = Vec3::new(0.0, 0.0, 0.0);
        let eval = SurfaceEval::new(&s).unwrap();
        let middle = eval.point([0.5, 0.0]).unwrap();
        assert!((middle.x - 0.6 * r).abs() <= f64::EPSILON * r);
        assert_eq!(spline_axis(&s, &eval).unwrap().unwrap().poles, [Some(origin), None]);
    }

    #[test]
    fn a_rational_spline_rim_with_unequal_weights_can_be_an_exact_pole() {
        // The entire lower rim is (1, 0, 0): its homogeneous rows are all (w, 0, 0, w).
        // The small weight changes neither that point nor the upper rim's weights.
        let w = det::powi(2.0, -30);
        let s = BSurface::RationalSpline {
            u_knots: vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: vec![
                vec![[1.0, 0.0, 0.0, 1.0], [2.0, 0.0, 1.0, 1.0]],
                vec![[w, 0.0, 0.0, w], [1.0, 1.0, 1.0, 1.0]],
                vec![[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]],
                vec![[1.0, 0.0, 0.0, 1.0], [1.0, -1.0, 1.0, 1.0]],
                vec![[1.0, 0.0, 0.0, 1.0], [2.0, 0.0, 1.0, 1.0]],
            ],
        };
        let eval = SurfaceEval::new(&s).unwrap();
        let centre = Vec3::new(1.0, 0.0, 0.0);
        assert_eq!(eval.iso_reach([0.0, 0.0], 0, (0.0, 1.0), centre, 2e-9).unwrap(), Some(true));
        assert_eq!(spline_axis(&s, &eval).unwrap().unwrap().poles, [Some(Vec3::new(1.0, 0.0, 0.0)), None]);
    }

    #[test]
    fn near_miss_restart_requires_exact_seam_closure() {
        // Degree-1 closed loop along u with a 1e-8 seam gap between first and last rows.
        let u_knots = vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0];
        let v_knots = vec![0.0, 0.0, 1.0, 1.0];
        let mut points = vec![
            vec![[10.0, 0.0, 0.0], [10.0, 0.0, 10.0]],
            vec![[0.0, 10.0, 0.0], [0.0, 10.0, 10.0]],
            vec![[-10.0, 0.0, 0.0], [-10.0, 0.0, 10.0]],
            vec![[0.0, -10.0, 0.0], [0.0, -10.0, 10.0]],
            vec![[10.0, 1e-8, 0.0], [10.0, 1e-8, 10.0]],
        ];
        let s_gap = BSurface::Spline { u_knots: u_knots.clone(), v_knots: v_knots.clone(), points: points.clone() };
        assert!(restarted(&s_gap, 0.75, 1.0, true).is_none());
        points[4] = points[0].clone();
        let s_exact = BSurface::Spline { u_knots, v_knots, points };
        assert!(restarted(&s_exact, 0.75, 1.0, true).is_some());
    }

    #[test]
    fn near_miss_restart_preserves_and_remaps_supplied_pcurves() {
        let knots_u = vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0];
        let knots_v = vec![0.0, 0.0, 1.0, 1.0];
        let r = 10.0_f64;
        let s2 = std::f64::consts::FRAC_1_SQRT_2;
        let qpts = [
            [r, 0.0, 1.0],
            [r * s2, r * s2, s2],
            [0.0, r, 1.0],
            [-r * s2, r * s2, s2],
            [-r, 0.0, 1.0],
            [-r * s2, -r * s2, s2],
            [0.0, -r, 1.0],
            [r * s2, -r * s2, s2],
            [r, 0.0, 1.0],
        ];
        let hom: Vec<Vec<[f64; 4]>> = qpts.into_iter().map(|[x, y, w]| vec![[x, y, 0.0, w], [x, y, 10.0 * w, w]]).collect();
        let surface = BSurface::RationalSpline { u_knots: knots_u, v_knots: knots_v, homogeneous: hom };
        let eval = SurfaceEval::new(&surface).unwrap();

        let p00 = eval.point([0.01, 0.0]).unwrap();
        let p10 = eval.point([0.4, 0.0]).unwrap();
        let p11 = eval.point([0.4, 1.0]).unwrap();
        let p01 = eval.point([0.01, 1.0]).unwrap();

        let mut asm = Assembly::new(1e-3, None);
        let v00 = asm.add_vertex([p00.x, p00.y, p00.z]).unwrap();
        let v10 = asm.add_vertex([p10.x, p10.y, p10.z]).unwrap();
        let v11 = asm.add_vertex([p11.x, p11.y, p11.z]).unwrap();
        let v01 = asm.add_vertex([p01.x, p01.y, p01.z]).unwrap();

        let line = |a: Vec3, b: Vec3| BCurve::Line { start: [a.x, a.y, a.z], end: [b.x, b.y, b.z] };
        let (e0, a0) = asm.add_edge(1, line(p00, p10), [0.0, 1.0], [v00, v10]).unwrap();
        let (e1, a1) = asm.add_edge(2, line(p10, p11), [0.0, 1.0], [v10, v11]).unwrap();
        let (e2, a2) = asm.add_edge(3, line(p11, p01), [0.0, 1.0], [v11, v01]).unwrap();
        let (e3, a3) = asm.add_edge(4, line(p01, p00), [0.0, 1.0], [v01, v00]).unwrap();

        let curved_pcurve = Curve2::Spline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: vec![[0.01, 0.0], [0.205, 0.05], [0.4, 0.0]] };
        let straight = |[u0, v0]: [f64; 2], [u1, v1]: [f64; 2]| Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[u0, v0], [u1, v1]] };
        let uses = vec![(e0, a0), (e1, a1), (e2, a2), (e3, a3)];
        let pcs = vec![
            Some(curved_pcurve),
            Some(straight([0.4, 0.0], [0.4, 1.0])),
            Some(straight([0.4, 1.0], [0.01, 1.0])),
            Some(straight([0.01, 1.0], [0.01, 0.0])),
        ];
        let fi = asm.add_face_with_pcurves(10, surface, vec![Bound::Edges(uses)], Some(0), true, vec![pcs]).unwrap();
        let turned = asm.start_splines_clear_of_faces().unwrap();
        assert_eq!(turned, 1);
        let f = &asm.faces[fi as usize];
        let given = f.given.as_ref().expect("remapped pcurves preserved");
        assert_eq!(given.surface, f.surface);
        let new_u0 = match &f.surface {
            BSurface::RationalSpline { u_knots, .. } => Some(u_knots[2]),
            _ => None,
        }
        .expect("restarted surface should remain a rational spline");
        assert!(new_u0 > 0.4);
        let shifted_pc = given.pcurves[0][0].as_ref().unwrap();
        assert_eq!(super::super::pcurve_span(shifted_pc, 0), Some([1.01, 1.4]));
    }
}

#[cfg(test)]
mod shared_arc_tests {
    use super::*;

    /// The pairs that count block the angles all pairs do, over loops of pieces strewn round the
    /// axis (few open at once, many, and pads of their own), and far fewer are named where the
    /// pieces run to and fro over the same angles; past the most pairs none are.
    #[test]
    fn the_pairs_that_count_block_what_all_pairs_do() {
        let mut seed = 11u64;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            f64::from((seed >> 40) as u32) / f64::from(1u32 << 24)
        };
        let piece = |arc: [f64; 2], pad: f64, runs: Option<i8>| Piece { arc, pad, runs, on: [0.0, 1.0], heights: [0.0, 0.0], points: Vec::new() };
        let everything = usize::MAX;
        for (count, width) in [(12, 0.3), (60, 0.2), (400, 0.02), (400, 1.5)] {
            for one_pad in [true, false] {
                let mut pieces = Vec::new();
                for _ in 0..count {
                    let a = next() * 20.0 - 10.0;
                    let pad = if one_pad { 1e-4 } else { 1e-2 * next() };
                    let runs = [None, Some(1), Some(-1), Some(1)][(next() * 4.0) as usize];
                    pieces.push(piece([a, a + width * next()], pad, runs));
                }
                let all = Blocked { arcs: shared_arcs(&pieces, everything, everything).unwrap() };
                let some = Blocked { arcs: shared_arcs(&pieces, 0, everything).unwrap() };
                for k in 0..5_000 {
                    let angle = f64::from(k) * TAU / 5_000.0;
                    assert_eq!(all.clear(angle), some.clear(angle), "{count} {width} {angle}");
                }
            }
        }
        // 2,000 passes over a hundredth of a turn.
        let to_and_fro: Vec<Piece> = (0..2_000).map(|k| piece([0.0, 0.06], 1e-4, Some(if k % 2 == 0 { 1 } else { -1 }))).collect();
        assert_eq!(overlapping_pairs(&to_and_fro, everything, everything).unwrap().len(), 1_999_000);
        let some = overlapping_pairs(&to_and_fro, 1_000, everything).unwrap();
        assert!(some.len() < 20_000, "{}", some.len());
        let blocked = Blocked { arcs: shared_arcs(&to_and_fro, 1_000, everything).unwrap() };
        assert!(!blocked.clear(0.03) && blocked.clear(0.07) && blocked.clear(6.2));
        assert!(overlapping_pairs(&to_and_fro, 1_000, 5_000).is_none());
    }
}
