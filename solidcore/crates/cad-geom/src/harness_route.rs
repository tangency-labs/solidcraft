//! Ways for a bundle through a machine: the certified least bend radius of a path
//! ([`certify_bend_radius`]), a search for a clear way between two ports ([`auto_route`]) and the
//! easing of routes whose bends are too tight or that run too near something ([`relax_routes`]).
//!
//! What is in the way is an [`ObstacleField`], which answers how far a point is from the nearest
//! thing. That distance changes by no more than the point moves, so one answer clears a ball, and
//! a path is checked by stepping from ball to ball: nothing thin is stepped over.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

use cad_values::Vec3;

use crate::Aabb3;
use crate::bezier::{HPoint, SpaceBezier};
use crate::det;
use crate::harness_bundle::HarnessError;
use crate::harness_drc::segment_box_distance;
use crate::interval::{Ivl, round_down, round_up};
use crate::path::{PathSpan, rotate_about};
use crate::vec_geom::Vec3Geom as _;

/// The turn between two spans, radians, above which they meet in a corner.
pub(crate) const CORNER_ANGLE: f64 = 1e-3;

/// The least step of a check along a path. A path it passes keeps its distance to within half
/// this.
const CHECK_STEP: f64 = 0.05;

/// The least step while a route is being shaped; the shaped route is checked at [`CHECK_STEP`].
const SHAPE_STEP: f64 = 0.5;

// --- bends ---------------------------------------------------------------------------------------

/// The least bend radius of a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BendCertificate {
    /// The path bends no tighter than this anywhere: infinite for a straight one, 0 where it has
    /// a corner or a cusp.
    pub certified_radius: f64,
    /// The least radius found at a point of it; at least the certified one and, but at a cusp,
    /// within a five-hundredth of it.
    pub attained_radius: f64,
    /// That point.
    pub at: Vec3,
    /// The span it is on.
    pub span: usize,
}

/// A control point as intervals.
type IvlPoint = [Ivl; 3];

/// A piece of a span waiting to be looked at more closely.
struct Piece {
    /// Its curvature is nowhere above this.
    bound: f64,
    span: usize,
    ctrl: Vec<IvlPoint>,
}

impl PartialEq for Piece {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Piece {}
impl PartialOrd for Piece {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Piece {
    fn cmp(&self, other: &Self) -> Ordering {
        self.bound
            .total_cmp(&other.bound)
            .then(other.span.cmp(&self.span))
    }
}

/// The least bend radius along `spans`, proven: no point of the path bends tighter than
/// [`BendCertificate::certified_radius`].
///
/// A line does not bend and an arc bends by its own radius. For a polynomial Bézier span the
/// numerator and denominator of its curvature `|r' × r''| / |r'|³` are bounded by the control
/// points of `r' × r''` and `r' · r'`, in interval arithmetic, and the span is halved where the
/// bound is worst until it is within a five-hundredth of a curvature some point has.
///
/// # Errors
///
/// No spans, or one that does not evaluate or is rational (weights that differ): its curvature is
/// not bounded here, and a guess would not be a proof.
pub fn certify_bend_radius(spans: &[PathSpan]) -> Result<BendCertificate, HarnessError> {
    /// Halvings after which the bound reached is given as it is.
    const MOST: usize = 20_000;
    let refuse = |reason: String| HarnessError::new("bend radius", reason);
    let first = spans
        .first()
        .ok_or_else(|| refuse("there is no path".into()))?;
    let mut found = Worst {
        curvature: 0.0,
        at: first.start(),
        span: 0,
    };
    let mut bound: f64 = 0.0;
    let mut queue = BinaryHeap::new();
    let mut last: Option<Vec3> = None;
    for (i, span) in spans.iter().enumerate() {
        let span = match *span {
            PathSpan::Curve { plane, seg } => PathSpan::of_sketch(&plane, &seg),
            other => other,
        };
        if let Some((from, to)) = span.tangents() {
            if last.is_some_and(|t| t.dot(from) < det::cos(CORNER_ANGLE)) {
                found.offer(f64::INFINITY, span.start(), i);
                bound = f64::INFINITY;
            }
            last = Some(to);
        }
        match span {
            PathSpan::Line { a, b } => {
                if !(a.is_finite() && b.is_finite()) {
                    return Err(refuse(format!("span {i} is not finite")));
                }
            }
            PathSpan::Arc { a, center, .. } => {
                let radius = a.dist(center);
                if !radius.is_finite() {
                    return Err(refuse(format!("span {i} is not finite")));
                }
                found.offer(1.0 / radius, a, i);
                bound = bound.max(1.0 / radius);
            }
            PathSpan::Curve { .. } | PathSpan::Bezier(_) => {
                let bezier = span
                    .space_bezier()
                    .ok_or_else(|| refuse(format!("span {i} does not evaluate")))?;
                let ctrl = polynomial_ctrl(bezier.ctrl())
                    .ok_or_else(|| refuse(format!("span {i} is a rational curve")))?;
                found.offer_ends(&ctrl, i);
                queue.push(Piece {
                    bound: curvature_bound(&ctrl),
                    span: i,
                    ctrl,
                });
            }
        }
    }
    for _ in 0..MOST {
        let Some(piece) = queue.peek() else { break };
        // Straight for any bundle there is: a bend of 10 km.
        if piece.bound <= (found.curvature * 1.002).max(1e-7).max(bound) {
            break;
        }
        let Some(piece) = queue.pop() else { break };
        let (left, right) = halves(&piece.ctrl);
        for ctrl in [left, right] {
            found.offer_ends(&ctrl, piece.span);
            queue.push(Piece {
                bound: curvature_bound(&ctrl).min(piece.bound),
                span: piece.span,
                ctrl,
            });
        }
    }
    let bound = queue.peek().map_or(bound, |p| p.bound.max(bound));
    Ok(BendCertificate {
        certified_radius: if bound > 0.0 {
            round_down(1.0 / bound).max(0.0)
        } else {
            f64::INFINITY
        },
        attained_radius: 1.0 / found.curvature,
        at: found.at,
        span: found.span,
    })
}

/// The tightest bend met so far.
struct Worst {
    curvature: f64,
    at: Vec3,
    span: usize,
}

impl Worst {
    fn offer(&mut self, curvature: f64, at: Vec3, span: usize) {
        if curvature > self.curvature {
            *self = Worst {
                curvature,
                at,
                span,
            };
        }
    }

    /// The curvature at both ends of a piece, from the three control points nearest each.
    fn offer_ends(&mut self, ctrl: &[IvlPoint], span: usize) {
        let n = ctrl.len() as f64 - 1.0;
        let mid = |p: &IvlPoint| Vec3::from(p.map(Ivl::mid));
        let mut offer = |a: &IvlPoint, b: &IvlPoint, c: &IvlPoint| {
            let (a, b, c) = (mid(a), mid(b), mid(c));
            let (d, e) = (b - a, c - b * 2.0 + a);
            let speed = d.len();
            if speed > 1e-9 {
                let bend = d.cross(e).len() * (n - 1.0) / (n * speed * speed * speed);
                self.offer(bend, a, span);
            }
        };
        if let [a, b, c, ..] = ctrl {
            offer(a, b, c);
        }
        if let [.., c, b, a] = ctrl {
            offer(a, b, c);
        }
    }
}

/// A span's control points where all its weights are alike (a polynomial curve).
fn polynomial_ctrl(ctrl: &[HPoint]) -> Option<Vec<IvlPoint>> {
    let weight = ctrl.first()?.w;
    if !(weight.is_finite() && weight > 0.0) {
        return None;
    }
    ctrl.iter()
        .map(|q| {
            (q.w == weight).then(|| {
                [q.x, q.y, q.z].map(|c| {
                    if weight == 1.0 {
                        Ivl::from(c)
                    } else {
                        Ivl::from(c) / Ivl::from(weight)
                    }
                })
            })
        })
        .collect()
}

/// Both halves of a Bézier piece.
fn halves(ctrl: &[IvlPoint]) -> (Vec<IvlPoint>, Vec<IvlPoint>) {
    let mut left = Vec::with_capacity(ctrl.len());
    let mut right = Vec::with_capacity(ctrl.len());
    let mut points = ctrl.to_vec();
    while let (Some(first), Some(last)) = (points.first(), points.last()) {
        left.push(*first);
        right.push(*last);
        points = pairs(&points, |a, b| (a + b).mul_f64(0.5));
    }
    right.reverse();
    (left, right)
}

/// `f` of every point's coordinates and the next one's.
fn pairs(points: &[IvlPoint], f: impl Fn(Ivl, Ivl) -> Ivl) -> Vec<IvlPoint> {
    points
        .windows(2)
        .filter_map(|w| {
            let [[ax, ay, az], [bx, by, bz]] = w else {
                return None;
            };
            Some([f(*ax, *bx), f(*ay, *by), f(*az, *bz)])
        })
        .collect()
}

/// Curvature that no point of a Bézier piece exceeds: infinite where its speed may reach 0.
fn curvature_bound(ctrl: &[IvlPoint]) -> f64 {
    let n = ctrl.len().saturating_sub(1);
    if n < 2 {
        return 0.0;
    }
    let first = pairs(ctrl, |a, b| (b - a).mul_f64(n as f64));
    let second = pairs(&first, |a, b| (b - a).mul_f64((n - 1) as f64));
    let turn = product_ctrl(&first, &second, |[ax, ay, az], [bx, by, bz]| {
        [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
    });
    let speed = product_ctrl(&first, &first, |[ax, ay, az], [bx, by, bz]| {
        [ax * bx + ay * by + az * bz, Ivl::from(0.0), Ivl::from(0.0)]
    });
    let least = speed
        .iter()
        .map(|[s, _, _]| s.lo)
        .fold(f64::INFINITY, f64::min);
    if least.is_nan() || least <= 1e-18 {
        return f64::INFINITY;
    }
    let most = turn
        .iter()
        .map(|[x, y, z]| (x.square() + y.square() + z.square()).sqrt().hi)
        .fold(0.0, f64::max);
    let cube = Ivl::from(least) * Ivl::from(least).sqrt();
    let bound = round_up(most / cube.lo);
    if bound.is_nan() { f64::INFINITY } else { bound }
}

/// The control points of the product, under a bilinear `times`, of two Bézier curves.
fn product_ctrl(
    a: &[IvlPoint],
    b: &[IvlPoint],
    times: impl Fn(IvlPoint, IvlPoint) -> IvlPoint,
) -> Vec<IvlPoint> {
    let (m, n) = (a.len().saturating_sub(1), b.len().saturating_sub(1));
    let mut out = vec![[Ivl::from(0.0); 3]; m + n + 1];
    for (i, p) in a.iter().enumerate() {
        for (j, q) in b.iter().enumerate() {
            let weight = choose(m, i) * choose(n, j);
            if let Some([x, y, z]) = out.get_mut(i + j) {
                let [u, v, w] = times(*p, *q).map(|c| c.mul_f64(weight));
                (*x, *y, *z) = (*x + u, *y + v, *z + w);
            }
        }
    }
    for (k, p) in out.iter_mut().enumerate() {
        *p = p.map(|c| c / Ivl::from(choose(m + n, k)));
    }
    out
}

/// A binomial coefficient, exact at the degrees a span has.
fn choose(n: usize, k: usize) -> f64 {
    (0..k.min(n - k)).fold(1.0, |c, i| c * (n - i) as f64 / (i + 1) as f64)
}

// --- rounding a polyline's corners ---------------------------------------------------------------

/// The turn at `corner` between the ways in and out, radians, and the unit axis it turns about.
fn corner_turn(from: Vec3, corner: Vec3, to: Vec3) -> Option<(f64, Vec3)> {
    let (u, v) = ((corner - from).normalized()?, (to - corner).normalized()?);
    let axis = u.cross(v);
    let angle = det::atan2(axis.len(), u.dot(v));
    Some((angle, axis.normalized().unwrap_or_else(|| u.any_perp())))
}

/// How much of each leg a corner's arc takes, for each unit of its radius.
fn corner_reach(from: Vec3, corner: Vec3, to: Vec3) -> f64 {
    match corner_turn(from, corner, to) {
        Some((angle, _)) if angle > CORNER_ANGLE => {
            det::tan(0.5 * angle.min(std::f64::consts::PI - 1e-3))
        }
        _ => 0.0,
    }
}

/// The greatest radius, up to `radius`, each inner corner of a polyline takes when neighbours
/// share the leg between them: one for each point but the first and the last, `radius` itself
/// where the polyline runs straight on.
#[must_use]
pub fn corner_radii(points: &[Vec3], radius: f64) -> Vec<f64> {
    radii_beside(points, &[], radius)
}

/// [`corner_radii`] where part of each leg, `kept` (0 for those past its end), has to stay
/// straight.
fn radii_beside(points: &[Vec3], kept: &[f64], radius: f64) -> Vec<f64> {
    let mut reach = vec![0.0];
    reach.extend(points.windows(3).map(|w| match w {
        [a, b, c] => corner_reach(*a, *b, *c),
        _ => 0.0,
    }));
    reach.push(0.0);
    let shares: Vec<f64> = points
        .windows(2)
        .zip(reach.windows(2))
        .zip(kept.iter().copied().chain(std::iter::repeat(0.0)))
        .map(|((p, t), kept)| match (p, t) {
            ([a, b], [ta, tb]) if ta + tb > 0.0 => (a.dist(*b) - kept).max(0.0) / (ta + tb),
            _ => f64::INFINITY,
        })
        .collect();
    shares
        .windows(2)
        .zip(reach.iter().skip(1))
        .map(|(w, t)| match w {
            [before, after] if *t > 0.0 => radius.min(*before).min(*after),
            _ => radius,
        })
        .collect()
}

/// The arc of `radius` rounding a corner, or `None` where it does not turn.
fn corner_arc(from: Vec3, corner: Vec3, to: Vec3, radius: f64) -> Option<PathSpan> {
    let (angle, axis) = corner_turn(from, corner, to)?;
    if angle <= CORNER_ANGLE || radius <= 1e-6 {
        return None;
    }
    let u = (corner - from).normalized()?;
    let a = corner - u * (radius * corner_reach(from, corner, to));
    Some(PathSpan::Arc {
        a,
        center: a + axis.cross(u) * radius,
        axis,
        angle,
    })
}

/// A polyline with its inner corners rounded by arcs of `radii`, one for each point but the first
/// and the last (what [`corner_radii`] gives fits). A corner of radius 0 stays one.
///
/// # Errors
///
/// Fewer than two points, a wrong number of radii, points that are not finite, or arcs that do
/// not fit their legs.
pub fn rounded_path(points: &[Vec3], radii: &[f64]) -> Result<Vec<PathSpan>, HarnessError> {
    let refuse = |reason: &str| HarnessError::new("round a route", reason);
    if points.len() < 2 || radii.len() + 2 != points.len() {
        return Err(refuse("it needs two points and a radius for every corner"));
    }
    if points.iter().any(|p| !p.is_finite()) || radii.iter().any(|r| r.is_nan() || *r < 0.0) {
        return Err(refuse("a point or radius is not usable"));
    }
    let mut out = Vec::new();
    let mut at = points.first().copied().unwrap_or_default();
    let lead = |at: &mut Vec3, to: Vec3, toward: Vec3, out: &mut Vec<PathSpan>| {
        let way = to - *at;
        if way.dot(toward) < -1e-6 * toward.len() {
            return Err(refuse(
                "the arcs of two corners do not fit the leg between them",
            ));
        }
        if way.len() > 1e-9 {
            out.push(PathSpan::Line { a: *at, b: to });
        }
        *at = to;
        Ok(())
    };
    for (w, radius) in points.windows(3).zip(radii) {
        let [a, b, c] = w else { continue };
        if let Some(arc) = corner_arc(*a, *b, *c, *radius) {
            lead(&mut at, arc.start(), *b - *a, &mut out)?;
            at = arc.end();
            out.push(arc);
        } else {
            lead(&mut at, *b, *b - *a, &mut out)?;
        }
    }
    let last = points.last().copied().unwrap_or_default();
    let before = points.iter().rev().nth(1).copied().unwrap_or(last);
    lead(&mut at, last, last - before, &mut out)?;
    Ok(out)
}

// --- obstacles -----------------------------------------------------------------------------------

/// What a route must keep clear of.
pub trait ObstacleField {
    /// How far `p` is from the nearest obstacle, 0 inside one; or any smaller number that changes
    /// by no more than `p` moves (the distance to a box round a part, say). Infinite where there
    /// is none.
    fn distance(&mut self, p: Vec3) -> f64;

    /// Whether every point of the segment `a`–`b` is at least `clear` from every obstacle, to
    /// within 0.025. A field that can tell exactly should.
    fn segment_clear(&mut self, a: Vec3, b: Vec3, clear: f64) -> bool {
        let length = a.dist(b);
        let mut s = 0.0;
        loop {
            let d = self.distance(a.lerp(b, if length > 0.0 { s / length } else { 0.0 }));
            if d.is_nan() || d < clear {
                return false;
            }
            if s >= length {
                return true;
            }
            s = (s + (d - clear).max(CHECK_STEP)).min(length);
        }
    }
}

/// Boxes in the way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoxObstacles {
    /// The boxes; empty ones are nowhere.
    pub boxes: Vec<Aabb3>,
}

/// Signed distance from `p` to box `b`: positive outside, negative penetration depth inside.
fn signed_box_distance(b: &Aabb3, p: Vec3) -> f64 {
    if b.is_empty() {
        return f64::INFINITY;
    }
    let out = b.distance_to(p);
    if out > 0.0 {
        return out;
    }
    let (lo, hi) = (p - b.min, b.max - p);
    -[lo.x, lo.y, lo.z, hi.x, hi.y, hi.z]
        .into_iter()
        .fold(f64::INFINITY, f64::min)
}

impl ObstacleField for BoxObstacles {
    fn distance(&mut self, p: Vec3) -> f64 {
        self.boxes
            .iter()
            .map(|b| signed_box_distance(b, p))
            .fold(f64::INFINITY, f64::min)
    }

    fn segment_clear(&mut self, a: Vec3, b: Vec3, clear: f64) -> bool {
        self.boxes
            .iter()
            .all(|solid| segment_box_distance(a, b, solid) >= clear)
    }
}

/// The obstacles, the zones to keep out of and the room to stay in, as one field.
struct World<'a, F: ObstacleField + ?Sized> {
    field: &'a mut F,
    keepouts: &'a [Aabb3],
    /// Where a bundle's surface and its clearance may be.
    room: Option<Aabb3>,
    /// Balls round ports and clips, where a route has to be near what holds it.
    exempt: Vec<(Vec3, f64)>,
}

impl<F: ObstacleField + ?Sized> World<'_, F> {
    fn in_room(&self, p: Vec3) -> f64 {
        self.room.map_or(f64::INFINITY, |room| {
            let (lo, hi) = (p - room.min, room.max - p);
            [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z]
                .into_iter()
                .fold(f64::INFINITY, f64::min)
                .max(0.0)
        })
    }

    fn distance(&mut self, p: Vec3) -> f64 {
        let zones = self
            .keepouts
            .iter()
            .map(|b| signed_box_distance(b, p))
            .fold(self.in_room(p), f64::min);
        let field = self.field.distance(p);
        if field.is_nan() {
            0.0
        } else {
            field.min(zones)
        }
    }

    /// Whether the whole segment keeps `need` clear, exempt or not.
    fn clear(&mut self, a: Vec3, b: Vec3, need: f64) -> bool {
        self.in_room(a) >= need
            && self.in_room(b) >= need
            && self
                .keepouts
                .iter()
                .all(|zone| segment_box_distance(a, b, zone) >= need)
            && self.field.segment_clear(a, b, need)
    }

    /// The least distance from what is in the way along a path given by length, outside the
    /// exempt balls; distances over `need` are stepped over unseen, so more than that is only
    /// said to be so much.
    fn least(&mut self, at: impl Fn(f64) -> Vec3, length: f64, need: f64, step: f64) -> f64 {
        let mut s: f64 = 0.0;
        let mut least = f64::INFINITY;
        loop {
            let p = at(s);
            let inside = self
                .exempt
                .iter()
                .map(|(c, r)| r - p.dist(*c))
                .fold(0.0, f64::max);
            let go = if inside > 0.0 {
                inside
            } else {
                let d = self.distance(p);
                least = least.min(d);
                d - need
            };
            if s >= length {
                return least;
            }
            s = (s + go.max(step)).min(length);
        }
    }

    /// The least distance along a leg, to `step`; more than `need` only says it is so much.
    fn leg(&mut self, a: Vec3, b: Vec3, need: f64, step: f64) -> f64 {
        if self.clear(a, b, need) {
            return need;
        }
        let length = a.dist(b);
        let whole = length.max(f64::MIN_POSITIVE);
        self.least(|s| a.lerp(b, s / whole), length, need, step)
    }

    fn arc(&mut self, arc: &PathSpan, need: f64, step: f64) -> f64 {
        let PathSpan::Arc {
            a,
            center,
            axis,
            angle,
        } = *arc
        else {
            return f64::INFINITY;
        };
        let radius = a.dist(center);
        let at = |s: f64| rotate_about(a, center, axis, s / radius);
        self.least(at, radius * angle, need, step)
    }
}

// --- easing routes -------------------------------------------------------------------------------

/// The place `by` on from `from` along `way`.
#[must_use]
pub fn on_along(from: Vec3, way: Vec3, by: f64) -> Vec3 {
    from + way * by
}

/// How an anchor may move while routes are eased.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    /// Not at all: a port, a clip, a place someone chose.
    Fixed,
    /// Only on from where it is in this direction: the end of a connector's straight stub, or of
    /// the straight through a clip.
    Along(Vec3),
    /// Any way. Such an anchor of one route may also be left out.
    Free,
}

/// A route to ease.
#[derive(Clone, Debug, PartialEq)]
pub struct EasedRoute {
    /// Its anchors in order, as places in [`RelaxRequest::anchors`]. Routes that share one meet
    /// there, and stay met.
    pub anchors: Vec<usize>,
    /// The bundle's outer radius.
    pub radius: f64,
    /// The bend radius it should keep.
    pub bend_radius: f64,
}

/// What [`relax_routes`] works on.
#[derive(Clone, Debug, PartialEq)]
pub struct RelaxRequest<'a> {
    /// Every anchor's place.
    pub anchors: &'a [Vec3],
    /// How each may move.
    pub holds: &'a [Hold],
    /// The routes over them.
    pub routes: &'a [EasedRoute],
    /// The gap to keep between a bundle's surface and what is in the way.
    pub clearance: f64,
    /// Zones to keep out of as well as the obstacles.
    pub keepouts: &'a [Aabb3],
    /// The room bundles and their clearance stay in.
    pub room: Option<Aabb3>,
    /// Balls (centre and radius) in which nearness is not counted: round ports and clips, where a
    /// bundle has to touch what holds it.
    pub exempt: &'a [(Vec3, f64)],
    /// The farthest an anchor may go from where it was.
    pub max_shift: f64,
    /// The most rounds over all anchors (up to 200).
    pub rounds: usize,
}

/// How well a route keeps its limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteFit {
    /// Its least bend radius with its corners rounded; infinite where it has none.
    pub least_radius: f64,
    /// How many corners bend tighter than asked.
    pub tight_corners: usize,
    /// How near its surface comes to what is in the way, outside the exempt balls, to within
    /// 0.025. Anything over the clearance asked for is given as that clearance.
    pub clearance: f64,
}

/// An eased route.
#[derive(Clone, Debug, PartialEq)]
pub struct RelaxedRoute {
    /// The anchors it still has.
    pub anchors: Vec<usize>,
    /// The radius of the arc at each of them but the first and the last.
    pub radii: Vec<f64>,
    /// The route with its corners rounded.
    pub spans: Vec<PathSpan>,
    /// How it was.
    pub before: RouteFit,
    /// How it is.
    pub after: RouteFit,
}

/// The routes after easing.
#[derive(Clone, Debug, PartialEq)]
pub struct Relaxed {
    /// Every anchor's place, moved or not. One no route has any more is where it was.
    pub anchors: Vec<Vec3>,
    /// The routes, as they were given.
    pub routes: Vec<RelaxedRoute>,
}

/// How much is wrong with a stretch of a route, then what it costs: one is better with less
/// wrong, or as much wrong at less cost.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Trouble {
    wrong: f64,
    cost: f64,
}

impl Trouble {
    fn better(self, than: Trouble, tidy: bool) -> bool {
        self.wrong < than.wrong - 1e-6
            || (tidy && self.wrong <= than.wrong + 1e-9 && self.cost < than.cost - 1e-3)
    }
}

/// What ways cost besides their length, for a route that is being found.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteSettings {
    /// The search grid's step, or `None` for one that suits the distance (8…18).
    pub step: Option<f64>,
    /// The length a square turn is worth.
    pub turn_cost: f64,
    /// How much dearer each length is away from a surface, for routes that hug walls; 0 for none.
    pub wall_weight: f64,
    /// How far from a surface still counts as beside it.
    pub wall_band: f64,
    /// A line routes are drawn to, such as another bundle to run beside; empty for none.
    pub trunk: Vec<Vec3>,
    /// How much dearer each length is away from it.
    pub trunk_weight: f64,
    /// How far from it still counts as beside it.
    pub trunk_band: f64,
    /// The most grid places looked at for each leg.
    pub max_expansions: usize,
}

impl Default for RouteSettings {
    fn default() -> Self {
        RouteSettings {
            step: None,
            turn_cost: 16.0,
            wall_weight: 0.45,
            wall_band: 22.0,
            trunk: Vec::new(),
            trunk_weight: 0.35,
            trunk_band: 24.0,
            max_expansions: 40_000,
        }
    }
}

impl RouteSettings {
    /// Lengths alone: what easing given routes counts.
    fn plain() -> RouteSettings {
        RouteSettings {
            wall_weight: 0.0,
            trunk_weight: 0.0,
            ..RouteSettings::default()
        }
    }

    /// What a unit of length costs at `p`, `wall` from what is in the way.
    fn dearness(&self, p: Vec3, wall: f64) -> f64 {
        let mut cost = 1.0;
        if self.wall_weight > 0.0 {
            cost += self.wall_weight * ((wall - self.wall_band) / 60.0).clamp(0.0, 1.8);
        }
        if self.trunk_weight > 0.0
            && let Some(first) = self.trunk.first()
        {
            let away = self
                .trunk
                .windows(2)
                .map(|w| match w {
                    [a, b] => p.dist_to_segment(*a, *b),
                    _ => f64::INFINITY,
                })
                .fold(p.dist(*first), f64::min);
            cost += self.trunk_weight * ((away - self.trunk_band) / 25.0).clamp(0.0, 1.5);
        }
        cost
    }

    fn uniform(&self) -> bool {
        self.wall_weight <= 0.0 && (self.trunk_weight <= 0.0 || self.trunk.is_empty())
    }
}

struct Limits {
    /// The distance its centreline keeps.
    need: f64,
    bend_radius: f64,
}

/// An anchor's place on a route, and how much of the leg to the next has to stay straight.
type Stop = (Vec3, f64);

struct Net<'a, F: ObstacleField + ?Sized> {
    world: World<'a, F>,
    settings: &'a RouteSettings,
    anchors: Vec<Vec3>,
    origins: Vec<Vec3>,
    holds: Vec<Hold>,
    /// For the end of a straight, the anchor it comes from and how much of it has to stay so.
    straights: Vec<Option<(usize, f64)>>,
    routes: Vec<(Vec<usize>, Limits)>,
    max_shift: f64,
    /// Whether to shorten what has nothing wrong.
    tidy: bool,
    /// Whether an anchor may be left out for a dearer way with less wrong. Moves come first: a
    /// way drawn to walls or a trunk would lose that to its first tight corner otherwise.
    may_cost: bool,
}

impl<F: ObstacleField + ?Sized> Net<'_, F> {
    /// The radii the corners of a polyline can have: no more than its legs allow, and with arcs
    /// that come no nearer what is in the way than the legs do.
    fn fitted_radii(
        &mut self,
        stops: &[Stop],
        legs: &[f64],
        limits: &Limits,
        step: f64,
    ) -> Vec<f64> {
        let (points, kept): (Vec<Vec3>, Vec<f64>) = stops.iter().copied().unzip();
        radii_beside(&points, &kept, limits.bend_radius)
            .into_iter()
            .zip(points.windows(3))
            .zip(legs.windows(2))
            .map(|((mut radius, w), legs)| {
                let ([a, b, c], [before, after]) = (w, legs) else {
                    return radius;
                };
                let allowed = limits.need.min(*before).min(*after) - 1e-6;
                let reach = corner_reach(*a, *b, *c);
                if reach == 0.0 || self.world.distance(*b) - radius * reach >= limits.need {
                    return radius;
                }
                for _ in 0..12 {
                    let clear = corner_arc(*a, *b, *c, radius)
                        .is_none_or(|arc| self.world.arc(&arc, limits.need, step) >= allowed);
                    if clear {
                        return radius;
                    }
                    radius *= 0.75;
                }
                0.0
            })
            .collect()
    }

    /// The stops of a run of anchors, `anchor` at `place` instead or left out.
    fn stops(&self, run: &[usize], anchor: usize, place: Option<Vec3>) -> Vec<Stop> {
        let left: Vec<usize> = run
            .iter()
            .copied()
            .filter(|a| *a != anchor || place.is_some())
            .collect();
        let straight = |from: usize, to: usize| {
            self.straights
                .get(to)
                .copied()
                .flatten()
                .filter(|(at, _)| *at == from)
                .map(|(_, kept)| kept)
        };
        let next = left.iter().copied().skip(1).map(Some).chain([None]);
        left.iter()
            .copied()
            .zip(next)
            .filter_map(|(a, next)| {
                let at = if a == anchor {
                    place
                } else {
                    self.anchors.get(a).copied()
                };
                let kept = next
                    .and_then(|b| straight(a, b).or_else(|| straight(b, a)))
                    .unwrap_or(0.0);
                Some((at?, kept))
            })
            .collect()
    }

    fn trouble(&mut self, stops: &[Stop], limits: &Limits) -> Trouble {
        let points: Vec<Vec3> = stops.iter().map(|(p, _)| *p).collect();
        let need = limits.need;
        let mut wrong = 0.0;
        let mut cost = 0.0;
        let mut legs = Vec::with_capacity(points.len());
        for w in points.windows(2) {
            let [a, b] = w else { continue };
            let near = self.world.leg(*a, *b, need, SHAPE_STEP);
            wrong += 10.0 * (need - near).max(0.0) / need;
            cost += self.leg_cost(*a, *b);
            legs.push(near);
        }
        let radii = self.fitted_radii(stops, &legs, limits, SHAPE_STEP);
        for (w, radius) in points.windows(3).zip(radii) {
            let [a, b, c] = w else { continue };
            // A corner with no way in or out is as bad as a fold.
            let Some((angle, _)) = corner_turn(*a, *b, *c) else {
                wrong += 1.0;
                continue;
            };
            if angle > CORNER_ANGLE {
                wrong += 1.0 - radius / limits.bend_radius;
            }
            cost += self.settings.turn_cost * (1.0 - det::cos(angle));
        }
        Trouble { wrong, cost }
    }

    fn leg_cost(&mut self, a: Vec3, b: Vec3) -> f64 {
        let length = a.dist(b);
        if self.settings.uniform() {
            return length;
        }
        let parts = (length / 10.0).ceil().clamp(1.0, 256.0);
        let own: f64 = (0..parts as usize)
            .map(|i| {
                let p = a.lerp(b, (i as f64 + 0.5) / parts);
                let wall = self.world.distance(p);
                self.settings.dearness(p, wall)
            })
            .sum();
        own * length / parts
    }

    /// The trouble in every route's stretch near an anchor, the anchor at `place` or left out: all
    /// of it, and how much is wrong with each route that passes there.
    fn near(&mut self, anchor: usize, place: Option<Vec3>) -> (Trouble, Vec<f64>) {
        // A corner's radius hangs on the turns at both ends of its legs.
        const AROUND: usize = 3;
        let routes = std::mem::take(&mut self.routes);
        let mut all = Trouble {
            wrong: 0.0,
            cost: 0.0,
        };
        let mut each = Vec::new();
        for (path, limits) in &routes {
            let before = all.wrong;
            for (i, _) in path.iter().enumerate().filter(|(_, a)| **a == anchor) {
                let from = i.saturating_sub(AROUND);
                let run = path.get(from..path.len().min(i + AROUND + 1));
                let stops = self.stops(run.unwrap_or_default(), anchor, place);
                let here = self.trouble(&stops, limits);
                all.wrong += here.wrong;
                all.cost += here.cost;
            }
            each.push(all.wrong - before);
        }
        self.routes = routes;
        (all, each)
    }

    /// The anchors a route has one on each side of, for each time a route passes `anchor`.
    fn neighbours(&self, anchor: usize) -> Vec<(Vec3, Vec3)> {
        self.routes
            .iter()
            .flat_map(|(path, _)| path.windows(3))
            .filter_map(|w| match w {
                [a, b, c] if *b == anchor => Some((*self.anchors.get(*a)?, *self.anchors.get(*c)?)),
                _ => None,
            })
            .collect()
    }

    /// Moves anchors, or leaves them out, while that leaves less wrong. Every change taken is an
    /// improvement, so the routes never end worse than they were.
    fn ease(&mut self, rounds: usize, reach: f64) {
        let mut step = reach;
        for _ in 0..rounds {
            let mut changed = false;
            for i in 0..self.anchors.len() {
                changed |= self.ease_anchor(i, step);
            }
            if !changed {
                step *= 0.5;
                if step < 0.2 {
                    return;
                }
            }
        }
    }

    fn ease_anchor(&mut self, i: usize, step: f64) -> bool {
        let (Some(at), Some(origin), Some(hold)) = (
            self.anchors.get(i).copied(),
            self.origins.get(i).copied(),
            self.holds.get(i).copied(),
        ) else {
            return false;
        };
        let uses = self
            .routes
            .iter()
            .flat_map(|(path, _)| path)
            .filter(|a| **a == i)
            .count();
        if uses == 0 || hold == Hold::Fixed {
            return false;
        }
        let (now, each_now) = self.near(i, Some(at));
        // What helps one route is not to put another over a limit it keeps.
        let spoils = |each: &[f64]| {
            each_now
                .iter()
                .zip(each)
                .any(|(was, is)| *was <= 1e-6 && *is > 1e-6)
        };
        if !self.tidy && now.wrong <= 1e-6 {
            return false;
        }
        let beside = self.neighbours(i);
        if hold == Hold::Free && uses == 1 && beside.len() == 1 {
            let (without, _) = self.near(i, None);
            let helps_or_clear = without.wrong <= 1e-6 || without.wrong < now.wrong - 1e-6;
            let fair = self.may_cost || without.cost <= now.cost;
            if helps_or_clear && fair && without.better(now, true) {
                for (path, _) in &mut self.routes {
                    path.retain(|a| *a != i);
                }
                if let Some(p) = self.anchors.get_mut(i) {
                    *p = origin;
                }
                return true;
            }
        }
        let mut ways: Vec<Vec3> = Vec::new();
        if let Hold::Along(way) = hold {
            ways.extend(way.normalized());
        } else {
            ways.extend([Vec3::X, Vec3::Y, Vec3::Z]);
            // Across the corner: in towards the chord past it, or out from it.
            for (a, b) in &beside {
                ways.extend((a.lerp(*b, 0.5) - at).normalized());
                ways.extend((*a - at).normalized());
                ways.extend((*b - at).normalized());
            }
        }
        let ways = ways.iter().flat_map(|w| [*w, *w * -1.0]);
        let mut best: Option<(Trouble, Vec3)> = None;
        for way in ways {
            let place = at + way * step;
            let from = place - origin;
            let back = matches!(hold, Hold::Along(on) if from.dot(on) < -1e-9);
            if back || from.len() > self.max_shift {
                continue;
            }
            let (there, each) = self.near(i, Some(place));
            if spoils(&each) {
                continue;
            }
            if there.better(best.map_or(now, |(t, _)| t), self.tidy) {
                best = Some((there, place));
            }
        }
        let Some((_, place)) = best else { return false };
        if let Some(p) = self.anchors.get_mut(i) {
            *p = place;
        }
        true
    }

    /// Route `r` with its corners rounded, and how it keeps its limits.
    fn laid(&mut self, r: usize) -> Result<(Vec<f64>, Vec<PathSpan>, RouteFit), HarnessError> {
        let routes = std::mem::take(&mut self.routes);
        let laid = routes
            .get(r)
            .ok_or_else(|| HarnessError::new("round a route", "there is no such route"))
            .and_then(|(path, limits)| self.lay(path, limits));
        self.routes = routes;
        laid
    }

    fn lay(
        &mut self,
        path: &[usize],
        limits: &Limits,
    ) -> Result<(Vec<f64>, Vec<PathSpan>, RouteFit), HarnessError> {
        let stops = self.stops(path, usize::MAX, None);
        let points: Vec<Vec3> = stops.iter().map(|(p, _)| *p).collect();
        let mut legs = Vec::with_capacity(points.len());
        for w in points.windows(2) {
            if let [a, b] = w {
                legs.push(self.world.leg(*a, *b, limits.need, CHECK_STEP));
            }
        }
        let radii = self.fitted_radii(&stops, &legs, limits, CHECK_STEP);
        let spans = rounded_path(&points, &radii)?;
        let turning: Vec<f64> = points
            .windows(3)
            .zip(&radii)
            .filter_map(|(w, r)| match w {
                [a, b, c] => (corner_reach(*a, *b, *c) > 0.0).then_some(*r),
                _ => None,
            })
            .collect();
        let fit = RouteFit {
            least_radius: turning.iter().copied().fold(f64::INFINITY, f64::min),
            tight_corners: turning
                .iter()
                .filter(|r| **r < limits.bend_radius * (1.0 - 1e-6))
                .count(),
            // What the arcs come nearer than the legs is a millionth.
            clearance: legs.iter().copied().fold(limits.need, f64::min),
        };
        Ok((radii, spans, fit))
    }
}

fn usable_length(v: f64) -> bool {
    v.is_finite() && (0.0..1e9).contains(&v)
}

/// Eases routes that bend too tightly or come too near something: their free anchors are moved a
/// little, or left out, and their stubs lengthened, while that leaves less wrong. A route with
/// nothing wrong stays as it is, and none ends worse than it was; whether one is right now is in
/// its [`RelaxedRoute::after`].
///
/// # Errors
///
/// Anchors, limits or routes that are not usable.
pub fn relax_routes<F: ObstacleField + ?Sized>(
    request: &RelaxRequest<'_>,
    field: &mut F,
) -> Result<Relaxed, HarnessError> {
    let refuse = |reason: &str| HarnessError::new("ease routes", reason);
    if request.anchors.len() != request.holds.len() {
        return Err(refuse("there is not one hold for every anchor"));
    }
    if request.anchors.iter().any(|p| !p.is_finite())
        || request
            .exempt
            .iter()
            .any(|(c, r)| !c.is_finite() || !usable_length(*r))
        || !(usable_length(request.clearance) && usable_length(request.max_shift))
    {
        return Err(refuse("an anchor or a limit is not usable"));
    }
    let mut routes = Vec::with_capacity(request.routes.len());
    for route in request.routes {
        let bend = route.bend_radius;
        let need = route.radius + request.clearance;
        if !(usable_length(bend) && bend > 0.0 && usable_length(need) && need > 0.0) {
            return Err(refuse("a route's radius or bend radius is not usable"));
        }
        if route.anchors.len() < 2 || route.anchors.iter().any(|a| *a >= request.anchors.len()) {
            return Err(refuse("a route does not run between anchors there are"));
        }
        routes.push((
            route.anchors.clone(),
            Limits {
                need,
                bend_radius: bend,
            },
        ));
    }
    let settings = RouteSettings::plain();
    let mut net = Net {
        world: World {
            field,
            keepouts: request.keepouts,
            room: request.room,
            exempt: request.exempt.to_vec(),
        },
        settings: &settings,
        anchors: request.anchors.to_vec(),
        origins: request.anchors.to_vec(),
        holds: request.holds.to_vec(),
        straights: vec![None; request.anchors.len()],
        routes,
        max_shift: request.max_shift,
        tidy: false,
        may_cost: true,
    };
    let count = request.routes.len();
    let before: Vec<RouteFit> = (0..count)
        .map(|r| net.laid(r).map(|(_, _, fit)| fit))
        .collect::<Result<_, _>>()?;
    net.ease(request.rounds.min(200), 0.5 * request.max_shift);
    let mut out = Vec::with_capacity(count);
    for (r, (before, route)) in before.into_iter().zip(request.routes).enumerate() {
        let (radii, spans, mut after) = net.laid(r)?;
        // The least distances are the centreline's: the surface is the bundle's radius nearer.
        let mut before = before;
        before.clearance -= route.radius;
        after.clearance -= route.radius;
        out.push(RelaxedRoute {
            anchors: net
                .routes
                .get(r)
                .map_or(Vec::new(), |(path, _)| path.clone()),
            radii,
            spans,
            before,
            after,
        });
    }
    Ok(Relaxed {
        anchors: net.anchors,
        routes: out,
    })
}

/// The way a lug lying on a pad with this `normal` should point so its wire leaves towards
/// `toward` (directions to what the wire goes to, added up): the part of that in the pad's plane.
/// `None` where that has no direction, so any way is as good.
#[must_use]
pub fn clocked_exit(normal: Vec3, toward: &[Vec3]) -> Option<Vec3> {
    let normal = normal.normalized()?;
    let sum = toward
        .iter()
        .filter_map(|v| v.normalized())
        .fold(Vec3::ZERO, |sum, v| sum + v);
    let flat = sum - normal * sum.dot(normal);
    (flat.len() > 1e-6).then(|| flat.normalized())?
}

// --- finding a route -----------------------------------------------------------------------------

/// Where a route starts or ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteEnd {
    /// The place.
    pub point: Vec3,
    /// The direction the bundle leaves it by, away from the connector; `None` for any.
    pub exit: Option<Vec3>,
    /// The least length it runs straight that way.
    pub stub: f64,
}

/// A clip a route passes through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipPass {
    /// The middle of the clip.
    pub point: Vec3,
    /// The direction through it, either way round; `None` for any.
    pub axis: Option<Vec3>,
    /// How far each side of its middle the bundle runs straight.
    pub reach: f64,
}

/// What [`auto_route`] looks for.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteRequest<'a> {
    /// Where the bundle starts.
    pub start: RouteEnd,
    /// Where it ends.
    pub end: RouteEnd,
    /// The clips it passes, in order.
    pub clips: &'a [ClipPass],
    /// Its outer radius.
    pub radius: f64,
    /// The gap to keep between its surface and what is in the way.
    pub clearance: f64,
    /// The bend radius to keep where that can be done.
    pub bend_radius: f64,
    /// The room the bundle and its clearance stay in.
    pub room: Aabb3,
    /// Zones to keep out of as well as the obstacles.
    pub keepouts: &'a [Aabb3],
    /// What ways cost.
    pub settings: &'a RouteSettings,
}

/// What an anchor of a found route is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteRole {
    /// The route's start.
    Start,
    /// The route's end.
    End,
    /// The end of the straight out of a port, or of the straight through a clip.
    Straight,
    /// The clip of this number.
    Clip(usize),
    /// A place found for the route to go by.
    Way,
}

/// An anchor of a found route.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteAnchor {
    /// Its place.
    pub point: Vec3,
    /// What it is.
    pub role: RouteRole,
    /// The radius the route bends by there, or `None` where it does not turn or ends.
    pub bend_radius: Option<f64>,
}

/// A route found.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundRoute {
    /// Its anchors in order.
    pub anchors: Vec<RouteAnchor>,
    /// The route with its corners rounded.
    pub spans: Vec<PathSpan>,
    /// The length of that.
    pub length: f64,
    /// How it keeps its limits. It always keeps its clearance; a bend may be tighter than asked
    /// where there is no room for more.
    pub fit: RouteFit,
    /// The part of it within the wall band of something, 0…1.
    pub beside_walls: f64,
    /// The grid step it was found on.
    pub step: f64,
    /// How many grid places were looked at.
    pub expansions: usize,
}

/// A clear way for a bundle from one end to the other, through its clips.
///
/// Each stretch between the straights at ports and clips is searched for on a grid (A*, with
/// lengths dearer away from walls and turns costed) and then drawn out: anchors are left out and
/// moved while the route, its corners rounded, keeps clear and gets better, the bend radius
/// before the length. The rounded route returned is checked whole to keep the clearance to
/// within 0.025, but for the balls the straights at ports and clips fill, where a bundle has to
/// touch what holds it.
///
/// # Errors
///
/// A request that is not usable, a port's straight that never gets clear, or no way within the
/// room and the places the settings allow to be looked at.
pub fn auto_route<F: ObstacleField + ?Sized>(
    request: &RouteRequest<'_>,
    field: &mut F,
) -> Result<FoundRoute, HarnessError> {
    let refuse = |reason: String| HarnessError::new("find a route", reason);
    check_request(request)?;
    let need = request.radius + request.clearance;
    let mut world = World {
        field,
        keepouts: request.keepouts,
        room: Some(request.room),
        exempt: Vec::new(),
    };
    let (points, holds, roles) = gates(request, &mut world, need)?;

    // The straights at ports and clips are held; the stretches between them are searched.
    let whole = request.start.point.dist(request.end.point);
    let step = request
        .settings
        .step
        .unwrap_or_else(|| (whole / 28.0).clamp(8.0, 18.0));
    let size = request.room.size();
    if size.x.max(size.y).max(size.z) / step > 1e6 {
        return Err(refuse("the room is too large for the grid's step".into()));
    }
    let mut anchors: Vec<Vec3> = Vec::new();
    let mut net_holds: Vec<Hold> = Vec::new();
    let mut net_roles: Vec<RouteRole> = Vec::new();
    let mut expansions = 0;
    let mut used = step;
    for (i, ((point, hold), role)) in points.iter().zip(&holds).zip(&roles).enumerate() {
        let before = i.checked_sub(1).and_then(|j| {
            Some((
                *points.get(j)?,
                *roles.get(j)?,
                i.checked_sub(2).and_then(|k| points.get(k)),
            ))
        });
        if let Some((from, was, behind)) = before
            && !same_straight(was, *role, request)
        {
            let heading = behind.and_then(|b| (from - *b).normalized());
            let mut way = None;
            for grid in [step, 0.5 * step] {
                used = grid;
                let search = Search {
                    from,
                    heading,
                    to: *point,
                    need,
                    step: grid,
                    settings: request.settings,
                };
                let (found, looked) = search.run(&mut world);
                expansions += looked;
                way = found;
                if way.is_some() {
                    break;
                }
            }
            let way = way.ok_or_else(|| {
                refuse(format!(
                    "no way clear by {need} was found from ({:.1}, {:.1}, {:.1}) to ({:.1}, {:.1}, {:.1}) after {expansions} grid places",
                    from.x, from.y, from.z, point.x, point.y, point.z
                ))
            })?;
            for p in way {
                anchors.push(p);
                net_holds.push(Hold::Free);
                net_roles.push(RouteRole::Way);
            }
        }
        anchors.push(*point);
        net_holds.push(*hold);
        net_roles.push(*role);
    }

    // What was asked for of the straights at ports and clips stays straight.
    let straights = straights(&net_roles, request);
    let path: Vec<usize> = (0..anchors.len()).collect();
    let mut net = Net {
        world,
        settings: request.settings,
        origins: anchors.clone(),
        anchors,
        holds: net_holds,
        straights,
        routes: vec![(
            path,
            Limits {
                need,
                bend_radius: request.bend_radius,
            },
        )],
        max_shift: f64::INFINITY,
        tidy: true,
        may_cost: false,
    };
    let reach = (0.5 * request.bend_radius).max(step);
    net.ease(80, reach);
    let (mut radii, mut spans, mut fit) = net.laid(0)?;
    if fit.tight_corners > 0 {
        net.may_cost = true;
        net.ease(80, reach);
        (radii, spans, fit) = net.laid(0)?;
    }
    if fit.clearance < need - 0.5 * CHECK_STEP {
        return Err(refuse(format!(
            "the way found comes within {:.2} of something, not the {need} asked for",
            fit.clearance
        )));
    }
    fit.clearance -= request.radius;
    let path = net.routes.first().map_or(Vec::new(), |(p, _)| p.clone());
    let route: Vec<RouteAnchor> = path
        .iter()
        .enumerate()
        .filter_map(|(k, i)| {
            let point = *net.anchors.get(*i)?;
            let beside = |j: usize| path.get(j).and_then(|a| net.anchors.get(*a)).copied();
            let turns = k
                .checked_sub(1)
                .and_then(beside)
                .zip(beside(k + 1))
                .is_some_and(|(a, c)| corner_reach(a, point, c) > 0.0);
            Some(RouteAnchor {
                point,
                role: *net_roles.get(*i)?,
                bend_radius: turns.then(|| radii.get(k - 1).copied()).flatten(),
            })
        })
        .collect();
    let length = spans
        .iter()
        .try_fold(0.0, |sum, s| Some(sum + s.length()?))
        .ok_or_else(|| refuse("the route has no length".into()))?;
    let beside_walls = beside_walls(&mut net.world, &spans, length, request.settings.wall_band);
    Ok(FoundRoute {
        anchors: route,
        spans,
        length,
        fit,
        beside_walls,
        step: used,
        expansions,
    })
}

fn check_request(request: &RouteRequest<'_>) -> Result<(), HarnessError> {
    let refuse = |reason: &str| Err(HarnessError::new("find a route", reason));
    let settings = request.settings;
    let lengths = [
        request.radius,
        request.clearance,
        request.start.stub,
        request.end.stub,
        settings.turn_cost,
        settings.wall_weight,
        settings.wall_band,
        settings.trunk_weight,
        settings.trunk_band,
    ];
    if lengths.iter().any(|l| !usable_length(*l))
        || request.radius <= 0.0
        || !(usable_length(request.bend_radius) && request.bend_radius > 0.0)
    {
        return refuse("a length is negative or not finite");
    }
    if settings
        .step
        .is_some_and(|s| !(usable_length(s) && s >= 0.1))
    {
        return refuse("the grid's step is not usable");
    }
    let directions = [request.start.exit, request.end.exit];
    let places = [request.start.point, request.end.point];
    if places.iter().any(|p| !p.is_finite())
        || settings.trunk.iter().any(|p| !p.is_finite())
        || directions
            .iter()
            .flatten()
            .any(|d| !d.is_finite() || d.normalized().is_none())
        || request.clips.iter().any(|c| {
            !c.point.is_finite()
                || !usable_length(c.reach)
                || c.axis
                    .is_some_and(|d| !d.is_finite() || d.normalized().is_none())
        })
    {
        return refuse("a place or a direction is not usable");
    }
    if request.start.point.dist(request.end.point) < 1e-6 && request.clips.is_empty() {
        return refuse("it starts and ends at one place");
    }
    let room = request.room;
    if room.is_empty() || !(room.min.is_finite() && room.max.is_finite()) {
        return refuse("the room is empty or endless");
    }
    Ok(())
}

/// Whether two gates in a row are the ends of one held straight, with nothing to search between.
fn same_straight(was: RouteRole, is: RouteRole, request: &RouteRequest<'_>) -> bool {
    let guided = |clip: usize| request.clips.get(clip).is_some_and(|c| c.axis.is_some());
    match (was, is) {
        // A port with no exit has no straight of its own: the one beside it is a clip's.
        (RouteRole::Start, RouteRole::Straight) => request.start.exit.is_some(),
        (RouteRole::Straight, RouteRole::End) => request.end.exit.is_some(),
        (RouteRole::Straight, RouteRole::Clip(c)) | (RouteRole::Clip(c), RouteRole::Straight) => {
            guided(c)
        }
        _ => false,
    }
}

/// For each anchor that ends a straight, the port or clip that starts it and the length asked for.
fn straights(roles: &[RouteRole], request: &RouteRequest<'_>) -> Vec<Option<(usize, f64)>> {
    let asked = |role: Option<&RouteRole>| match role? {
        RouteRole::Start => request.start.exit.map(|_| request.start.stub),
        RouteRole::End => request.end.exit.map(|_| request.end.stub),
        RouteRole::Clip(i) => request
            .clips
            .get(*i)
            .filter(|c| c.axis.is_some())
            .map(|c| c.reach),
        RouteRole::Straight | RouteRole::Way => None,
    };
    roles
        .iter()
        .enumerate()
        .map(|(i, role)| {
            if *role != RouteRole::Straight {
                return None;
            }
            // Straights come in the order start, clip, clip, …, end, so one stands before a clip
            // or the end, or after a clip or the start.
            let before = i.checked_sub(1);
            before
                .and_then(|j| Some((j, asked(roles.get(j))?)))
                .or_else(|| Some((i + 1, asked(roles.get(i + 1))?)))
        })
        .collect()
}

type Gates = (Vec<Vec3>, Vec<Hold>, Vec<RouteRole>);

/// The places a route has to go by: its ends, the straights out of them and through clips. The
/// balls those fill are added to the world's exempt ones.
fn gates<F: ObstacleField + ?Sized>(
    request: &RouteRequest<'_>,
    world: &mut World<'_, F>,
    need: f64,
) -> Result<Gates, HarnessError> {
    let mut out: Gates = (Vec::new(), Vec::new(), Vec::new());
    let mut gate = |point, hold, role| {
        out.0.push(point);
        out.1.push(hold);
        out.2.push(role);
    };
    // On along a straight to the first place with room for the bundle.
    let mut tip = |from: Vec3, way: Vec3, stub: f64, what: &str| {
        (0..=24)
            .map(|i| stub + 0.25 * need * f64::from(i))
            .find(|s| world.distance(from + way * *s) >= need)
            .map(|s| {
                world.exempt.push((from, s));
                from + way * s
            })
            .ok_or_else(|| {
                HarnessError::new(
                    "find a route",
                    format!("the straight out of {what} never gets clear by {need}"),
                )
            })
    };
    let straight = |way: Option<Vec3>| way.and_then(Vec3::normalized);
    let exit = |end: &RouteEnd| straight(end.exit).filter(|_| end.stub > 0.0 || end.exit.is_some());

    gate(request.start.point, Hold::Fixed, RouteRole::Start);
    if let Some(way) = exit(&request.start) {
        let at = tip(request.start.point, way, request.start.stub, "the start")?;
        gate(at, Hold::Along(way), RouteRole::Straight);
    } else {
        tip(request.start.point, Vec3::ZERO, 0.0, "the start")?;
    }
    for (i, clip) in request.clips.iter().enumerate() {
        let before = i
            .checked_sub(1)
            .and_then(|j| request.clips.get(j))
            .map_or(request.start.point, |c| c.point);
        let after = request
            .clips
            .get(i + 1)
            .map_or(request.end.point, |c| c.point);
        let what = format!("clip {}", i + 1);
        let Some(axis) = straight(clip.axis) else {
            tip(clip.point, Vec3::ZERO, 0.0, &what)?;
            gate(clip.point, Hold::Fixed, RouteRole::Clip(i));
            continue;
        };
        // Through it the way that leads on.
        let on = if axis.dot(after - before) < 0.0 {
            axis * -1.0
        } else {
            axis
        };
        let back = on * -1.0;
        let first = tip(clip.point, back, clip.reach, &what)?;
        let second = tip(clip.point, on, clip.reach, &what)?;
        gate(first, Hold::Along(back), RouteRole::Straight);
        gate(clip.point, Hold::Fixed, RouteRole::Clip(i));
        gate(second, Hold::Along(on), RouteRole::Straight);
    }
    if let Some(way) = exit(&request.end) {
        let at = tip(request.end.point, way, request.end.stub, "the end")?;
        gate(at, Hold::Along(way), RouteRole::Straight);
    } else {
        tip(request.end.point, Vec3::ZERO, 0.0, "the end")?;
    }
    gate(request.end.point, Hold::Fixed, RouteRole::End);
    Ok(out)
}

/// The part of a route within `band` of something, at places 5 apart.
fn beside_walls<F: ObstacleField + ?Sized>(
    world: &mut World<'_, F>,
    spans: &[PathSpan],
    length: f64,
    band: f64,
) -> f64 {
    let mut near = 0.0;
    for span in spans {
        let own = span.length().unwrap_or(0.0);
        let parts = (own / 5.0).ceil().clamp(1.0, 10_000.0);
        for i in 0..parts as usize {
            let beside = span
                .along((i as f64 + 0.5) / parts)
                .is_some_and(|(p, _)| world.distance(p) <= band);
            if beside {
                near += own / parts;
            }
        }
    }
    near / length.max(f64::MIN_POSITIVE)
}

/// A grid place and the way it was come to by.
type Node = ([i32; 3], u8);

/// The ways between grid places, and what stands for the start's own heading.
const WAYS: [[i32; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];
const START: u8 = 6;

/// A place waiting in the search, the cheapest first.
struct Open {
    /// What a way through it costs at least.
    total: f64,
    cost: f64,
    node: Node,
}

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Open {}
impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        // The heap gives the greatest: the least total, then the farthest on, then a set order.
        other
            .total
            .total_cmp(&self.total)
            .then(self.cost.total_cmp(&other.cost))
            .then(other.node.cmp(&self.node))
    }
}

/// One stretch to be searched, on a grid through its start.
struct Search<'a> {
    from: Vec3,
    heading: Option<Vec3>,
    to: Vec3,
    need: f64,
    step: f64,
    settings: &'a RouteSettings,
}

impl Search<'_> {
    fn place(&self, cell: [i32; 3]) -> Vec3 {
        self.from + Vec3::from(cell.map(f64::from)) * self.step
    }

    fn way(node: Node) -> Option<Vec3> {
        WAYS.get(usize::from(node.1))
            .map(|w| Vec3::from(w.map(f64::from)))
    }

    /// The least a way on from `p` can cost: grid steps to within reach of the end.
    fn ahead(&self, p: Vec3) -> f64 {
        let d = self.to - p;
        (d.x.abs() + d.y.abs() + d.z.abs() - 1.5 * self.step).max(0.0)
    }

    /// The places between the ends of the cheapest way found, corners only, and how many grid
    /// places were looked at.
    fn run<F: ObstacleField + ?Sized>(
        &self,
        world: &mut World<'_, F>,
    ) -> (Option<Vec<Vec3>>, usize) {
        let first: Node = ([0; 3], START);
        let mut walls: HashMap<[i32; 3], f64> = HashMap::new();
        let mut best: HashMap<Node, (f64, Node)> = HashMap::from([(first, (0.0, first))]);
        let mut open = BinaryHeap::from([Open {
            total: self.ahead(self.from),
            cost: 0.0,
            node: first,
        }]);
        let mut expansions = 0;
        // From any place this near, the end is reached in one stroke.
        let near = 0.5 * det::sqrt(3.0) * self.step + 1e-9;
        while let Some(Open { cost, node, .. }) = open.pop() {
            if best.get(&node).is_none_or(|(known, _)| cost > *known) {
                continue;
            }
            let p = self.place(node.0);
            if p.dist(self.to) <= near && world.clear(p, self.to, self.need) {
                return (Some(self.corners(&best, node)), expansions);
            }
            expansions += 1;
            if expansions > self.settings.max_expansions {
                return (None, expansions - 1);
            }
            let heading = Self::way(node).or(self.heading);
            for (k, [dx, dy, dz]) in (0_u8..).zip(WAYS) {
                let [x, y, z] = node.0;
                let cell = [x + dx, y + dy, z + dz];
                let next: Node = (cell, k);
                let turn = match (heading, Self::way(next)) {
                    (Some(a), Some(b)) => 1.0 - a.dot(b),
                    _ => 0.0,
                };
                if node.1 != START && turn > 1.5 {
                    continue;
                }
                let q = self.place(cell);
                let wall = *walls.entry(cell).or_insert_with(|| world.distance(q));
                if wall < self.need {
                    continue;
                }
                let cost = cost
                    + self.settings.turn_cost * turn
                    + self.step * self.settings.dearness(q, wall);
                if best.get(&next).is_some_and(|(known, _)| *known <= cost) {
                    continue;
                }
                // A place so far from everything clears the whole step to it.
                if wall < self.need + self.step && !world.clear(p, q, self.need) {
                    continue;
                }
                best.insert(next, (cost, node));
                open.push(Open {
                    total: cost + self.ahead(q),
                    cost,
                    node: next,
                });
            }
        }
        (None, expansions)
    }

    /// The corners of the way to `last`, its end included and its start left out.
    fn corners(&self, best: &HashMap<Node, (f64, Node)>, last: Node) -> Vec<Vec3> {
        let mut out = Vec::new();
        let mut node = last;
        let mut way = START;
        while node.1 != START {
            if node.1 != way {
                out.push(self.place(node.0));
                way = node.1;
            }
            match best.get(&node) {
                Some((_, before)) => node = *before,
                None => break,
            }
        }
        out.reverse();
        out.retain(|p| p.dist(self.to) > 1e-6);
        out
    }
}

// --- C¹ tangent-clamped cubic Hermite / Bézier spline paths --------------------------------------

/// One anchor along a tangent-clamped C¹ cubic spline route.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplineAnchor {
    /// 3D world position.
    pub point: Vec3,
    /// Optional unit departure/pass-through tangent direction in travel order:
    /// `+exit_dir` at a start port, `-exit_dir` at an end port, or a clip/branch axis.
    pub tangent: Option<Vec3>,
    /// Straight lead-out/lead-in length at route endpoints, or centered straight pass-through
    /// length at interior anchors (clamped safely against adjacent chord lengths so short spans
    /// never invert).
    pub stub_mm: f64,
    /// When `true`, `tangent` is an undirected axis (clip bore or branch trunk) whose sign is
    /// aligned automatically with local travel direction.
    pub auto_flip_tangent: bool,
    /// When `true`, this anchor sits on a G1 tangent-clamped breakout branch split and scales
    /// its cubic handle with the required bend radius.
    pub is_branch: bool,
}

/// An evaluated C¹ cubic spline path together with exact cumulative arc-length stations for every
/// input anchor.
#[derive(Clone, Debug, PartialEq)]
pub struct SplinePath {
    /// Exact C¹ path spans (straight lines for stubs/passes/collinear spans + cubic Béziers).
    pub spans: Vec<PathSpan>,
    /// Exact cumulative arc length from anchor 0 to each input anchor (`len == anchors.len()`).
    pub anchor_stations: Vec<f64>,
    /// Total 3D arc length of `spans`.
    pub total_length: f64,
}

/// One segment incident to a breakout branch node, for [`branch_tangent`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BranchIncident {
    /// Outward unit direction from the branch node toward the segment's first anchor/waypoint.
    pub dir_out: Vec3,
    /// Relative thickness weight (e.g. `od² + 4 * wire_count`).
    pub weight: f64,
}

/// Anchor point of a port where spline curvature starts/ends (`point + unit(exit_dir) * stub_mm`).
#[must_use]
pub fn port_spline_anchor(point: Vec3, exit_dir: Vec3, stub_mm: f64) -> Vec3 {
    match exit_dir.normalized() {
        Some(dir) if stub_mm.is_finite() && stub_mm > 0.0 => point + dir * stub_mm,
        _ => point,
    }
}

/// Build a [`BranchIncident`] pointing from `from` toward `to` with relative `weight`.
#[must_use]
pub fn branch_incident(from: Vec3, to: Vec3, weight: f64) -> Option<BranchIncident> {
    let dir_out = (to - from).normalized()?;
    (weight.is_finite() && weight > 0.0).then_some(BranchIncident { dir_out, weight })
}

/// Deterministic canonical sign for an undirected trunk axis.
fn canonical_axis(v: Vec3) -> Vec3 {
    if v.x.abs() > 1e-6 {
        if v.x < 0.0 { v * -1.0 } else { v }
    } else if v.y.abs() > 1e-6 {
        if v.y < 0.0 { v * -1.0 } else { v }
    } else if v.z < 0.0 {
        v * -1.0
    } else {
        v
    }
}

/// Compute the dominant canonical unit trunk tangent axis at a breakout branch node from its
/// incident legs.
///
/// - Degree 1: canonicalized leg direction.
/// - Degree 2: smooth through-trunk axis only when the two legs oppose (`> ~110°`), leaving sharp
///   90° elbows unclamped.
/// - Degree >= 3: highest-scoring opposing trunk pair (handling symmetric Y-splits sharing the
///   thickest trunk leg), or weighted average flow when all legs lie in one hemisphere.
#[must_use]
pub fn branch_tangent(incidents: &[BranchIncident]) -> Option<Vec3> {
    let valid: Vec<BranchIncident> = incidents
        .iter()
        .filter_map(|inc| {
            let dir_out = inc.dir_out.normalized()?;
            let weight = if inc.weight.is_finite() && inc.weight > 0.0 {
                inc.weight
            } else {
                1.0
            };
            Some(BranchIncident { dir_out, weight })
        })
        .collect();
    match valid.as_slice() {
        [] => return None,
        [only] => return Some(canonical_axis(only.dir_out)),
        [a, b] => {
            let anti_dot = -a.dir_out.dot(b.dir_out);
            if anti_dot > 0.35
                && let Some(t) = (b.dir_out - a.dir_out).normalized()
            {
                return Some(canonical_axis(t));
            }
            return None;
        }
        _ => {}
    }

    let mut best_pair: Option<(usize, usize, f64)> = None;
    let mut pair_scores: Vec<(usize, usize, f64)> = Vec::new();
    for (i, a) in valid.iter().enumerate() {
        for (j, b) in valid.iter().enumerate().skip(i + 1) {
            let anti_dot = -a.dir_out.dot(b.dir_out);
            if anti_dot > 0.15 {
                let score = (a.weight + b.weight) * (0.25 + 0.75 * anti_dot);
                pair_scores.push((i, j, score));
                if best_pair.is_none_or(|(_, _, bs)| score > bs) {
                    best_pair = Some((i, j, score));
                }
            }
        }
    }

    let trunk_dir = if let Some((bi, bj, best_score)) = best_pair {
        let near_best: Vec<(usize, usize)> = pair_scores
            .iter()
            .filter(|&&(_, _, s)| s >= best_score * 0.95)
            .map(|&(i, j, _)| (i, j))
            .collect();
        let shared_trunk = match near_best.as_slice() {
            [first, _, ..] => {
                if near_best.iter().all(|&(i, j)| i == first.0 || j == first.0) {
                    Some(first.0)
                } else if near_best.iter().all(|&(i, j)| i == first.1 || j == first.1) {
                    Some(first.1)
                } else {
                    None
                }
            }
            _ => None,
        };

        let pair_dir = valid
            .get(bi)
            .zip(valid.get(bj))
            .and_then(|(a, b)| (b.dir_out - a.dir_out).normalized());

        if let Some(ti) = shared_trunk
            && let Some(trunk_inc) = valid.get(ti)
        {
            let d_trunk = trunk_inc.dir_out;
            let mut opp_sum = Vec3::ZERO;
            for (k, inc) in valid.iter().enumerate() {
                if k != ti && inc.dir_out.dot(d_trunk) < -0.15 {
                    opp_sum += inc.dir_out * inc.weight;
                }
            }
            opp_sum
                .normalized()
                .and_then(|opp| (opp - d_trunk).normalized())
                .or(pair_dir)
        } else {
            pair_dir
        }
    } else {
        let mut sum = Vec3::ZERO;
        for inc in &valid {
            sum += inc.dir_out * inc.weight;
        }
        sum.normalized()
    };

    trunk_dir.map(canonical_axis)
}

/// Choose the G1 tangent sign (`+t` or `-t`) along `trunk_tangent` that flows smoothly along
/// `travel`, breaking perpendicular ties with `fallback_hint`.
#[must_use]
pub fn align_branch_tangent(
    trunk_tangent: Vec3,
    travel: Vec3,
    fallback_hint: Option<Vec3>,
) -> Vec3 {
    let Some(t) = trunk_tangent.normalized() else {
        return Vec3::X;
    };
    let proj = travel.dot(t);
    let eps = 1e-4 * travel.len().max(1.0);
    if proj > eps {
        t
    } else if proj < -eps || fallback_hint.is_some_and(|h| h.dot(t) < -1e-4) {
        t * -1.0
    } else {
        t
    }
}

/// Internal constrained fit stop along one spline run.
struct FitStop {
    pos: Vec3,
    tangent: Option<Vec3>,
    is_branch: bool,
    anchor_idx: Option<usize>,
}

/// Append `span` to `out`, coalescing consecutive collinear lines to keep the B-Rep clean.
fn push_coalesced_span(out: &mut Vec<PathSpan>, span: &PathSpan) {
    if let (Some(PathSpan::Line { a, b }), PathSpan::Line { a: c, b: d }) = (out.last_mut(), *span)
        && b.dist(c) <= 1e-6
        && let (Some(u), Some(v)) = ((*b - *a).normalized(), (d - c).normalized())
        && u.dot(v) > 1.0 - 1e-9
    {
        *b = d;
        return;
    }
    out.push(*span);
}

/// Build G1-continuous tangent-clamped cubic Bézier / line spans through `stops` (`len >= 2`),
/// updating `running_len` and `anchor_stations` at each stop that maps to an input anchor.
fn flush_spline_stops(
    stops: &mut Vec<FitStop>,
    required_bend_radius_mm: f64,
    out: &mut Vec<PathSpan>,
    running_len: &mut f64,
    anchor_stations: &mut [f64],
) {
    if stops.len() < 2 {
        stops.clear();
        return;
    }
    let n = stops.len();

    // Centripetal knot parameters: t_{i+1} = t_i + sqrt(||P_{i+1} - P_i||).
    let mut knots = Vec::with_capacity(n);
    knots.push(0.0_f64);
    for w in stops.windows(2) {
        if let [prev, cur] = w {
            let d = cur.pos.dist(prev.pos);
            let prev_k = knots.last().copied().unwrap_or(0.0);
            knots.push(prev_k + det::sqrt(d.max(0.0)).max(1e-6));
        }
    }

    // Unit tangent direction at every stop (explicit clamps override centripetal Catmull-Rom).
    let mut dirs = Vec::with_capacity(n);
    for (i, stop) in stops.iter().enumerate() {
        if let Some(t) = stop.tangent.and_then(Vec3::normalized) {
            dirs.push(t);
            continue;
        }
        let prev = i.checked_sub(1).and_then(|j| stops.get(j));
        let next = stops.get(i + 1);
        let raw = match (prev, next) {
            (None, Some(nxt)) => nxt.pos - stop.pos,
            (Some(prv), None) => stop.pos - prv.pos,
            (Some(prv), Some(nxt)) => {
                let k0 = i
                    .checked_sub(1)
                    .and_then(|j| knots.get(j))
                    .copied()
                    .unwrap_or(0.0);
                let k1 = knots.get(i).copied().unwrap_or(0.0);
                let k2 = knots.get(i + 1).copied().unwrap_or(k1);
                let dt1 = (k1 - k0).max(1e-6);
                let dt2 = (k2 - k1).max(1e-6);
                let dt12 = (dt1 + dt2).max(1e-6);
                (stop.pos - prv.pos) * (1.0 / dt1) - (nxt.pos - prv.pos) * (1.0 / dt12)
                    + (nxt.pos - stop.pos) * (1.0 / dt2)
            }
            (None, None) => Vec3::X,
        };
        let fallback = match (prev, next) {
            (_, Some(nxt)) => nxt.pos - stop.pos,
            (Some(prv), None) => stop.pos - prv.pos,
            (None, None) => Vec3::X,
        };
        let dir = raw
            .normalized()
            .or_else(|| fallback.normalized())
            .unwrap_or(Vec3::X);
        dirs.push(dir);
    }

    for (w, dw) in stops.windows(2).zip(dirs.windows(2)) {
        let ([s0, s1], [t0, t1]) = (w, dw) else {
            continue;
        };
        let p0 = s0.pos;
        let p3 = s1.pos;
        let chord = p0.dist(p3);
        if chord > 1e-6 {
            let chord_dir = (p3 - p0) * (1.0 / chord);
            let span = if t0.dot(chord_dir) > 1.0 - 1e-9 && t1.dot(chord_dir) > 1.0 - 1e-9 {
                PathSpan::Line { a: p0, b: p3 }
            } else {
                let base_handle = chord / 3.0;
                let branch_desired =
                    if required_bend_radius_mm.is_finite() && required_bend_radius_mm > 0.0 {
                        (1.35 * required_bend_radius_mm).max(14.0)
                    } else {
                        14.0
                    };
                let branch_handle = branch_desired.max(base_handle).min(0.45 * chord);
                let h0 = if s0.is_branch {
                    branch_handle
                } else {
                    base_handle
                };
                let h1 = if s1.is_branch {
                    branch_handle
                } else {
                    base_handle
                };
                let p1 = p0 + *t0 * h0;
                let p2 = p3 - *t1 * h1;
                match SpaceBezier::cubic([p0, p1, p2, p3]) {
                    Some(b) => PathSpan::Bezier(b),
                    None => PathSpan::Line { a: p0, b: p3 },
                }
            };
            *running_len += span.length().unwrap_or(chord);
            push_coalesced_span(out, &span);
        }
        if let Some(ai) = s1.anchor_idx
            && let Some(slot) = anchor_stations.get_mut(ai)
        {
            *slot = *running_len;
        }
    }
    stops.clear();
}

/// Build a C¹ piecewise cubic Hermite / Bézier spline path through `anchors`, honouring straight
/// endpoint stubs, centered interior pass-through sections, clip/branch tangent constraints, and
/// centripetal Catmull-Rom interior waypoints, together with exact arc-length stations for every
/// input anchor.
///
/// # Errors
///
/// Fewer than two anchors, non-finite coordinates, or a degenerate zero-length route.
pub fn tangent_spline_path_with_stations(
    anchors: &[SplineAnchor],
    required_bend_radius_mm: f64,
) -> Result<SplinePath, HarnessError> {
    let refuse = |reason: &str| HarnessError::new("spline route", reason);
    if anchors.len() < 2 {
        return Err(refuse("a spline route needs at least two anchors"));
    }
    if anchors.iter().any(|a| {
        !a.point.is_finite() || !a.stub_mm.is_finite() || a.tangent.is_some_and(|t| !t.is_finite())
    }) {
        return Err(refuse(
            "a spline anchor has a non-finite point, tangent or stub",
        ));
    }
    let (places, place_of) = distinct_anchors(anchors);
    let mut path = distinct_spline_path(&places, required_bend_radius_mm)?;
    path.anchor_stations = place_of
        .iter()
        .map(|place| path.anchor_stations.get(*place).copied().unwrap_or(0.0))
        .collect();
    Ok(path)
}

/// `anchors` with each run of them at one point made one, and which of those each became. The
/// one made keeps what the route's own end asks for, else the first direction in the run.
fn distinct_anchors(anchors: &[SplineAnchor]) -> (Vec<SplineAnchor>, Vec<usize>) {
    let mut places: Vec<SplineAnchor> = Vec::with_capacity(anchors.len());
    let mut place_of = Vec::with_capacity(anchors.len());
    for (i, anchor) in anchors.iter().enumerate() {
        match places.last_mut() {
            Some(kept) if kept.point.dist(anchor.point) <= 1e-6 => {
                let at_end = i + 1 == anchors.len();
                if anchor.tangent.is_some() && (kept.tangent.is_none() || at_end) {
                    *kept = SplineAnchor {
                        point: kept.point,
                        is_branch: kept.is_branch || anchor.is_branch,
                        ..*anchor
                    };
                } else {
                    kept.is_branch |= anchor.is_branch;
                }
            }
            _ => places.push(*anchor),
        }
        place_of.push(places.len().saturating_sub(1));
    }
    (places, place_of)
}

/// [`tangent_spline_path_with_stations`] over anchors no two neighbours of which are at one point.
fn distinct_spline_path(
    anchors: &[SplineAnchor],
    required_bend_radius_mm: f64,
) -> Result<SplinePath, HarnessError> {
    let refuse = |reason: &str| HarnessError::new("spline route", reason);
    let n = anchors.len();
    if n < 2 {
        return Err(refuse("the spline anchors coincide with no length"));
    }

    let (Some(first_a), Some(last_a)) = (anchors.first().copied(), anchors.last().copied()) else {
        return Err(refuse("a spline route needs at least two anchors"));
    };

    // Distance to the nearest distinct preceding / following anchor (for safe stub clamping).
    let prev_chord = |i: usize| -> f64 {
        let Some(cur) = anchors.get(i) else {
            return 0.0;
        };
        anchors
            .get(..i)
            .into_iter()
            .flatten()
            .rev()
            .map(|a| cur.point.dist(a.point))
            .find(|&d| d > 1e-6)
            .unwrap_or(0.0)
    };
    let next_chord = |i: usize| -> f64 {
        let Some(cur) = anchors.get(i) else {
            return 0.0;
        };
        anchors
            .get((i + 1)..)
            .into_iter()
            .flatten()
            .map(|a| cur.point.dist(a.point))
            .find(|&d| d > 1e-6)
            .unwrap_or(0.0)
    };
    let next_distinct_pt = |i: usize| -> Option<Vec3> {
        let cur = anchors.get(i)?;
        anchors
            .get((i + 1)..)
            .into_iter()
            .flatten()
            .map(|a| a.point)
            .find(|p| p.dist(cur.point) > 1e-6)
    };
    let prev_distinct_pt = |i: usize| -> Option<Vec3> {
        let cur = anchors.get(i)?;
        anchors
            .get(..i)
            .into_iter()
            .flatten()
            .rev()
            .map(|a| a.point)
            .find(|p| p.dist(cur.point) > 1e-6)
    };

    // Precompute end-anchor tangent and spline target so interior clip orientation sees the true
    // destination stub tip.
    let last_idx = n - 1;
    let end_tangent = last_a.tangent.and_then(Vec3::normalized).map(|t| {
        if last_a.auto_flip_tangent
            && let Some(prev) = prev_distinct_pt(last_idx)
            && t.dot(last_a.point - prev) < 0.0
        {
            t * -1.0
        } else {
            t
        }
    });
    let end_stub = if end_tangent.is_some() {
        last_a.stub_mm.max(0.0).min(0.35 * prev_chord(last_idx))
    } else {
        0.0
    };
    let end_target = match end_tangent {
        Some(t) if end_stub > 1e-4 => last_a.point - t * end_stub,
        _ => last_a.point,
    };

    let mut spans: Vec<PathSpan> = Vec::new();
    let mut stops: Vec<FitStop> = Vec::new();
    let mut anchor_stations = vec![0.0_f64; n];
    let mut running_len = 0.0_f64;

    // 1. Start anchor (optional straight lead-out stub along tangent).
    let start_tangent = first_a.tangent.and_then(Vec3::normalized).map(|t| {
        if first_a.auto_flip_tangent
            && let Some(next) = next_distinct_pt(0)
            && t.dot(next - first_a.point) < 0.0
        {
            t * -1.0
        } else {
            t
        }
    });
    let start_stub = if start_tangent.is_some() {
        first_a.stub_mm.max(0.0).min(0.35 * next_chord(0))
    } else {
        0.0
    };
    if let Some(dir) = start_tangent
        && start_stub > 1e-4
    {
        let p_stub = first_a.point + dir * start_stub;
        let line = PathSpan::Line {
            a: first_a.point,
            b: p_stub,
        };
        running_len += start_stub;
        push_coalesced_span(&mut spans, &line);
        stops.push(FitStop {
            pos: p_stub,
            tangent: Some(dir),
            is_branch: first_a.is_branch,
            anchor_idx: None,
        });
    } else {
        stops.push(FitStop {
            pos: first_a.point,
            tangent: start_tangent,
            is_branch: first_a.is_branch,
            anchor_idx: Some(0),
        });
    }

    // 2. Interior anchors (clips with optional straight pass-through, or free/directed waypoints).
    for (offset, &a) in anchors.get(1..last_idx).into_iter().flatten().enumerate() {
        let i = offset + 1;
        let prev_pos = stops.last().map_or(first_a.point, |s| s.pos);
        let next_pos = if i + 1 == last_idx {
            end_target
        } else {
            anchors.get(i + 1).map_or(end_target, |nxt| nxt.point)
        };
        let travel_hint = (next_pos - prev_pos)
            .normalized()
            .or_else(|| (a.point - prev_pos).normalized())
            .or_else(|| (next_pos - a.point).normalized());

        let aligned_tangent = a.tangent.and_then(Vec3::normalized).map(|t| {
            if a.auto_flip_tangent && travel_hint.is_some_and(|h| t.dot(h) < 0.0) {
                t * -1.0
            } else {
                t
            }
        });

        let half_pass = if aligned_tangent.is_some() {
            (0.5 * a.stub_mm.max(0.0))
                .min(0.30 * prev_chord(i))
                .min(0.30 * next_chord(i))
        } else {
            0.0
        };

        if let Some(ax) = aligned_tangent
            && half_pass > 1e-4
        {
            let p_in = a.point - ax * half_pass;
            let p_out = a.point + ax * half_pass;
            stops.push(FitStop {
                pos: p_in,
                tangent: Some(ax),
                is_branch: false,
                anchor_idx: None,
            });
            flush_spline_stops(
                &mut stops,
                required_bend_radius_mm,
                &mut spans,
                &mut running_len,
                &mut anchor_stations,
            );
            let line = PathSpan::Line { a: p_in, b: p_out };
            if let Some(slot) = anchor_stations.get_mut(i) {
                *slot = running_len + half_pass;
            }
            running_len += 2.0 * half_pass;
            push_coalesced_span(&mut spans, &line);
            stops.push(FitStop {
                pos: p_out,
                tangent: Some(ax),
                is_branch: false,
                anchor_idx: None,
            });
        } else if aligned_tangent.is_some() || a.is_branch {
            stops.push(FitStop {
                pos: a.point,
                tangent: aligned_tangent,
                is_branch: a.is_branch,
                anchor_idx: Some(i),
            });
            flush_spline_stops(
                &mut stops,
                required_bend_radius_mm,
                &mut spans,
                &mut running_len,
                &mut anchor_stations,
            );
            stops.push(FitStop {
                pos: a.point,
                tangent: aligned_tangent,
                is_branch: a.is_branch,
                anchor_idx: None,
            });
        } else {
            stops.push(FitStop {
                pos: a.point,
                tangent: None,
                is_branch: false,
                anchor_idx: Some(i),
            });
        }
    }

    // 3. End anchor (optional straight lead-in stub along travel direction into port).
    if let Some(enter_dir) = end_tangent
        && end_stub > 1e-4
    {
        let p_stub = end_target;
        stops.push(FitStop {
            pos: p_stub,
            tangent: Some(enter_dir),
            is_branch: last_a.is_branch,
            anchor_idx: None,
        });
        flush_spline_stops(
            &mut stops,
            required_bend_radius_mm,
            &mut spans,
            &mut running_len,
            &mut anchor_stations,
        );
        let line = PathSpan::Line {
            a: p_stub,
            b: last_a.point,
        };
        running_len += end_stub;
        push_coalesced_span(&mut spans, &line);
        if let Some(slot) = anchor_stations.get_mut(last_idx) {
            *slot = running_len;
        }
    } else {
        stops.push(FitStop {
            pos: last_a.point,
            tangent: end_tangent,
            is_branch: last_a.is_branch,
            anchor_idx: Some(last_idx),
        });
        flush_spline_stops(
            &mut stops,
            required_bend_radius_mm,
            &mut spans,
            &mut running_len,
            &mut anchor_stations,
        );
        if let Some(slot) = anchor_stations.get_mut(last_idx) {
            *slot = running_len;
        }
    }

    if spans.is_empty() || !(running_len.is_finite() && running_len > 1e-6) {
        return Err(refuse("the spline anchors coincide with no length"));
    }

    Ok(SplinePath {
        spans,
        anchor_stations,
        total_length: running_len,
    })
}

/// Build a C¹ piecewise cubic Hermite / Bézier spline path through `anchors` (convenience wrapper
/// around [`tangent_spline_path_with_stations`]).
///
/// # Errors
///
/// As [`tangent_spline_path_with_stations`].
pub fn tangent_spline_path(anchors: &[SplineAnchor]) -> Result<Vec<PathSpan>, HarnessError> {
    tangent_spline_path_with_stations(anchors, 0.0).map(|p| p.spans)
}

/// Sample a chain of [`PathSpan`]s into a polyline for viewport drawing and junction analysis:
/// straight lines keep their endpoints, while arcs and Bézier curves are sampled into
/// `steps_per_curve` segments (`1..=256`).
#[must_use]
pub fn sample_path_spans(spans: &[PathSpan], steps_per_curve: usize) -> Vec<Vec3> {
    let steps = steps_per_curve.clamp(1, 256);
    let mut out = Vec::new();
    for span in spans {
        if out.is_empty() {
            out.push(span.start());
        }
        match span {
            PathSpan::Line { b, .. } => {
                if out.last().is_none_or(|p| p.dist(*b) > 1e-9) {
                    out.push(*b);
                }
            }
            _ => {
                for k in 1..=steps {
                    let t = k as f64 / steps as f64;
                    let pt = if k == steps {
                        span.end()
                    } else {
                        span.point_on(t).unwrap_or_else(|| span.end())
                    };
                    if out.last().is_none_or(|p| p.dist(pt) > 1e-9) {
                        out.push(pt);
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bezier::SpaceBezier;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn cuboid(min: Vec3, max: Vec3) -> Aabb3 {
        Aabb3 { min, max }
    }

    fn curve(p: [Vec3; 4]) -> PathSpan {
        PathSpan::Bezier(SpaceBezier::cubic(p).unwrap())
    }

    /// The least radius of curvature at many places of a span.
    fn sampled_radius(span: &PathSpan) -> f64 {
        (1..4000)
            .map(|i| {
                let at = |k: f64| span.point_on((f64::from(i) + k) / 4000.0).unwrap();
                let (a, b, c) = (at(-1.0), at(0.0), at(1.0));
                let area = (b - a).cross(c - a).len();
                a.dist(b) * b.dist(c) * c.dist(a) / (2.0 * area)
            })
            .fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn a_bend_is_certified_below_what_it_reaches() {
        let line = PathSpan::Line {
            a: Vec3::ZERO,
            b: Vec3::X,
        };
        assert_eq!(
            certify_bend_radius(&[line]).unwrap().certified_radius,
            f64::INFINITY
        );
        let k = 50.0 * 0.552_284_75;
        let round = curve([
            v(50.0, 0.0, 0.0),
            v(50.0, k, 0.0),
            v(k, 50.0, 0.0),
            v(0.0, 50.0, 0.0),
        ]);
        let found = certify_bend_radius(&[round]).unwrap();
        assert!((found.certified_radius - 50.0).abs() < 0.6);
        for span in [
            curve([
                v(0.0, 0.0, 0.0),
                v(40.0, 0.0, 0.0),
                v(40.0, 10.0, 0.0),
                v(0.0, 10.0, 0.0),
            ]),
            curve([
                v(0.0, 0.0, 0.0),
                v(30.0, 5.0, 9.0),
                v(-4.0, 22.0, 3.0),
                v(18.0, 25.0, -8.0),
            ]),
        ] {
            let found = certify_bend_radius(&[line_to(&span), span]).unwrap();
            let sampled = sampled_radius(&span);
            assert!(found.certified_radius <= sampled * (1.0 + 1e-4));
            assert!(found.certified_radius >= sampled * 0.99);
            assert!(found.attained_radius >= found.certified_radius);
            assert_eq!(found.span, 1);
        }
    }

    /// A line arriving at a span's start in its own direction.
    fn line_to(span: &PathSpan) -> PathSpan {
        let (way, _) = span.tangents().unwrap();
        PathSpan::Line {
            a: span.start() - way * 5.0,
            b: span.start(),
        }
    }

    #[test]
    fn corners_and_cusps_have_no_bend_radius() {
        let corner = [
            PathSpan::Line {
                a: Vec3::ZERO,
                b: Vec3::X,
            },
            PathSpan::Line {
                a: Vec3::X,
                b: Vec3::X + Vec3::Y,
            },
        ];
        assert_eq!(certify_bend_radius(&corner).unwrap().certified_radius, 0.0);
        let cusp = curve([
            v(0.0, 0.0, 0.0),
            v(10.0, 10.0, 0.0),
            v(0.0, 10.0, 0.0),
            v(10.0, 0.0, 0.0),
        ]);
        assert!(certify_bend_radius(&[cusp]).unwrap().certified_radius < 1e-3);
        assert!(certify_bend_radius(&[]).is_err());
        let q = |p: [f64; 3], w: f64| HPoint::weighted(p.into(), w);
        let rational = SpaceBezier::new(&[
            q([1.0, 0.0, 0.0], 1.0),
            q([1.0, 1.0, 0.0], 0.7),
            q([0.0, 1.0, 0.0], 1.0),
        ])
        .unwrap();
        assert!(certify_bend_radius(&[PathSpan::Bezier(rational)]).is_err());
    }

    #[test]
    fn corners_share_the_leg_between_them() {
        let points = [
            Vec3::ZERO,
            v(100.0, 0.0, 0.0),
            v(100.0, 20.0, 0.0),
            v(200.0, 20.0, 0.0),
        ];
        let radii = corner_radii(&points, 30.0);
        assert!(radii.iter().all(|r| (r - 10.0).abs() < 1e-9));
        let spans = rounded_path(&points, &radii).unwrap();
        for w in spans.windows(2) {
            assert!(w[0].end().dist(w[1].start()) < 1e-9);
        }
        let bend = certify_bend_radius(&spans).unwrap();
        assert!((bend.certified_radius - 10.0).abs() < 1e-6);
        assert!(rounded_path(&points, &[30.0, 30.0]).is_err());
        assert!(rounded_path(&points, &[1.0]).is_err());
    }

    fn end(point: Vec3, exit: Vec3) -> RouteEnd {
        RouteEnd {
            point,
            exit: Some(exit),
            stub: 10.0,
        }
    }

    fn request(settings: &RouteSettings, room: Aabb3) -> RouteRequest<'_> {
        RouteRequest {
            start: end(v(-90.0, 0.0, 40.0), Vec3::X),
            end: end(v(90.0, 0.0, 40.0), Vec3::X * -1.0),
            clips: &[],
            radius: 4.0,
            clearance: 4.0,
            bend_radius: 20.0,
            room,
            keepouts: &[],
            settings,
        }
    }

    /// Checks a found route against boxes, at many places of it.
    fn check_clear(found: &FoundRoute, boxes: &[Aabb3], need: f64) {
        for span in &found.spans {
            for i in 0..=400 {
                let (p, _) = span.along(f64::from(i) / 400.0).unwrap();
                for b in boxes {
                    assert!(b.distance_to(p) >= need - 0.03, "{p:?}");
                }
            }
        }
        for w in found.spans.windows(2) {
            assert!(w[0].end().dist(w[1].start()) < 1e-6);
        }
        let bend = certify_bend_radius(&found.spans).unwrap();
        assert!(bend.certified_radius >= found.fit.least_radius * 0.999);
    }

    #[test]
    fn a_route_goes_round_a_battery() {
        let battery = cuboid(v(-45.0, -55.0, 0.0), v(45.0, 55.0, 110.0));
        let mut world = BoxObstacles {
            boxes: vec![battery],
        };
        let settings = RouteSettings::default();
        let room = cuboid(v(-120.0, -100.0, 0.0), v(120.0, 100.0, 140.0));
        let found = auto_route(&request(&settings, room), &mut world).unwrap();
        check_clear(&found, &[battery], 8.0);
        assert!(found.fit.least_radius >= 20.0 - 1e-6, "{:?}", found.fit);
        assert!(found.beside_walls > 0.5);
        assert!(found.length < 340.0, "{}", found.length);
        assert_eq!(found.anchors[0].role, RouteRole::Start);
        // Straight out of the port as asked.
        assert!(found.spans[0].tangents().unwrap().0.dot(Vec3::X) > 1.0 - 1e-9);
        assert!(found.spans[0].length().unwrap() >= 10.0 - 1e-9);
    }

    #[test]
    fn a_thin_plate_is_not_passed_through() {
        let plate = cuboid(v(0.0, -100.0, 0.0), v(0.5, 60.0, 140.0));
        let mut world = BoxObstacles { boxes: vec![plate] };
        let settings = RouteSettings::default();
        let room = cuboid(v(-120.0, -100.0, 0.0), v(120.0, 100.0, 140.0));
        let found = auto_route(&request(&settings, room), &mut world).unwrap();
        check_clear(&found, &[plate], 8.0);
        // Shut all the way across, there is no way.
        world.boxes[0].max.y = 100.0;
        assert!(auto_route(&request(&settings, room), &mut world).is_err());
        // As a zone to keep out of it is as much in the way.
        let zones = [plate];
        let zoned = RouteRequest {
            keepouts: &zones,
            ..request(&settings, room)
        };
        let found = auto_route(&zoned, &mut BoxObstacles::default()).unwrap();
        check_clear(&found, &zones, 8.0);
    }

    #[test]
    fn a_route_passes_its_clips_along_their_axes() {
        let settings = RouteSettings::default();
        let room = cuboid(v(-120.0, -100.0, 0.0), v(120.0, 100.0, 140.0));
        let clips = [ClipPass {
            point: v(0.0, 50.0, 60.0),
            // The wrong way round: the route turns it.
            axis: Some(Vec3::X * -1.0),
            reach: 8.0,
        }];
        let clipped = RouteRequest {
            clips: &clips,
            ..request(&settings, room)
        };
        let found = auto_route(&clipped, &mut BoxObstacles::default()).unwrap();
        check_clear(&found, &[], 0.0);
        let at = found
            .anchors
            .iter()
            .position(|a| a.role == RouteRole::Clip(0))
            .unwrap();
        assert!(found.anchors[at].point.dist(clips[0].point) < 1e-9);
        let through = found.anchors[at + 1].point - found.anchors[at - 1].point;
        assert!(through.normalized().unwrap().dot(Vec3::X) > 1.0 - 1e-9);
        assert!(found.fit.least_radius >= 20.0 - 1e-6);
    }

    #[test]
    fn a_route_is_drawn_to_its_trunk() {
        let settings = RouteSettings {
            wall_weight: 0.0,
            trunk: vec![v(-250.0, 55.0, 40.0), v(250.0, 55.0, 40.0)],
            trunk_weight: 1.2,
            trunk_band: 10.0,
            ..RouteSettings::default()
        };
        let room = cuboid(v(-300.0, -100.0, 0.0), v(300.0, 100.0, 140.0));
        let mut long = request(&settings, room);
        long.start.point.x = -250.0;
        long.end.point.x = 250.0;
        let found = auto_route(&long, &mut BoxObstacles::default()).unwrap();
        assert!(found.anchors.iter().any(|a| a.point.y > 35.0), "{found:?}");
    }

    #[test]
    fn a_request_that_is_not_one_is_refused() {
        let settings = RouteSettings::default();
        let room = cuboid(v(-120.0, -100.0, 0.0), v(120.0, 100.0, 140.0));
        let good = request(&settings, room);
        let mut world = BoxObstacles::default();
        assert!(auto_route(&good, &mut world).is_ok());
        let mut bad = vec![good.clone(); 6];
        bad[0].start.point.x = f64::NAN;
        bad[1].radius = -1.0;
        bad[2].bend_radius = 0.0;
        bad[3].start.exit = Some(Vec3::ZERO);
        bad[4].room = cuboid(v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0));
        bad[5].room = cuboid(v(-1e8, 0.0, 0.0), v(1e12, 1.0, 1.0));
        for request in &bad {
            assert!(auto_route(request, &mut world).is_err());
        }
    }

    #[test]
    fn easing_one_route_does_not_spoil_another() {
        let anchors = [
            v(-100.0, 0.0, 0.0),
            Vec3::ZERO,
            v(100.0, 0.0, 0.0),
            v(-50.0, 50.0, 0.0),
            v(50.0, 50.0, 0.0),
        ];
        let holds = [
            Hold::Fixed,
            Hold::Free,
            Hold::Fixed,
            Hold::Fixed,
            Hold::Fixed,
        ];
        // The bent one would have the anchor they share on its chord, where the stiff one is
        // bent tighter than it may be.
        let route = |anchors: [usize; 3], bend_radius| EasedRoute {
            anchors: anchors.to_vec(),
            radius: 1.0,
            bend_radius,
        };
        let eased = relax_routes(
            &RelaxRequest {
                anchors: &anchors,
                holds: &holds,
                routes: &[route([0, 1, 2], 1000.0), route([3, 1, 4], 400.0)],
                clearance: 1.0,
                keepouts: &[],
                room: None,
                exempt: &[],
                max_shift: 60.0,
                rounds: 40,
            },
            &mut BoxObstacles::default(),
        )
        .unwrap();
        let [stiff, bent] = &eased.routes[..] else {
            panic!()
        };
        assert_eq!(
            (stiff.before.tight_corners, stiff.after.tight_corners),
            (0, 0)
        );
        assert!(bent.after.least_radius > bent.before.least_radius + 1.0);
    }

    #[test]
    fn a_port_with_no_exit_is_searched_from_to_a_clips_straight() {
        let settings = RouteSettings::default();
        let room = cuboid(v(-140.0, -100.0, -100.0), v(140.0, 100.0, 100.0));
        let post = cuboid(v(-60.0, -10.0, -10.0), v(-40.0, 10.0, 10.0));
        let clips = [ClipPass {
            point: Vec3::ZERO,
            axis: Some(Vec3::X),
            reach: 8.0,
        }];
        let end = |x: f64| RouteEnd {
            point: v(x, 0.0, 0.0),
            exit: None,
            stub: 0.0,
        };
        for way in [1.0, -1.0] {
            let request = RouteRequest {
                start: end(-100.0 * way),
                end: end(100.0 * way),
                clips: &clips,
                ..request(&settings, room)
            };
            let mut world = BoxObstacles { boxes: vec![post] };
            let found = auto_route(&request, &mut world).unwrap();
            check_clear(&found, &[post], 8.0);
        }
    }

    #[test]
    fn easing_opens_a_tight_bend_and_stays_clear() {
        let anchors = [
            Vec3::ZERO,
            v(12.0, 0.0, 0.0),
            v(50.0, 0.0, 0.0),
            v(52.0, 12.0, 0.0),
            v(55.0, 80.0, 0.0),
            v(55.0, 100.0, 0.0),
        ];
        let holds = [
            Hold::Fixed,
            Hold::Along(Vec3::X),
            Hold::Free,
            Hold::Free,
            Hold::Along(Vec3::Y * -1.0),
            Hold::Fixed,
        ];
        let routes = [EasedRoute {
            anchors: (0..6).collect(),
            radius: 3.0,
            bend_radius: 20.0,
        }];
        let wall = cuboid(v(20.0, 10.0, -50.0), v(40.0, 80.0, 50.0));
        let mut world = BoxObstacles { boxes: vec![wall] };
        let request = RelaxRequest {
            anchors: &anchors,
            holds: &holds,
            routes: &routes,
            clearance: 2.0,
            keepouts: &[],
            room: None,
            exempt: &[],
            max_shift: 18.0,
            rounds: 40,
        };
        let eased = relax_routes(&request, &mut world).unwrap();
        let route = &eased.routes[0];
        assert!(route.before.least_radius < 15.0);
        assert!(route.after.least_radius >= 20.0 - 1e-6, "{:?}", route.after);
        assert!(route.after.clearance >= 2.0 - 0.03);
        for (a, b) in anchors.iter().zip(&eased.anchors) {
            assert!(a.dist(*b) <= 18.0 + 1e-9);
        }
        assert_eq!(eased.anchors[0], anchors[0]);
        // The stub may only have grown.
        assert!(eased.anchors[1].x >= 12.0 && eased.anchors[1].y == 0.0);
        // Nothing wrong, nothing moved.
        let good = RelaxRequest {
            anchors: &eased.anchors,
            routes: &[EasedRoute {
                anchors: route.anchors.clone(),
                ..routes[0].clone()
            }],
            ..request
        };
        assert_eq!(
            relax_routes(&good, &mut world).unwrap().anchors,
            eased.anchors
        );
    }

    #[test]
    fn a_lug_is_clocked_towards_its_wire() {
        let way = clocked_exit(Vec3::Z * 2.0, &[v(3.0, 0.0, 9.0)]).unwrap();
        assert!(way.dist(Vec3::X) < 1e-9);
        assert!(clocked_exit(Vec3::Z, &[Vec3::Z]).is_none());
        assert!(clocked_exit(Vec3::ZERO, &[Vec3::X]).is_none());
    }

    fn spline_anchor(
        point: Vec3,
        tangent: Option<Vec3>,
        stub_mm: f64,
        auto_flip_tangent: bool,
    ) -> SplineAnchor {
        SplineAnchor {
            point,
            tangent,
            stub_mm,
            auto_flip_tangent,
            is_branch: false,
        }
    }

    #[test]
    fn tangent_spline_collinear_collapses_to_exact_chord() {
        let anchors = [
            spline_anchor(v(0.0, 0.0, 0.0), Some(Vec3::X), 8.0, false),
            spline_anchor(v(60.0, 0.0, 0.0), Some(Vec3::X * -1.0), 10.0, true),
            spline_anchor(v(120.0, 0.0, 0.0), Some(Vec3::X), 8.0, false),
        ];
        let path = tangent_spline_path_with_stations(&anchors, 0.0).unwrap();
        assert_eq!(
            path.spans.len(),
            1,
            "collinear spans coalesce into one line"
        );
        assert!(matches!(path.spans[0], PathSpan::Line { .. }));
        assert!((path.total_length - 120.0).abs() < 1e-9);
        assert!((path.anchor_stations[1] - 60.0).abs() < 1e-9);
        assert!((path.anchor_stations[2] - 120.0).abs() < 1e-9);
        let sampled = sample_path_spans(&path.spans, 16);
        assert_eq!(sampled.len(), 2);
    }

    #[test]
    fn tangent_spline_port_exit_and_stub_give_exact_tangents_and_smooth_scurve() {
        let anchors = [
            spline_anchor(v(0.0, 0.0, 0.0), Some(Vec3::Z), 10.0, false),
            spline_anchor(v(80.0, 0.0, 40.0), Some(Vec3::Z), 10.0, false),
        ];
        let path = tangent_spline_path_with_stations(&anchors, 0.0).unwrap();
        assert_eq!(path.spans.len(), 3, "stub + cubic + stub");
        assert!(matches!(path.spans[0], PathSpan::Line { .. }));
        assert!(matches!(path.spans[1], PathSpan::Bezier(_)));
        assert!(matches!(path.spans[2], PathSpan::Line { .. }));
        assert!((path.spans[0].length().unwrap() - 10.0).abs() < 1e-9);
        assert!(path.spans[0].tangents().unwrap().0.dot(Vec3::Z) > 1.0 - 1e-9);
        assert!(path.spans[2].tangents().unwrap().1.dot(Vec3::Z) > 1.0 - 1e-9);
        // C¹ continuity across every span boundary (Spine::new accepts with zero kink)
        let spine = crate::harness_bundle::Spine::new(&path.spans).unwrap();
        assert!((spine.length() - path.total_length).abs() < 1e-6);
        assert!(path.total_length > v(0.0, 0.0, 0.0).dist(v(80.0, 0.0, 40.0)));
        let cert = certify_bend_radius(&path.spans).unwrap();
        assert!(
            cert.certified_radius > 8.0,
            "smooth S-curve radius {cert:?}"
        );
    }

    #[test]
    fn tangent_spline_clip_pass_through_is_c1_continuous_and_auto_flips() {
        let anchors = [
            spline_anchor(v(0.0, 0.0, 0.0), Some(Vec3::Z), 6.0, false),
            // Clip axis points -X, opposite to travel +X; auto_flip must align it along +X.
            spline_anchor(v(50.0, 0.0, 30.0), Some(Vec3::X * -1.0), 8.0, true),
            spline_anchor(v(100.0, 0.0, 0.0), Some(Vec3::Z * -1.0), 6.0, false),
        ];
        let path = tangent_spline_path_with_stations(&anchors, 0.0).unwrap();
        let spine = crate::harness_bundle::Spine::new(&path.spans).unwrap();
        assert!((spine.length() - path.total_length).abs() < 1e-6);
        // Symmetric arch: clip station sits at exact half-length.
        assert!((path.anchor_stations[1] - 0.5 * path.total_length).abs() < 1e-6);
        let cert = certify_bend_radius(&path.spans).unwrap();
        assert!(cert.certified_radius > 8.0, "{cert:?}");
    }

    #[test]
    fn tangent_spline_short_span_clamps_stubs_without_inversion() {
        // Two ports only 14 mm apart, each asking for a 10 mm stub: clamping to 0.35 * chord
        // keeps stubs <= 4.9 mm each so they never cross or invert.
        let anchors = [
            spline_anchor(v(0.0, 0.0, 0.0), Some(Vec3::X), 10.0, false),
            spline_anchor(v(14.0, 0.0, 0.0), Some(Vec3::Y * -1.0), 10.0, false),
        ];
        let path = tangent_spline_path_with_stations(&anchors, 0.0).unwrap();
        assert!(path.spans[0].length().unwrap() <= 0.35 * 14.0 + 1e-9);
        assert!(path.spans.last().unwrap().length().unwrap() <= 0.35 * 14.0 + 1e-9);
        let spine = crate::harness_bundle::Spine::new(&path.spans).unwrap();
        assert!(spine.length() > 14.0);
        // Free interior waypoints use smooth Catmull-Rom tangents.
        let wps = [
            spline_anchor(v(0.0, 0.0, 0.0), None, 0.0, false),
            spline_anchor(v(40.0, 20.0, 0.0), None, 0.0, false),
            spline_anchor(v(80.0, 0.0, 0.0), None, 0.0, false),
        ];
        let wp_path = tangent_spline_path_with_stations(&wps, 0.0).unwrap();
        assert!(crate::harness_bundle::Spine::new(&wp_path.spans).is_ok());
        assert!(
            certify_bend_radius(&wp_path.spans)
                .unwrap()
                .certified_radius
                > 15.0
        );
    }

    #[test]
    fn coincident_spline_anchors_share_a_station_and_keep_the_direction_given() {
        let (a, b, c) = (v(0.0, 0.0, 0.0), v(40.0, 20.0, 0.0), v(80.0, 0.0, 0.0));
        let free = |p| spline_anchor(p, None, 0.0, false);
        let held = spline_anchor(b, Some(Vec3::Z), 0.0, false);
        let once = tangent_spline_path_with_stations(&[free(a), held, free(c)], 0.0).unwrap();
        let twice =
            tangent_spline_path_with_stations(&[free(a), free(a), free(b), held, free(c)], 0.0)
                .unwrap();
        assert_eq!(once.spans, twice.spans);
        let [start, middle, end] = once.anchor_stations[..] else {
            panic!("{:?}", once.anchor_stations)
        };
        assert_eq!(twice.anchor_stations, [start, start, middle, middle, end]);
        assert!(middle > a.dist(b) && middle < end);
        assert!(tangent_spline_path_with_stations(&[free(a), free(a)], 0.0).is_err());
    }

    #[test]
    fn branch_tangent_identifies_trunk_and_symmetric_y_splits() {
        let t_split = [
            BranchIncident {
                dir_out: Vec3::X * -1.0,
                weight: 40.0,
            },
            BranchIncident {
                dir_out: Vec3::X,
                weight: 30.0,
            },
            BranchIncident {
                dir_out: Vec3::Y,
                weight: 12.0,
            },
        ];
        let trunk = branch_tangent(&t_split).unwrap();
        assert!(trunk.dot(Vec3::X) > 1.0 - 1e-9);
        assert!(align_branch_tangent(trunk, v(20.0, 10.0, 0.0), None).dot(Vec3::X) > 0.99);
        assert!(align_branch_tangent(trunk, v(-20.0, 10.0, 0.0), None).dot(Vec3::X) < -0.99);

        // Degree-2 sharp 90° corner stays unclamped.
        let elbow = [
            BranchIncident {
                dir_out: Vec3::X * -1.0,
                weight: 16.0,
            },
            BranchIncident {
                dir_out: Vec3::Y,
                weight: 16.0,
            },
        ];
        assert!(branch_tangent(&elbow).is_none());
    }
}
