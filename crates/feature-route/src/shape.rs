//! The shape a cable of a given length takes through its anchors: the curve of least bending
//! energy that passes through every anchor, keeps each held length, and leaves an anchor along
//! its direction where one is given. A tie holds the length of the spans on either side of it;
//! a sliding anchor (a ring or guide) lets length move between its two spans, holding only their
//! sum. The cable is an inextensible elastic rod without twist, optionally under gravity
//! with [`solve_live`]. Its shape is
//! a discrete elastica, solved by Newton's method on the segments' unit directions with the
//! spans' closures and any active normal contacts as constraints. Seeded from a nearby pose it follows
//! the same branch (a loop stays on the side it was on), so a motion study reads one cable.
//!
//! What the shape is then checked for: its tightest bends against the cable's minimum radius,
//! and parts of it that come nearer each other than the cable's diameter (self-contact).

use cad_geom::arc_fit::biarc;
use cad_geom::det::DetMath;
use cad_geom::elastica::{self, Pair, tangent_basis, taut_tol};
pub use cad_geom::path::PathSpan;
pub use cad_geom::rigid::Rigid3;
use cad_geom::vector::{EFF_ZERO_SQ, angle_between, unit_ortho_vectors};
use cad_values::Vec3;
use solidcraft_math::Vec3Geom;

mod live;
pub use live::{LiveError, LiveFailure, LiveOptions, LiveShape, LiveWorkspace, SolverStats, SpanDiagnostics, solve_live, solve_live_with};

/// How far the cable turns between two points the swept arcs pass through, radians: the finest
/// the fitted arcs resolve a solved centreline for sweeping. Exact arcs sweep to tori, which
/// hold for any bend wider than the cable's radius; a spline's swept control net folds back on
/// the inside of a bend several times wider. The Cable feature's body and a route check's
/// overlap analysis both read this, so one solved cable is swept the same way wherever its
/// body is asked for. See [`Shape::arcs`].
pub const SWEEP_ARC_TURN: f64 = 0.2;

/// How an anchor holds the cable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// A tie or clamp: the cable cannot slide through, so each span keeps its own length.
    Tied,
    /// A ring or guide: the cable slides through, so its two spans keep only their sum.
    Sliding,
}

/// One anchor of a route at a pose, in world coordinates.
#[derive(Clone, Copy, Debug)]
pub struct ShapeAnchor {
    pub point: Vec3,
    pub hold: Hold,
    /// The direction of travel the cable must have at the anchor, going from the route's first
    /// anchor towards its last (a gland's or clip's axis). Any length above 0.
    pub direction: Option<Vec3>,
}

/// How finely and how long the shape is solved.
#[derive(Clone, Copy, Debug)]
pub struct ShapeOptions {
    /// Segments for the whole route, shared out by length, at least 4 a span; at most
    /// [`MAX_SEGMENTS`].
    pub segments: usize,
    /// Newton steps before the solve gives up.
    pub max_iterations: usize,
    /// Retained for compatibility. The solver now removes free spin exactly.
    pub chord_spin_damping: bool,
    /// The frame to solve in, usually the first anchor's part: where the solve has to pick a
    /// side the anchors leave open (the first bow of a slack span, a sideways turn), it picks
    /// it in this frame, so a cable moved with its parts keeps its shape. `None`: the world's.
    pub frame: Option<Rigid3>,
}

/// `anchors` moved by `m`.
fn moved_anchors(anchors: &[ShapeAnchor], m: &Rigid3) -> Vec<ShapeAnchor> {
    anchors.iter().map(|a| ShapeAnchor { point: m.point(a.point), hold: a.hold, direction: a.direction.map(|d| m.vector(d)) }).collect()
}

/// `shape` moved by `m`.
fn moved_shape(shape: &Shape, m: &Rigid3) -> Shape {
    let spans = shape
        .spans
        .iter()
        .map(|s| SpanShape {
            length_mm: s.length_mm,
            force: m.vector(s.force),
            points: s.points.iter().map(|p| m.point(*p)).collect(),
            tangents: s.tangents.iter().map(|t| m.vector(*t)).collect(),
        })
        .collect();
    Shape { spans, energy: shape.energy, iterations: shape.iterations, taut: shape.taut }
}

/// `wall` moved by `m`.
fn moved_wall(wall: &Wall, m: &Rigid3) -> Wall {
    match *wall {
        Wall::Plane { point, normal } => Wall::Plane { point: m.point(point), normal: m.vector(normal) },
        Wall::Cylinder { origin, axis, radius } => Wall::Cylinder { origin: m.point(origin), axis: m.vector(axis), radius },
    }
}

/// `guide` moved by `m`.
fn moved_guide(guide: &GuideProfile, m: &Rigid3) -> GuideProfile {
    GuideProfile { join: m.point(guide.join), along: m.vector(guide.along), centre: m.point(guide.centre), radius: guide.radius }
}

/// The most segments [`ShapeOptions::segments`] may ask for.
pub const MAX_SEGMENTS: usize = 1024;

impl Default for ShapeOptions {
    fn default() -> Self {
        Self { segments: 160, max_iterations: 200, chord_spin_damping: false, frame: None }
    }
}

/// One span of a solved shape: from its anchor to the next one.
#[derive(Clone, Debug)]
pub struct SpanShape {
    /// The cable's length on the span, mm.
    pub length_mm: f64,
    /// The centreline, from the span's first anchor to its last, one point a segment end.
    pub points: Vec<Vec3>,
    /// Each segment's unit direction (a seed for the next pose).
    tangents: Vec<Vec3>,
    // Closure force in the same frame as the directions.
    force: Vec3,
}

impl SpanShape {
    /// A span of `length_mm` along `points`, one a segment end, its tangents the segments' unit
    /// directions: the shape a saved centreline stands up as, to seed a solve from. `None`
    /// where two points a segment apart coincide, or fewer than two points are given.
    pub fn from_points(length_mm: f64, points: Vec<Vec3>) -> Option<SpanShape> {
        let tangents = points.windows(2).map(|pair| unit_direction(pair[1] - pair[0])).collect::<Option<Vec<_>>>()?;
        (points.len() >= 2 && points.len() == tangents.len() + 1).then_some(SpanShape { length_mm, points, tangents, force: Vec3::ZERO })
    }

    /// Whether the span lies straight between its anchors: its length their distance.
    fn pulled_straight(&self) -> bool {
        match (self.points.first(), self.points.last()) {
            (Some(&a), Some(&b)) => self.length_mm - (b - a).len() <= taut_tol(self.length_mm),
            _ => false,
        }
    }
}

/// A bend of the solved shape: where the centreline turns at a point between two segments.
#[derive(Clone, Copy, Debug)]
pub struct Bend {
    pub span: usize,
    /// The point's place in the span's `points`.
    pub node: usize,
    pub at: Vec3,
    pub radius_mm: f64,
}

/// Two parts of a shape that come nearer each other than the cable's diameter, though they are
/// further apart along the cable than a bend at that diameter could bring them.
#[derive(Clone, Copy, Debug)]
pub struct Contact {
    /// Each segment as (span, segment).
    pub first: (usize, usize),
    pub second: (usize, usize),
    /// Centreline to centreline, mm: the cable touches itself below its diameter.
    pub distance_mm: f64,
    pub at: Vec3,
}

/// A cable's shape at one pose.
#[derive(Clone, Debug)]
pub struct Shape {
    pub spans: Vec<SpanShape>,
    /// The bending energy, Σ|Δt|²/h over the turns (mm⁻¹): 0 for a straight cable.
    pub energy: f64,
    pub iterations: usize,
    /// Some held length equals its anchors' distance: those spans are pulled straight, and
    /// their anchors' directions cannot be met.
    pub taut: bool,
}

/// Why no shape was found.
#[derive(Clone, Debug, PartialEq)]
pub enum ShapeError {
    /// The anchors, lengths or options are not usable; the reason.
    Invalid(&'static str),
    /// The cable is too short: the anchors of spans `first..=last` (one span, or a run joined
    /// by sliding anchors) are further apart, span by span, than the length they hold.
    TooShort { first: usize, last: usize, deficit_mm: f64 },
    /// Newton's method did not settle within its steps: the steps taken and how far the spans'
    /// ends still miss their anchors, mm.
    Unsettled { iterations: usize, residual_mm: f64 },
    /// Span `span` is pulled straight, so the cable cannot leave anchor `anchor` (one of the
    /// span's two) along that anchor's direction: it needs more length to turn there.
    Straightened { span: usize, anchor: usize },
}

/// Circular arcs (and lines where straight) through `points`, leaving each along its
/// `directions` entry (unit): a biarc between each pair ([`cad_geom::arc_fit::biarc`]). Points
/// that coincide are skipped. `None` where a pair's directions are alike and lead away from the
/// next point (no biarc joins them).
pub fn biarcs(points: &[Vec3], directions: &[Vec3]) -> Option<Vec<PathSpan>> {
    let mut out = Vec::new();
    for (p, t) in points.windows(2).zip(directions.windows(2)) {
        if !((p[1] - p[0]).len() > 0.0) {
            continue;
        }
        out.extend(biarc(p[0], t[0], p[1], t[1])?);
    }
    Some(out)
}

/// A direction given at an anchor (a clip's axis) as a unit vector; `None` for one of no
/// length or not finite.
pub fn unit_direction(d: Vec3) -> Option<Vec3> {
    d.normalized().filter(|u| u.is_finite())
}

impl Shape {
    /// The whole centreline, from the first anchor to the last.
    pub fn points(&self) -> Vec<Vec3> {
        let mut out: Vec<Vec3> = Vec::new();
        for span in &self.spans {
            let skip = usize::from(!out.is_empty());
            out.extend(span.points.iter().skip(skip).copied());
        }
        out
    }

    /// The centreline as circular arcs and lines, tangent to one another, for a sweep. Points
    /// are kept where the cable has turned `turn` radians since the last (and at each anchor); a
    /// stretch between two that turns less than a fifth of that is a line, and the others are
    /// biarcs ([`biarcs`]), leaving each point along the cable (along the line, beside one). A
    /// sweep along exact arcs holds for any bend wider than the cable's radius, where a spline's
    /// control net folds back sooner; and no arc is so nearly straight that its torus is beyond
    /// the kernel's precision. Lines of no length (a span of none) are left out. `None` when
    /// the turn between two points is too great for a biarc ([`biarcs`]).
    pub fn arcs(&self, turn: f64) -> Option<Vec<PathSpan>> {
        let turn = if turn > 0.0 { turn } else { 0.05 };
        let points = self.points();
        let segments: Vec<Vec3> = self.spans.iter().flat_map(|span| span.tangents.iter().copied()).collect();
        let turn_at = |k: usize| match (k.checked_sub(1).and_then(|b| segments.get(b)), segments.get(k)) {
            (Some(b), Some(a)) => angle_between((*b).into(), (*a).into(), EFF_ZERO_SQ).unwrap_or(0.0),
            _ => 0.0,
        };
        // The kept nodes, and the turn from each to the next.
        let mut kept: Vec<usize> = vec![0];
        let mut turned: Vec<f64> = Vec::new();
        let mut offset = 0;
        let mut since = 0.0;
        for span in &self.spans {
            let n = span.tangents.len();
            for j in 1..=n {
                let k = offset + j;
                // The turn at k is between the segments either side of it: up to k, the turn at
                // the nodes before.
                since += turn_at(k - 1).min(std::f64::consts::PI) * f64::from(u8::from(k > 1));
                if j == n || since >= turn {
                    // A stretch that ends at an anchor holds at least two segments, as the first
                    // one from an anchor does. Over one segment its chord is the anchor's
                    // segment, which the solve holds along the anchor's direction, while the
                    // point before leaves half way round its bend: the biarc between them bends
                    // past the chord and back (an S), tighter than the cable anywhere. That
                    // point is dropped, and the stretch before runs on to the anchor.
                    if j == n && j > 1 && kept.last() == Some(&(k - 1)) {
                        kept.pop();
                        since += turned.pop().unwrap_or(0.0);
                    }
                    kept.push(k);
                    turned.push(since);
                    since = 0.0;
                }
            }
            offset += n;
        }
        let straight: Vec<bool> = turned.iter().map(|t| *t < 0.2 * turn).collect();
        let mut at = Vec::with_capacity(kept.len());
        let mut directions = Vec::with_capacity(kept.len());
        for (i, &k) in kept.iter().enumerate() {
            let Some(&p) = points.get(k) else { continue };
            let chord = |a: usize, b: usize| match (kept.get(a).and_then(|&x| points.get(x)), kept.get(b).and_then(|&x| points.get(x))) {
                (Some(&pa), Some(&pb)) => unit_direction(pb - pa),
                _ => None,
            };
            // Beside a line: the line's direction, so the arcs either side meet it tangent.
            let along_line = if i > 0 && straight.get(i - 1).copied().unwrap_or(false) {
                chord(i - 1, i)
            } else if straight.get(i).copied().unwrap_or(false) {
                chord(i, i + 1)
            } else {
                None
            };
            let before = k.checked_sub(1).and_then(|b| segments.get(b)).copied();
            let after = segments.get(k).copied();
            let along_cable = match (before, after) {
                (Some(b), Some(a)) => unit_direction(b + a).or(Some(a)),
                (Some(d), None) | (None, Some(d)) => Some(d),
                (None, None) => None,
            };
            if let Some(d) = along_line.or(along_cable) {
                at.push(p);
                directions.push(d);
            }
        }
        let mut out = Vec::new();
        for (i, (p, d)) in at.windows(2).zip(directions.windows(2)).enumerate() {
            if straight.get(i).copied().unwrap_or(false) {
                if (p[1] - p[0]).len() > 0.0 {
                    out.push(PathSpan::Line { a: p[0], b: p[1] });
                }
            } else {
                out.extend(biarcs(p, d)?);
            }
        }
        Some(out)
    }

    /// The cable's length, mm.
    pub fn length_mm(&self) -> f64 {
        self.spans.iter().map(|s| s.length_mm).sum()
    }

    /// Three-point circumradii in route order, including shared eyes.
    pub fn bends(&self) -> Vec<Bend> {
        let mut out = Vec::new();
        self.visit_bends(|b| out.push(b));
        out
    }

    fn visit_bends(&self, mut visit: impl FnMut(Bend)) {
        let mut previous = None;
        for (span, s) in self.spans.iter().enumerate() {
            if s.length_mm <= 0.0 {
                continue;
            }
            for (node, pair) in s.points.windows(2).enumerate() {
                let chord = pair[1] - pair[0];
                if let Some(before) = previous
                    && (node == 0 || s.tangents.get(node) != s.tangents.get(node - 1))
                    && let Some(radius_mm) = elastica::radius(before, chord)
                {
                    visit(Bend { span, node, at: pair[0], radius_mm });
                }
                previous = Some(chord);
            }
        }
    }

    /// The tightest bend, if the cable bends at all.
    pub fn tightest(&self) -> Option<Bend> {
        self.bends().into_iter().min_by(|a, b| a.radius_mm.total_cmp(&b.radius_mm))
    }

    /// The bends tighter than `radius`, in route order.
    pub fn bends_tighter_than(&self, radius: f64) -> Vec<Bend> {
        self.bends().into_iter().filter(|b| b.radius_mm < radius).collect()
    }

    /// The nearest approach of two parts of the cable that are more than two diameters apart
    /// along it, if their centrelines come nearer than `diameter`. Parts closer along the cable
    /// than that are neighbours on a bend, not a contact: a bend no tighter than the diameter
    /// keeps them at least 1.6 diameters apart.
    pub fn closest_contact(&self, diameter: f64) -> Option<Contact> {
        if !diameter.is_finite() || diameter <= 0.0 {
            return None;
        }
        let mut segments = Vec::new();
        let mut along = 0.0;
        for (s, span) in self.spans.iter().enumerate() {
            for (i, pair) in span.points.windows(2).enumerate() {
                segments.push(((s, i), pair[0], pair[1], along));
                along += (pair[1] - pair[0]).len();
            }
        }
        let mut best: Option<Contact> = None;
        for (k, m) in near_pairs(&segments, diameter) {
            let (first, a0, a1, sa) = segments[k];
            let (second, b0, b1, sb) = segments[m];
            if sb + (b1 - b0).len() - sa <= 2.0 * diameter {
                continue;
            }
            #[cfg(test)]
            PREDICATE_CALLS.with(|c| c.set(c.get() + 1));
            let (distance, at) = segment_distance(a0, a1, b0, b1, 2.0 * diameter - (sb - sa));
            if distance < diameter && best.as_ref().is_none_or(|c| distance < c.distance_mm) {
                best = Some(Contact { first, second, distance_mm: distance, at });
            }
        }
        best
    }
}

#[cfg(test)]
thread_local!(static PREDICATE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// The pairs `(k, m)`, `k < m`, in that order, whose segments' boxes lie within `reach` of each
/// other on all three axes (a pair of segments nearer than `reach` always does): the only pairs
/// [`Shape::closest_contact`] need test. Every pair when a coordinate is not finite or huge.
fn near_pairs(segments: &[((usize, usize), Vec3, Vec3, f64)], reach: f64) -> Vec<(usize, usize)> {
    let n = segments.len();
    let boxes: Vec<([f64; 3], [f64; 3])> =
        segments.iter().map(|&(_, a, b, _)| ([a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)], [a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)])).collect();
    let size = boxes.iter().flat_map(|(lo, hi)| lo.iter().chain(hi)).fold(reach, |m, v| m.max(v.abs()));
    if !(size < 1e150) || segments.iter().any(|s| !s.1.is_finite() || !s.2.is_finite()) {
        return (0..n).flat_map(|k| (k + 1..n).map(move |m| (k, m))).collect();
    }
    let pad = reach + 1e-9 * (1.0 + size);
    let extent = |a: usize| boxes.iter().fold((f64::MAX, f64::MIN), |(l, h), (lo, hi)| (l.min(lo[a]), h.max(hi[a])));
    let axis = (0..3).max_by(|&a, &b| (extent(a).1 - extent(a).0).total_cmp(&(extent(b).1 - extent(b).0))).unwrap_or(0);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&i, &j| boxes[i].0[axis].total_cmp(&boxes[j].0[axis]));
    let mut pairs = Vec::new();
    for (p, &i) in order.iter().enumerate() {
        for &j in &order[p + 1..] {
            if boxes[j].0[axis] > boxes[i].1[axis] + pad {
                break;
            }
            if (0..3).all(|a| boxes[j].0[a] <= boxes[i].1[a] + pad && boxes[i].0[a] <= boxes[j].1[a] + pad) {
                pairs.push((i.min(j), i.max(j)));
            }
        }
    }
    pairs.sort_unstable();
    pairs
}

/// Lengths for each span of a cable cut to `cut`, laid through `points` at the pose it was
/// installed in: each span its anchors' distance, and the spare length shared out in proportion
/// to those distances. `None` for fewer than two points, a point that is not finite, or a cut
/// shorter than the anchors' polyline.
pub fn lengths_for_cut(points: &[Vec3], cut: f64) -> Option<Vec<f64>> {
    if points.len() < 2 || points.iter().any(|p| !p.is_finite()) || !cut.is_finite() {
        return None;
    }
    let chords: Vec<f64> = points.windows(2).map(|p| (p[1] - p[0]).len()).collect();
    let total: f64 = chords.iter().sum();
    if cut < total {
        return None;
    }
    let spare = cut - total;
    if total == 0.0 {
        let share = cut / chords.len() as f64;
        return Some(vec![share; chords.len()]);
    }
    Some(chords.iter().map(|c| c + spare * c / total).collect())
}

/// A plane or cylinder. The permitted side has non-negative clearance.
pub use cad_geom::lean_geom::LeanWall as Wall;
use cad_geom::lean_geom::{GuideProfile, cyl_basis, normal_share, tangent_shares};

/// A shape solved leaning on a wall, and where the cable touches it.
#[derive(Clone, Debug)]
pub struct WallShape {
    pub shape: Shape,
    /// The touch or supported stretch, or `None` if the cable stands clear.
    pub contact: Option<WallContact>,
}

/// Where a solved cable leans on its wall. A loaded contact follows the solved
/// nodes. A taut span can touch between them without changing the solution.
#[derive(Clone, Copy, Debug)]
pub struct WallContact {
    /// First span of the contact.
    pub span: usize,
    /// Node at or immediately before the start, in the first span.
    pub first: usize,
    /// Node at or immediately after the end, in the last span.
    pub last: usize,
    straight: Option<StraightRun>,
}

/// Fractions of the first and last taut spans. Intervening spans lie on the surface.
#[derive(Clone, Copy, Debug)]
struct StraightRun {
    start: f64,
    end_span: usize,
    end: f64,
}

impl WallContact {
    fn nodes(span: usize, first: usize, last: usize) -> Self {
        Self { span, first, last, straight: None }
    }

    /// Actual contact endpoints, without moving stations used by bends and sweeps.
    pub fn endpoints(&self, shape: &Shape) -> Option<(Vec3, Vec3)> {
        let p = &shape.spans.get(self.span)?.points;
        if let Some(run) = self.straight {
            let q = &shape.spans.get(run.end_span)?.points;
            return Some((p.first()?.lerp(*p.last()?, run.start), q.first()?.lerp(*q.last()?, run.end)));
        }
        Some((*p.get(self.first)?, *p.get(self.last)?))
    }

    /// A turn at a shared eye belongs to node zero of the following span.
    pub fn includes(&self, bend: &Bend) -> bool {
        if let Some(run) = self.straight {
            return bend.node == 0 && (self.span + usize::from(run.start > 0.0)..=run.end_span + usize::from(run.end == 1.0)).contains(&bend.span);
        }
        bend.span == self.span && (self.first..=self.last).contains(&bend.node)
    }

    /// Halfway along the contact, on the wall rather than inside its chords.
    pub fn midpoint(&self, shape: &Shape, wall: &Wall) -> Option<Vec3> {
        self.midpoint_on(shape, Support::Wall(*wall))
    }

    /// A straight span may touch between stations. A bent stretch has equal
    /// steps; put the middle of its middle chord back on the support.
    pub fn midpoint_on(&self, shape: &Shape, support: Support) -> Option<Vec3> {
        if let Some(r) = self.straight {
            let (from, to) = self.endpoints(shape)?;
            if r.end_span == self.span {
                return Some((from + to) * 0.5);
            }
            let spans = shape.spans.get(self.span..=r.end_span)?;
            let mut remaining =
                (spans.iter().map(|s| s.length_mm).sum::<f64>() - r.start * spans.first()?.length_mm - (1.0 - r.end) * spans.last()?.length_mm) * 0.5
                    + r.start * spans.first()?.length_mm;
            for sp in spans {
                if remaining <= sp.length_mm && sp.length_mm > 0.0 {
                    return Some(sp.points.first()?.lerp(*sp.points.last()?, remaining / sp.length_mm));
                }
                remaining -= sp.length_mm;
            }
            return Some(to);
        }
        let run = shape.spans.get(self.span)?.points.get(self.first..=self.last)?;
        let mid = run.len() / 2;
        let right = *run.get(mid)?;
        if !run.len().is_multiple_of(2) {
            return Some(right);
        }
        let p = (*run.get(mid.checked_sub(1)?)? + right) * 0.5;
        let wall = canonical_wall(&support.at(p)).ok()?;
        Some(p - wall.outward(p)? * wall.clearance(p))
    }
}

/// Why a solve leaning on a wall has no answer.
#[derive(Clone, Debug, PartialEq)]
pub enum WallError {
    /// The free solve itself failed: its reason.
    Free(ShapeError),
    /// The anchors are reachable, but the shortest path around the guide
    /// exceeds the material held between them, even allowing for sliding.
    GuideTooShort { first: usize, last: usize, deficit_mm: f64 },
    /// The wall cannot be held as asked: the reason. A cable that would cross the wall at
    /// more than one place at once, or lean on a span pulled straight, is not solved here —
    /// and never silently reported as clear.
    Unsupported(&'static str),
    /// The solve leaning on the wall did not settle: how far it still missed.
    Unsettled { iterations: usize, residual_mm: f64 },
}

/// Solve the cable's shape lying along a guide: a straight support meeting a corner's arc,
/// the fixed-cut reference's own case. The eyes constrain position only; the same material
/// length runs from one to the other; the reply says whether the cable lies along the guide
/// (and the stretch it takes, from where it first rests to where it leaves) or falls short,
/// and by how much - the geometric length budget, never a guess.
///
/// # Errors
///
/// [`WallError::Free`] where the free solve itself fails; [`WallError::Unsupported`] where
/// the guide's geometry is unusable or no resting interval fits the given length.
/// [`WallError::GuideTooShort`] when the guide itself proves a length deficit.
pub fn shape_along_guide(
    anchors: &[ShapeAnchor],
    lengths: &[f64],
    seed: Option<&Shape>,
    profile: GuideProfile,
    options: ShapeOptions,
) -> Result<WallShape, WallError> {
    if !(profile.radius.is_finite() && profile.radius > 0.0) {
        return Err(WallError::Unsupported("a guide's corner radius must be a finite mm above 0"));
    }
    if !profile.is_valid() {
        return Err(WallError::Unsupported("the guide needs a unit tangent and a perpendicular corner radius"));
    }
    if let Some(frame) = options.frame.filter(|f| *f != Rigid3::IDENTITY) {
        let back = frame.inverse();
        let seed = seed.map(|s| moved_shape(s, &back));
        let local = ShapeOptions { frame: None, ..options };
        let solved = shape_along_guide(&moved_anchors(anchors, &back), lengths, seed.as_ref(), moved_guide(&profile, &back), local)?;
        return Ok(WallShape { shape: moved_shape(&solved.shape, &frame), contact: solved.contact });
    }
    supported(anchors, lengths, seed, Support::Guide(profile), options)
}

/// Solve the cable's shape through `anchors`, holding `lengths` (one a span; across a sliding
/// anchor only the sum of its spans is held). `seed`, the shape at a nearby pose of the same
/// route, keeps the solve on its branch.
///
/// # Errors
///
/// [`ShapeError::Invalid`] for fewer than two anchors, a length or point that is not finite, a
/// direction of no length, or a length count that is not one a span; [`ShapeError::TooShort`]
/// where a held length is shorter than its anchors' distance; [`ShapeError::Unsettled`] when
/// Newton's method does not settle.
pub fn shape(anchors: &[ShapeAnchor], lengths: &[f64], seed: Option<&Shape>, options: ShapeOptions) -> Result<Shape, ShapeError> {
    if let Some(frame) = options.frame.filter(|f| *f != Rigid3::IDENTITY) {
        let back = frame.inverse();
        let seed = seed.map(|s| moved_shape(s, &back));
        let solved = shape(&moved_anchors(anchors, &back), lengths, seed.as_ref(), ShapeOptions { frame: None, ..options })?;
        return Ok(moved_shape(&solved, &frame));
    }
    solve_route(anchors, lengths, seed, |ls, from| tied(anchors, ls, from, options, None).map(|x| x.0), |sh| sh.energy)
}

/// Sliding guides redistribute length using the same constrained solve and
/// objective as a fully tied route, including the weight of each span.
fn solve_route<E: From<ShapeError>>(
    anchors: &[ShapeAnchor],
    lengths: &[f64],
    seed: Option<&Shape>,
    mut solve_held: impl FnMut(&[f64], Option<&Shape>) -> Result<Shape, E>,
    objective: impl Fn(&Shape) -> f64,
) -> Result<Shape, E> {
    let spans = anchors.len().saturating_sub(1);
    if anchors.len() < 2 || lengths.len() != spans {
        return Err(ShapeError::Invalid("a route needs two anchors and one length a span").into());
    }
    // Runs of spans joined by sliding anchors, which hold only their sum.
    let mut runs: Vec<Vec<usize>> = Vec::new();
    for (s, anchor) in anchors.iter().enumerate().take(spans) {
        match runs.last_mut() {
            Some(run) if anchor.hold == Hold::Sliding => run.push(s),
            _ => runs.push(vec![s]),
        }
    }
    let runs: Vec<Vec<usize>> = runs.into_iter().filter(|r| r.len() > 1).collect();
    if runs.is_empty() {
        return solve_held(lengths, seed);
    }
    if lengths.iter().any(|l| !l.is_finite()) || anchors.iter().any(|a| !a.point.is_finite()) {
        return Err(ShapeError::Invalid("anchors and lengths must be finite, lengths not below 0").into());
    }
    let chord = |s: usize| (anchors[s + 1].point - anchors[s].point).len();
    // Each run's share: the seed's where it fits the run's sum, else the spare by distance.
    let mut share = lengths.to_vec();
    for run in &runs {
        let held: f64 = run.iter().map(|&s| lengths[s]).sum();
        let reach: f64 = run.iter().map(|&s| chord(s)).sum();
        if reach > held + taut_tol(held) {
            return Err(ShapeError::TooShort { first: run[0], last: run[run.len() - 1], deficit_mm: reach - held }.into());
        }
        let seeded: Option<Vec<f64>> = seed.filter(|sh| sh.spans.len() == spans).map(|sh| run.iter().map(|&s| sh.spans[s].length_mm).collect());
        let fits = |ls: &[f64]| ls.iter().zip(run).all(|(l, &s)| *l >= chord(s));
        let chosen: Vec<f64> = match seeded {
            Some(ls) if fits(&ls) && ls.iter().sum::<f64>() > 0.0 => {
                let sum: f64 = ls.iter().sum();
                let scaled: Vec<f64> = ls.iter().map(|l| l * held / sum).collect();
                if fits(&scaled) { scaled } else { run.iter().map(|&s| chord(s) + (held - reach) * chord(s) / reach.max(1e-300)).collect() }
            }
            _ if fits(&run.iter().map(|&s| lengths[s]).collect::<Vec<_>>()) => run.iter().map(|&s| lengths[s]).collect(),
            _ => run.iter().map(|&s| if reach > 0.0 { chord(s) + (held - reach) * chord(s) / reach } else { held / run.len() as f64 }).collect(),
        };
        for (&s, l) in run.iter().zip(chosen) {
            share[s] = l;
        }
    }
    // Move length between neighbours of a run to minimise the total potential by golden-section search on the pair's split, each trial a solve with the lengths
    // held, seeded with the best shape so far. The energy is smooth in the split, so the search
    // finds the least, a span pulled straight included.
    let mut best = solve_held(&share, seed)?;
    let mut iterations = best.iterations;
    const GOLD: f64 = 0.618_033_988_749_894_8;
    for _sweep in 0..8 {
        let mut moved = false;
        for run in &runs {
            for pair in run.windows(2) {
                let (s, t) = (pair[0], pair[1]);
                let total = share[s] + share[t];
                let (mut lo, mut hi) = (chord(s), total - chord(t));
                if !(hi - lo > taut_tol(total)) {
                    continue;
                }
                let mut trial = |x: f64, from: &Shape, count: &mut usize| -> Option<(f64, Shape)> {
                    let mut ls = share.clone();
                    ls[s] = x;
                    ls[t] = total - x;
                    let sh = solve_held(&ls, Some(from)).ok()?;
                    *count += sh.iterations;
                    Some((x, sh))
                };
                let energy = |sh: &Option<(f64, Shape)>| sh.as_ref().map_or(f64::INFINITY, |(_, sh)| objective(sh));
                let mut x1 = hi - GOLD * (hi - lo);
                let mut x2 = lo + GOLD * (hi - lo);
                let mut f1 = trial(x1, &best, &mut iterations);
                let mut f2 = trial(x2, &best, &mut iterations);
                for _ in 0..40 {
                    if hi - lo <= 1e-5 * total.max(1.0) {
                        break;
                    }
                    if energy(&f1) <= energy(&f2) {
                        hi = x2;
                        x2 = x1;
                        f2 = f1;
                        x1 = hi - GOLD * (hi - lo);
                        let from = f2.as_ref().map_or(&best, |(_, sh)| sh);
                        f1 = trial(x1, from, &mut iterations);
                    } else {
                        lo = x1;
                        x1 = x2;
                        f1 = f2;
                        x2 = lo + GOLD * (hi - lo);
                        let from = f1.as_ref().map_or(&best, |(_, sh)| sh);
                        f2 = trial(x2, from, &mut iterations);
                    }
                }
                // The ends: a span pulled straight.
                let ends = [chord(s), total - chord(t)].map(|x| trial(x, &best, &mut iterations));
                let found = [f1, f2].into_iter().chain(ends).flatten().min_by(|a, b| objective(&a.1).total_cmp(&objective(&b.1)));
                if let Some((x, found)) = found
                    && objective(&found) < objective(&best) - 1e-12 * (objective(&best).abs() + 1e-12)
                {
                    share[s] = x;
                    share[t] = total - x;
                    best = found;
                    moved = true;
                }
            }
        }
        if !moved {
            break;
        }
    }
    best.iterations = iterations;
    Ok(best)
}

/// The single support at a pose, offset to the cable's centreline.
#[derive(Clone, Copy, Debug)]
pub enum Support {
    Wall(Wall),
    Guide(GuideProfile),
}

impl Support {
    fn at(self, p: Vec3) -> Wall {
        match self {
            Self::Wall(wall) => wall,
            Self::Guide(profile) => profile.wall_at(p),
        }
    }

    fn clearance(self, p: Vec3) -> f64 {
        self.at(p).clearance(p)
    }

    fn segment_clears(self, a: Vec3, b: Vec3, tol: f64) -> bool {
        match self {
            Self::Wall(wall) => wall.segment_clearance(a, b) >= -tol,
            Self::Guide(profile) => profile.segment_clears(a, b, -tol),
        }
    }
}

/// The clearance cap is a backstop, not a budget the solver can spend on a bend.
const ARC_TOL: f64 = 0.05;
const NO_STRETCH: &str = "the cable would take the wall along a stretch the hold cannot keep";
const NO_LANDING: &str = "no resting interval was found on the guide that fits the cable length";

/// The length split at a sliding eye is the only search parameter. Every
/// evaluation solves the *whole* cable, with the eye at its specified position.
fn golden_least(mut lo: f64, mut hi: f64, tol: f64, steps: usize, mut f: impl FnMut(f64) -> f64) -> (f64, f64) {
    const GOLD: f64 = 0.618_033_988_749_894_8;
    let (mut x1, mut x2) = (hi - GOLD * (hi - lo), lo + GOLD * (hi - lo));
    let (mut f1, mut f2) = (f(x1), f(x2));
    for _ in 0..steps {
        if hi - lo <= tol {
            break;
        }
        if f1 <= f2 {
            hi = x2;
            (x2, f2) = (x1, f1);
            x1 = hi - GOLD * (hi - lo);
            f1 = f(x1);
        } else {
            lo = x1;
            (x1, f1) = (x2, f2);
            x2 = lo + GOLD * (hi - lo);
            f2 = f(x2);
        }
    }
    if f1 <= f2 { (x1, f1) } else { (x2, f2) }
}

/// Solve one active set. Only true anchor directions are fixed. With one
/// closure per span and only normal reactions, the force across a held node
/// changes by λ n, so both tangential components agree at each lift-off. No
/// extra tangent row can supply an unreported couple or a pulling reaction.
fn tied(
    anchors: &[ShapeAnchor],
    lengths: &[f64],
    seed: Option<&Shape>,
    options: ShapeOptions,
    wall: Option<(Support, WallOn)>,
) -> Result<(Shape, Vec<f64>), ShapeError> {
    let problem = Problem::new(anchors, lengths, seed, options, wall)?;
    let mut state = problem.start(seed);
    let iterations = problem.solve(&mut state, options.max_iterations)?;
    Ok((problem.shape(&state, iterations), state.reaction))
}

fn deepest_crossing(shape: &Shape, surface: Support) -> Option<(usize, usize, f64)> {
    shape
        .spans
        .iter()
        .enumerate()
        .flat_map(|(span, s)| {
            s.points.iter().enumerate().skip(1).take(s.points.len().saturating_sub(2)).map(move |(node, p)| (span, node, surface.clearance(*p)))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
}

/// A shallow corner crossing can lie entirely between nodes. Start the same
/// active solve at the nearer interior node; this is not a clearance waiver.
fn active_crossing(shape: &Shape, surface: Support, tol: f64) -> Option<(usize, usize)> {
    if let Some((s, k, _)) = deepest_crossing(shape, surface).filter(|x| x.2 < -tol) {
        return Some((s, k));
    }
    if let Support::Guide(_) = surface {
        for (s, sp) in shape.spans.iter().enumerate().filter(|(_, sp)| !sp.pulled_straight()) {
            for (i, pair) in sp.points.windows(2).enumerate() {
                if !surface.segment_clears(pair[0], pair[1], tol) {
                    let k = i + usize::from(surface.clearance(pair[1]) < surface.clearance(pair[0]));
                    return Some((s, k.max(1).min(sp.tangents.len().checked_sub(1)?)));
                }
            }
        }
    }
    None
}

fn supported(
    anchors: &[ShapeAnchor],
    lengths: &[f64],
    seed: Option<&Shape>,
    surface: Support,
    options: ShapeOptions,
) -> Result<WallShape, WallError> {
    let tol = (1e-9 * cable_scale(lengths)).min(ARC_TOL);
    if anchors.iter().any(|a| surface.clearance(a.point) < -tol) {
        return Err(WallError::Unsupported("the wall passes through an anchor: the clamp is not the cable's to move"));
    }
    // A distant wall must not change the installation, even at a symmetric pose.
    let free = shape(anchors, lengths, seed, options).map_err(WallError::Free)?;
    if let Support::Wall(wall @ Wall::Cylinder { .. }) = surface
        && let Some(prev) = seed.filter(|p| p.spans.len() == free.spans.len())
    {
        for (was, now) in prev.spans.iter().zip(&free.spans) {
            // Close the contour along the two anchor motions. Unloading
            // the cable must not unwind a turn, even if it now stands clear.
            let mut contour = was.points.clone();
            contour.extend(now.points.iter().rev().copied());
            if let Some(p) = contour.first().copied() {
                contour.push(p);
            }
            if wall.wrap_angle(&contour).is_some_and(|a| a.abs() > std::f64::consts::PI) {
                return Err(WallError::Unsupported("the cable cannot keep its wrap on this side of the wall"));
            }
        }
    }
    // The bound is independent of the mesh: a straight span can cut the
    // corner before the very first node. Sliding eyes hold only the sum.
    let reach = |from: Vec3, to: Vec3| match surface {
        Support::Guide(profile) => profile.shortest_path(from, to, tol).map_or_else(|| (to - from).len(), |(length, _)| length),
        _ => (to - from).len(),
    };
    if matches!(surface, Support::Guide(_)) {
        let mut first = 0;
        let mut needed = 0.0;
        for (last, ends) in anchors.windows(2).enumerate() {
            needed += reach(ends[0].point, ends[1].point);
            if ends[1].hold != Hold::Sliding || last + 1 == lengths.len() {
                let held = lengths[first..=last].iter().sum::<f64>();
                if needed > held + tol {
                    return Err(WallError::GuideTooShort { first, last, deficit_mm: needed - held });
                }
                first = last + 1;
                needed = 0.0;
            }
        }
    }
    if active_crossing(&free, surface, tol).is_none() {
        // A zero-reaction graze between uniform stations can disappear
        // when resampling. Re-solve that station on the installed grid
        // if the cable and the support have not moved.
        if matches!(surface, Support::Guide(_))
            && let Some(old) = seed.filter(|s| s.spans.len() == 1 && free.spans.len() == 1)
            && let Some((span, node, gap)) = deepest_crossing(old, surface)
            && gap.abs() <= tol
            && !old.spans[span].pulled_straight()
            && old.spans[span].points.first() == free.spans[span].points.first()
            && old.spans[span].points.last() == free.spans[span].points.last()
            && old.spans[span].length_mm == free.spans[span].length_mm
            && old.spans[span].tangents.len() == free.spans[span].tangents.len()
        {
            let sp = &old.spans[span];
            let h = sp.length_mm / sp.tangents.len() as f64;
            let shift = (sp.points[1] - sp.points[0]).len() * node as f64 - h * node as f64;
            let on = WallOn { span, held: vec![node], shift };
            if shift.abs() < h
                && let Ok((solved, reactions)) = tied(anchors, lengths, seed, options, Some((surface, on)))
                && reactions.iter().all(|&r| r <= 1e-9 / cable_scale(lengths).det_powi(2))
                && touch_slope(&solved.spans[span], node, surface).is_some_and(|(s, _)| s.abs() <= 1e-7)
            {
                return checked(solved, Some(WallContact::nodes(span, node, node)), surface, tol);
            }
        }
        return checked(free, None, surface, tol);
    }
    if let [_, inside @ .., _] = anchors
        && inside.iter().any(|a| a.hold == Hold::Sliding)
    {
        let [a, ring, b] = anchors else {
            return Err(WallError::Unsupported("a lean through a sliding anchor and other interior anchors is not solved yet"));
        };
        let total = lengths.iter().sum::<f64>();
        let lo = reach(a.point, ring.point);
        let hi = total - reach(ring.point, b.point);
        let shared = free.spans.iter().map(|sp| sp.length_mm).collect::<Vec<_>>();
        let mut best = lean(anchors, &shared, free.clone(), surface, options, seed);
        if hi > lo {
            let mut samples = Vec::new();
            let mut trial = |x: f64| {
                let split = [x, total - x];
                let Ok((start, _)) = tied(anchors, &split, Some(&free), options, None) else { return f64::INFINITY };
                let Ok(solved) = lean(anchors, &split, start, surface, options, None) else { return f64::INFINITY };
                let energy = solved.shape.energy;
                samples.push(x);
                if !best.as_ref().is_ok_and(|old| old.shape.energy <= energy) {
                    best = Ok(solved);
                }
                energy
            };
            trial(lo);
            trial(hi);
            let resolution = 1e-5 * total;
            golden_least(lo, hi, resolution, 40, trial);
            // A computed minimum at the edge of a failed trial is not a
            // resting split. Require a resolved bracket or an actual end.
            if let Ok(solution) = &best {
                let x = solution.shape.spans[0].length_mm;
                let bracketed = |dir: f64| samples.iter().any(|&t| (t - x) * dir > 0.0 && (t - x).abs() <= resolution);
                if (x > lo + tol && !bracketed(-1.0)) || (x < hi - tol && !bracketed(1.0)) {
                    return Err(WallError::Unsupported("no resting length split was found through the sliding anchor"));
                }
            }
        }
        if matches!(best, Err(WallError::GuideTooShort { .. } | WallError::Free(ShapeError::TooShort { .. }))) {
            // The deficit of one trial share is not a shortage of the pool.
            return Err(WallError::Unsupported(NO_LANDING));
        }
        return best;
    }
    lean(anchors, lengths, free, surface, options, seed)
}

/// Pins (and clamps along the chord) leave a whole neutral mode: rotating
/// the bow about the chord preserves every length, direction and turn. At a
/// plane, try that rotation before compressing the bow into a higher-energy
/// planar elastica. Only the tangents are a seed; rebuild the points from them.
fn turn_bow(anchors: &[ShapeAnchor], sp: &mut SpanShape, wall: Wall, node: usize) -> Option<()> {
    let ([a, b], Wall::Plane { normal, .. }) = (anchors, wall) else { return None };
    let axis = unit_direction(b.point - a.point)?;
    if anchors.iter().filter_map(|a| a.direction.and_then(unit_direction)).any(|d| (d - axis).len().min((d + axis).len()) > 1e-12) {
        return None;
    }
    let p = sp.points[node];
    let (radial, _) = cyl_basis(a.point, axis, p)?;
    let (up, side) = cyl_basis(Vec3::ZERO, axis, normal)?;
    let height = normal_share(p - a.point, radial);
    let cosine = -wall.clearance(p - radial * height) / (height * normal_share(up, normal));
    if !(-1.0..=1.0).contains(&cosine) {
        return None;
    }
    let sine = (1.0 - cosine * cosine).sqrt().copysign(normal_share(side, radial));
    let turn = minimal_rotation(radial, up * cosine + side * sine);
    for t in &mut sp.tangents {
        *t = turn(*t);
    }
    Some(())
}

/// The free bow `free` moved a little along the plane `wall`, out of its own plane, to one side
/// (`side` 1) or the other (-1): every clamped direction and both ends as they were.
fn slipped_aside(free: &Shape, wall: Wall, side: f64) -> Option<Shape> {
    // The most each direction leans, as a share of its length: a bump of about 3% of the span.
    const LEAN: f64 = 0.1;
    let Wall::Plane { normal, .. } = wall else { return None };
    let mut out = free.clone();
    for sp in out.spans.iter_mut().filter(|sp| !sp.pulled_straight()) {
        let (Some(a), Some(b)) = (sp.points.first(), sp.points.last()) else { continue };
        // Square to the span, in the wall.
        let Ok([_, _, along]) = unit_ortho_vectors(normal.into(), Some((*b - *a).into())) else { continue };
        let along = Vec3::from(along);
        let last = sp.tangents.len().saturating_sub(1).max(1) as f64;
        for (i, t) in sp.tangents.iter_mut().enumerate() {
            let turn = std::f64::consts::TAU * i as f64 / last;
            *t = unit_direction(*t + along * (side * LEAN * turn.det_sin()))?;
        }
    }
    Some(out)
}

/// [`lean_from`] the way the cable came in. A bow pressed flat at its top by a plane can balance
/// there without resting: it would slip aside along the wall, and the solve in the bow's own plane
/// does not settle. It is then tried from a bow already moved a little to either side, and the
/// one that bends less is the answer (#36971).
fn lean(
    anchors: &[ShapeAnchor],
    lengths: &[f64],
    current: Shape,
    surface: Support,
    options: ShapeOptions,
    seed: Option<&Shape>,
) -> Result<WallShape, WallError> {
    let Support::Wall(wall @ Wall::Plane { .. }) = surface else { return lean_from(anchors, lengths, current, surface, options, seed) };
    let first = lean_from(anchors, lengths, current.clone(), surface, options, seed);
    if !matches!(first, Err(WallError::Unsettled { .. })) {
        return first;
    }
    [1.0, -1.0]
        .into_iter()
        .filter_map(|side| lean_from(anchors, lengths, current.clone(), surface, options, Some(&slipped_aside(&current, wall, side)?)).ok())
        // Two sides alike differ by rounding: the first one, at every pose.
        .reduce(|a, b| if b.shape.energy < a.shape.energy * (1.0 - 1e-9) { b } else { a })
        .map_or(first, Ok)
}

/// Active-set Newton on the original mesh. Follow the last settled shape
/// when a node enters or leaves the set: the same set on a new branch need
/// not answer the same way. There is no nested search over fictitious clamps.
fn lean_from(
    anchors: &[ShapeAnchor],
    lengths: &[f64],
    mut current: Shape,
    surface: Support,
    options: ShapeOptions,
    seed: Option<&Shape>,
) -> Result<WallShape, WallError> {
    let tol = (1e-9 * cable_scale(lengths)).min(ARC_TOL);
    let Some((span, node)) = active_crossing(&current, surface, tol) else {
        return checked(current, None, surface, tol);
    };
    let cable = &current.spans[span];
    let mut held = vec![node];
    let mut winding = None;
    // The free solve tells us whether and where to constrain the rod, but
    // can flatten away the side on which it was installed. For the first
    // constrained step transport the original seed, on the same mesh.
    let mut initial = seed
        .filter(|sh| sh.spans.len() == current.spans.len() && sh.spans.iter().zip(&current.spans).all(|(a, b)| a.tangents.len() == b.tangents.len()));
    match surface {
        Support::Wall(wall @ Wall::Cylinder { .. }) => {
            // The other way round a cylinder is not the installed cable. Even
            // without clamped directions the tangent–arc–tangent bound applies.
            if wall.wrap_length(&cable.points).is_some_and(|min| min > cable.length_mm + tol) {
                return Err(WallError::Unsupported("the cable cannot wrap this side of the wall at its held length"));
            }
            winding = wall.wrap_angle(&cable.points);
        }
        Support::Guide(profile) => {
            let a = anchors[span].point;
            let b = anchors[span + 1].point;
            if let Some((min, leg_difference)) = profile.shortest_path(a, b, tol) {
                if min > cable.length_mm + tol {
                    return Err(WallError::GuideTooShort { first: span, last: span, deficit_mm: min - cable.length_mm });
                }
                // Near the taut limit the deepest node of the free bow can be
                // unreachable. Start halfway between the two tangent stations;
                // this is an initial index only, never a prescribed landing.
                let h = cable.length_mm / cable.tangents.len() as f64;
                if cable.length_mm - min < h {
                    let i = ((cable.length_mm + leg_difference) / (2.0 * h)).round() as usize;
                    if i > 0 && i < cable.tangents.len() {
                        held[0] = i;
                    }
                }
            }
        }
        Support::Wall(wall) => {
            if turn_bow(anchors, &mut current.spans[span], wall, node).is_some() {
                initial = None;
                // An isolated graze needs no wall force. Solving for one in the
                // nearly tangent rotational mode can give either sign by rounding.
                // Certify the rotated free equilibrium itself, or use it only as
                // a start for the ordinary active set below.
                let free = Problem::new(anchors, lengths, Some(&current), options, None).map_err(WallError::Free)?;
                if let Some(turned) = free.free_graze(&current, wall, node, tol) {
                    return checked(turned, Some(WallContact::nodes(span, node, node)), surface, tol);
                }
            }
        }
    }
    if current.spans[span].pulled_straight() {
        return Err(WallError::Unsupported("the wall meets a span pulled straight"));
    }
    // A clamp's first step is fixed. No active set can move it.
    let points = &current.spans[span].points;
    if (anchors[span].direction.is_some() && surface.clearance(points[1]) < -tol)
        || (anchors[span + 1].direction.is_some() && surface.clearance(points[points.len() - 2]) < -tol)
    {
        return Err(WallError::Unsupported(if matches!(surface, Support::Guide(_)) { NO_LANDING } else { NO_STRETCH }));
    }
    let pull = 1e-9 / cable_scale(lengths).det_powi(2);
    let mut steps = current.iterations;
    let mut shift = 0.0;
    let mut previous = None;
    let mut tried_pair = None;
    for _ in 0..48 {
        let on = WallOn { span, held: held.clone(), shift };
        let start = initial.take().unwrap_or(&current);
        let (next, reactions) = tied(anchors, lengths, Some(start), options, Some((surface, on))).map_err(|err| match err {
            ShapeError::Unsettled { iterations, residual_mm } => WallError::Unsettled { iterations, residual_mm },
            other => WallError::Free(other),
        })?;
        steps += next.iterations;
        current = next;
        if let Some((idx, _)) = reactions.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).filter(|(_, r)| **r > pull) {
            held.remove(idx);
            if held.is_empty() {
                return Err(WallError::Unsupported("the wall's hold on the cable would pull it onto the wall"));
            }
            continue;
        }
        if let Some((s, k, _)) = deepest_crossing(&current, surface).filter(|x| x.2 < -tol) {
            if s != span {
                return Err(WallError::Unsupported("the cable would take the wall at more than one place at once"));
            }
            let Err(idx) = held.binary_search(&k) else { return Err(WallError::Unsupported(NO_STRETCH)) };
            held.insert(idx, k);
            shift = 0.0;
            previous = None;
            continue;
        }
        if let (Some(before), Support::Wall(wall)) = (winding, surface)
            && !wall.wrap_angle(&current.spans[span].points).is_some_and(|after| (after - before).abs() < std::f64::consts::PI)
        {
            return Err(WallError::Unsupported("the cable cannot keep its wrap on this side of the wall"));
        }
        // At a single rounded support the exact touch generally falls
        // *between* mesh stations. Move the station until the two arms
        // meet tangentially, re-solving the full rod after every move.
        // This moves no anchor and introduces no extra force or couple.
        if let [k] = held.as_slice()
            && let Some((slope, rate)) = touch_slope(&current.spans[span], *k, surface)
            && slope.abs() > 1e-7
            && rate > 0.0
        {
            let h = current.spans[span].length_mm / current.spans[span].tangents.len() as f64;
            // Start locally. Subsequent secants include the change in
            // direction of both free arms as the station moves.
            let change = previous.map(|(x, y): (f64, f64)| (slope - y) / (shift - x)).filter(|r| *r > 0.0).unwrap_or(rate);
            let limit = if previous.is_some() { 0.5 * h } else { 0.1 * h };
            previous = Some((shift, slope));
            let mut step = -slope / change;
            // The adjacent arc supplies a rate, but the normal does not
            // turn on the flat. If heading for the join, try it first.
            if let Support::Guide(g) = surface {
                let sp = &current.spans[span];
                let u = g.param(sp.points[*k]);
                let to_join = u.clamp(0.0, std::f64::consts::FRAC_PI_2 * g.radius) - u;
                let speed = normal_share(sp.tangents[if step > 0.0 { *k } else { *k - 1 }], g.tangent(u));
                if step * speed * to_join > 0.0 && (step * speed).abs() < to_join.abs() {
                    step = to_join / speed;
                }
            }
            shift += step.clamp(-limit, limit);
            if shift.abs() >= h {
                return Err(WallError::Unsupported(NO_STRETCH));
            }
            continue;
        }
        current.iterations = steps;
        let contact = WallContact::nodes(span, held[0], held[held.len() - 1]);
        // Two adjacent stations can bracket one rounded touch, not a wrap.
        // Keep a resolved arc. Otherwise interpolate the zero of the gap
        // slope and solve again with the nearer station there. A repeat of
        // the same pair on the unshifted grid would only cycle.
        if matches!(surface, Support::Guide(_))
            && let &[i, j] = held.as_slice()
            && j == i + 1
            && tried_pair != Some(i)
            && let Some((a, da)) = touch_slope(&current.spans[span], i, surface)
            && let Some((b, db)) = touch_slope(&current.spans[span], j, surface)
            && a < 0.0
            && b > 0.0
            && da > 0.0
            && db > 0.0
        {
            if let Ok(arc) = checked(current.clone(), Some(contact), surface, tol) {
                return Ok(arc);
            }
            tried_pair = Some(i);
            let h = current.spans[span].length_mm / current.spans[span].tangents.len() as f64;
            let t = a / (a - b);
            shift = h * (t - t.round());
            held.remove(usize::from(t < 0.5));
            continue;
        }
        return checked(current, Some(contact), surface, tol);
    }
    let gap = deepest_crossing(&current, surface).map_or(0.0, |(_, _, g)| (-g).max(0.0));
    Err(WallError::Unsettled { iterations: steps, residual_mm: gap })
}

/// First and second derivatives of the normal gap along a cable at a
/// rounded touch. Across a guide join the next station can be on the arc.
fn touch_slope(sp: &SpanShape, k: usize, surface: Support) -> Option<(f64, f64)> {
    let p = sp.points[k];
    let n = surface.at(p).outward(p)?;
    let (axis, radius) = [p, sp.points[k - 1], sp.points[k + 1]].iter().find_map(|&p| match surface.at(p) {
        Wall::Cylinder { axis, radius, .. } if radius > 0.0 => Some((axis, radius)),
        _ => None,
    })?;
    let left = sp.tangents[k - 1];
    let right = sp.tangents[k];
    let a = (p - sp.points[k - 1]).len();
    let b = (p - sp.points[k + 1]).len();
    let tangent = unit_direction(left * b + right * a)?;
    let rate = cad_geom::lean_geom::turn_share(tangent, axis) / radius + 2.0 * normal_share(right - left, n) / (a + b);
    Some((normal_share(tangent, n), rate))
}

/// Return a landing in material coordinates, not a new discretisation of the cable.
fn straight_contact(shape: &Shape, span: usize, surface: Support, tol: f64) -> Option<WallContact> {
    let sp = shape.spans.get(span)?;
    let (&a, &b) = (sp.points.first()?, sp.points.last()?);
    let (u, v) = match surface {
        Support::Wall(wall) => wall.touch_interval(a, b, tol),
        Support::Guide(profile) => profile.touch_interval(a, b, tol),
    }?;
    // An end eye alone is not a landing. A touch at a shared station of
    // two straight spans is interior to the cable, even if it is an eye.
    if sp.length_mm == 0.0
        || (v == 0.0 && !shape.spans.get(span.checked_sub(1)?).is_some_and(SpanShape::pulled_straight))
        || (u == 1.0 && !shape.spans.get(span + 1).is_some_and(SpanShape::pulled_straight))
    {
        return None;
    }
    let n = sp.tangents.len() as f64;
    Some(WallContact {
        span,
        first: (u * n).floor() as usize,
        last: (v * n).ceil() as usize,
        straight: Some(StraightRun { start: u, end_span: span, end: v }),
    })
}

/// Only report a contiguous contact on the actual, settled mesh. The closures,
/// bends, free-flight clearance and energy all refer to these same points.
fn checked(shape: Shape, contact: Option<WallContact>, surface: Support, tol: f64) -> Result<WallShape, WallError> {
    // A rotation about a pinned chord can just graze a plane at zero
    // reaction. It is still the same touch on the next, identical pose.
    let mut contact = contact.or_else(|| {
        deepest_crossing(&shape, surface).and_then(|(span, k, gap)| {
            let sp = &shape.spans[span];
            (!sp.pulled_straight() && gap.abs() <= tol && surface.clearance(sp.points[k - 1]) > tol && surface.clearance(sp.points[k + 1]) > tol)
                .then_some(WallContact::nodes(span, k, k))
        })
    });
    if let Some(c) = contact
        && surface.clearance(shape.spans[c.span].points[c.first]).abs() > tol
    {
        return Err(WallError::Unsupported(NO_STRETCH));
    }
    if let Some(c) = contact
        && c.first != c.last
    {
        let sp = &shape.spans[c.span];
        let h = sp.length_mm / sp.tangents.len() as f64;
        if sp.points[c.first..=c.last].iter().any(|&p| surface.clearance(p).abs() > tol)
            || shape.bends().iter().any(|b| b.radius_mm < shape.spans[b.span].length_mm / shape.spans[b.span].tangents.len() as f64)
        {
            return Err(WallError::Unsupported(NO_STRETCH));
        }
        // A lift-off is resolved from the turn on either side. A bend that
        // turns through a sweep arc in less than two steps on the free arm
        // lacks the two independent samples needed for that check.
        for arm in [&sp.tangents[..c.first], &sp.tangents[c.last..]] {
            if arm.windows(3).any(|w| (w[2] - w[0]).len() > 2.0 * (0.5 * SWEEP_ARC_TURN).det_sin()) {
                return Err(WallError::Unsupported(NO_STRETCH));
            }
        }
        // Normal curvature must reach the wall's to within the change in
        // curvature over one mesh step. A cable can still bow *in* the plane.
        for (i, j) in [(c.first, c.first.saturating_sub(1)), (c.last, c.last + 1)] {
            let wall = surface.at(sp.points[i]);
            let Some(n) = wall.outward(sp.points[i]) else { return Err(WallError::Unsupported(NO_STRETCH)) };
            let curvature = |k: usize| -> Option<f64> {
                let before = *sp.tangents.get(k.checked_sub(1)?)?;
                let after = *sp.tangents.get(k)?;
                Some(normal_share(after - before, n) / h)
            };
            let (Some(edge), Some(outside)) = (curvature(i), curvature(j)) else { return Err(WallError::Unsupported(NO_STRETCH)) };
            let target = match wall {
                Wall::Plane { .. } => 0.0,
                Wall::Cylinder { axis, radius, .. } => {
                    let t = sp.tangents[if i == c.first { i } else { i - 1 }];
                    -cad_geom::lean_geom::turn_share(t, axis) / radius
                }
            };
            if (edge - target).abs() > (edge - outside).abs() + 4.0 * tol / (h * h) {
                return Err(WallError::Unsupported(NO_STRETCH));
            }
        }
    }
    for (s, sp) in shape.spans.iter().enumerate() {
        for (i, pair) in sp.points.windows(2).enumerate() {
            if surface.segment_clears(pair[0], pair[1], tol) {
                continue;
            }
            // A chord of a sampled arc is inside it by the sagitta. On a
            // supported arc use its radius; immediately beyond lift-off the
            // free arm must itself bend enough to explain the discrepancy.
            // Straight runs have zero allowance, even beside a cylinder.
            let Some(c) = contact.filter(|c| c.span == s) else {
                return Err(WallError::Unsupported("the cable crosses the wall between nodes"));
            };
            let h = (pair[1] - pair[0]).len();
            let t = sp.tangents[i];
            let mid = (pair[0] + pair[1]) * 0.5;
            let n = surface.at(mid).outward(mid).unwrap_or(Vec3::ZERO);
            let before = i.checked_sub(1).and_then(|k| sp.tangents.get(k)).map_or(0.0, |&b| normal_share(b - t, n));
            let after = sp.tangents.get(i + 1).map_or(0.0, |&b| normal_share(t - b, n));
            let mut bend = before.max(after).max(0.0);
            if i >= c.first && i < c.last {
                // The step through a guide join can start on the flat and
                // finish over the corner, or vice versa.
                if let Some(radius) = pair.iter().find_map(|&p| match surface.at(p) {
                    Wall::Cylinder { radius, .. } => Some(radius),
                    Wall::Plane { .. } => None,
                }) {
                    bend = h / radius;
                }
            }
            // h/(2R) = sin(theta/2). Rationalise 1-cos(theta/2) to
            // retain precision near a straight segment.
            if !(bend <= 1.0) {
                return Err(WallError::Unsupported(NO_STRETCH));
            }
            let sag = h * bend / (4.0 * (1.0 + (1.0 - 0.25 * bend * bend).sqrt()));
            if !surface.segment_clears(pair[0], pair[1], (sag + tol).min(ARC_TOL)) {
                return Err(WallError::Unsupported("the cable crosses the wall between nodes"));
            }
        }
    }
    // A straight graze needs no reaction: a second one is no reason to throw
    // the solved shape away. Report the loaded one when the solve holds the
    // wall, else the longest landing. Check penetration first: a tangent
    // point cannot excuse a cut through the wall elsewhere on the span.
    if contact.is_none() {
        for (span, _) in shape.spans.iter().enumerate().filter(|(_, sp)| sp.pulled_straight()) {
            let Some(next) = straight_contact(&shape, span, surface, tol) else { continue };
            let continues = match (&contact, next.straight) {
                (Some(prev), Some(b)) => match prev.straight {
                    // Split at a tie, a continuous landing is still one
                    // interval. So is a tie a span of no length sits on: that
                    // span has no chord to touch with, and it cannot separate
                    // two touches on one face.
                    Some(a) => {
                        a.end == 1.0
                            && b.start == 0.0
                            && shape.spans.get(a.end_span + 1..span).is_some_and(|between| between.iter().all(|sp| sp.length_mm == 0.0))
                    }
                    None => false,
                },
                _ => false,
            };
            match (&mut contact, continues) {
                (Some(prev), true) => {
                    if let (Some(a), Some(b)) = (&mut prev.straight, next.straight) {
                        a.end_span = span;
                        a.end = b.end;
                        prev.last = next.last;
                    }
                }
                (Some(prev), false) => {
                    // A longer landing wins; a tie keeps the first. The sums
                    // subtract whole spans, so near-equals are one landing's
                    // rounding apart.
                    if straight_length(&next, &shape) - straight_length(prev, &shape) > tol {
                        *prev = next;
                    }
                }
                (None, _) => contact = Some(next),
            }
        }
    }
    Ok(WallShape { shape, contact })
}

/// The length a straight run covers: its spans', less the untouched ends.
fn straight_length(c: &WallContact, shape: &Shape) -> f64 {
    let Some(run) = c.straight else { return 0.0 };
    let Some(spans) = shape.spans.get(c.span..=run.end_span) else { return 0.0 };
    let first = spans.first().map_or(0.0, |sp| sp.length_mm);
    let last = spans.last().map_or(0.0, |sp| sp.length_mm);
    spans.iter().map(|sp| sp.length_mm).sum::<f64>() - run.start * first - (1.0 - run.end) * last
}

// ---------------------------------------------------------------------------------------------
// The problem: every span's length held

/// The wall a solve leans on, placed on the problem: the node held to the wall's surface, a
/// node between a span's anchors whose position is made of the span's first `node` directions.
#[derive(Clone)]
struct WallOn {
    /// The span the cable rests on.
    span: usize,
    /// Active normal constraints in increasing node order.
    held: Vec<usize>,
    /// Material distance by which to shift an isolated touch. Zero for
    /// stretches, which keep the uniform mesh on the whole span.
    shift: f64,
}

struct Problem {
    anchors: Vec<Vec3>,
    chords: Vec<Vec3>,
    lengths: Vec<f64>,
    /// Segments a span.
    n: Vec<usize>,
    /// Length of every segment. Refined at live clamps or shifted across a moving touch.
    steps: Vec<Vec<f64>>,
    /// The span's first and last directions where an anchor fixes them (unit).
    fixed_start: Vec<Option<Vec3>>,
    fixed_end: Vec<Option<Vec3>>,
    /// Spans pulled straight: their directions are not unknowns.
    frozen: Vec<bool>,
    /// The column of each segment's direction (two columns), when it is an unknown.
    tangent_col: Vec<Vec<Option<usize>>>,
    pairs: Vec<Pair>,
    unknowns: usize,
    /// Each span's three closure rows, unless it is frozen.
    closure_row: Vec<Option<usize>>,
    /// The supporting surface and active nodes, one normal row each.
    wall: Option<(Support, WallOn)>,
    constraints: usize,
    scale: f64,
    taut: bool,
}

#[derive(Default, Clone)]
struct State {
    t: Vec<Vec<Vec3>>,
    mu: Vec<Vec3>,
    /// The held run's multipliers, one a held node (the wall's hold on the cable there):
    /// empty without one.
    reaction: Vec<f64>,
}

/// Route reconstruction shares a total budget by length. Live evaluation
/// requests a per-span grid, refined to resolve short clamped ends.
enum Grid {
    Route(ShapeOptions),
    Live(LiveOptions, Vec<Vec<f64>>),
}

impl From<ShapeOptions> for Grid {
    fn from(options: ShapeOptions) -> Self {
        Self::Route(options)
    }
}

impl Problem {
    fn new(
        anchors: &[ShapeAnchor],
        lengths: &[f64],
        seed: Option<&Shape>,
        grid: impl Into<Grid>,
        wall: Option<(Support, WallOn)>,
    ) -> Result<Self, ShapeError> {
        let (segments, max_iterations, live, mut steps) = match grid.into() {
            Grid::Route(o) => (o.segments, o.max_iterations, false, Vec::new()),
            Grid::Live(o, steps) => (o.segments_per_span, o.max_iterations, true, steps),
        };
        let count = anchors.len();
        if count < 2 {
            return Err(ShapeError::Invalid("a route needs two anchors"));
        }
        let spans = count - 1;
        if lengths.len() != spans {
            return Err(ShapeError::Invalid("give one length a span"));
        }
        // The Newton matrix is dense, two unknowns a segment: 1024 segments keep it near 70 MB.
        if !(1..=MAX_SEGMENTS).contains(&segments) || !(1..=10_000).contains(&max_iterations) {
            return Err(ShapeError::Invalid("segments 1…1024 and iterations 1…10000"));
        }
        if anchors.iter().any(|a| !a.point.is_finite()) || lengths.iter().any(|l| !l.is_finite() || *l < 0.0) {
            return Err(ShapeError::Invalid("anchors and lengths must be finite, lengths not below 0"));
        }
        let mut directions = Vec::with_capacity(count);
        for a in anchors {
            directions.push(match a.direction {
                None => None,
                Some(d) => Some(unit_direction(d).ok_or(ShapeError::Invalid("an anchor direction has no length"))?),
            });
        }
        let points: Vec<Vec3> = anchors.iter().map(|a| a.point).collect();
        let chords: Vec<Vec3> = points.windows(2).map(|p| p[1] - p[0]).collect();
        if chords.iter().any(|c| !c.is_finite() || !c.len().is_finite()) {
            return Err(ShapeError::Invalid("anchors too far apart to measure"));
        }
        let total: f64 = lengths.iter().sum();
        let scale = total.max(1e-9);
        let mut frozen = vec![false; spans];
        let mut held = lengths.to_vec();
        let mut taut = false;
        for s in 0..spans {
            let reach = chords[s].len();
            // Measured against the span itself, not where it lies: a gap is as short a
            // millimetre from the origin as a kilometre away.
            let tol = taut_tol(lengths[s].max(reach));
            if reach > lengths[s] + tol {
                return Err(ShapeError::TooShort { first: s, last: s, deficit_mm: reach - lengths[s] });
            }
            if lengths[s] - reach <= tol {
                // Pulled straight: it leaves each end along its chord, which an anchor's
                // direction must then be. Keep the saved route's milliradian
                // tolerance. Only allow roundoff in the live dot product.
                let direction_tol = if live { 32.0 * f64::EPSILON } else { 5e-7 };
                if let Some(along) = chords[s].normalized() {
                    for anchor in [s, s + 1] {
                        if directions[anchor].is_some_and(|d| d.dot(along) < 1.0 - direction_tol) {
                            return Err(ShapeError::Straightened { span: s, anchor });
                        }
                    }
                }
                frozen[s] = true;
                held[s] = reach;
                taut = true;
            }
        }
        // An active wall refers to specific node indices. Otherwise the
        // requested discretisation wins, including on a warm start.
        let mut n: Vec<usize> = match seed.filter(|sh| wall.is_some() && sh.spans.len() == spans && sh.spans.iter().all(|sp| sp.tangents.len() >= 4))
        {
            _ if live => vec![segments; spans],
            Some(sh) => sh.spans.iter().map(|sp| sp.tangents.len()).collect(),
            None => held.iter().map(|l| if total > 0.0 { ((segments as f64 * l / total).round() as usize).max(4) } else { 4 }).collect(),
        };
        // The cap is on the segments the solve takes, which is not what was asked for: rounding
        // moves each span's share by less than one, and the floor of 4 a span has no limit of
        // its own (a route of 1,025 anchors took 4,096 segments: a matrix 11,264 square, 1 GB).
        // Nor is a share a count where the request times a length is more than a double holds:
        // it comes out as the largest count there is, so the sum must not wrap.
        if n.iter().fold(0usize, |sum, &k| sum.saturating_add(k)) > MAX_SEGMENTS + spans {
            return Err(ShapeError::Invalid("the route's spans take more than 1024 segments between them, at least 4 each"));
        }
        let fixed_start: Vec<Option<Vec3>> = (0..spans).map(|s| directions[s]).collect();
        let fixed_end: Vec<Option<Vec3>> = (0..spans).map(|s| directions[s + 1]).collect();
        steps.resize_with(spans, Vec::new);
        let mut count = 0;
        for s in 0..spans {
            let h = &mut steps[s];
            if live && !frozen[s] && (fixed_start[s].is_some() || fixed_end[s].is_some()) {
                elastica::fill_spacing(h, n[s], held[s], held[s] - chords[s].len());
            } else {
                h.clear();
                h.resize(n[s], held[s] / n[s] as f64);
            };
            count += h.len();
            if h.is_empty() || (live && count > MAX_SEGMENTS) {
                return Err(ShapeError::Invalid("refined cable exceeds segment budget"));
            }
            n[s] = h.len();
        }
        let mut col = 0;
        let mut tangent_col = Vec::with_capacity(spans);
        for s in 0..spans {
            let cols = (0..n[s])
                .map(|i| {
                    let fixed = frozen[s] || (i == 0 && fixed_start[s].is_some()) || (i + 1 == n[s] && fixed_end[s].is_some());
                    (!fixed).then(|| {
                        col += 2;
                        col - 2
                    })
                })
                .collect();
            tangent_col.push(cols);
        }
        let mut row = 0;
        let closure_row: Vec<Option<usize>> = (0..spans)
            .map(|s| {
                (!frozen[s]).then(|| {
                    row += 3;
                    row - 3
                })
            })
            .collect();
        // The wall rows come after the closures.
        // A wall on a span pulled straight holds nothing: its directions are not unknowns, so
        // the row would have no columns to keep it.
        if let Some((_, on)) = &wall
            && frozen[on.span]
        {
            return Err(ShapeError::Invalid("a wall a taut span would lean on cannot change its straight"));
        }
        if let Some((_, on)) = &wall {
            row += on.held.len();
        }
        if let Some((_, on)) = &wall
            && on.shift != 0.0
        {
            let (left, right) = steps[on.span].split_at_mut(on.held[0]);
            left.fill(left[0] + on.shift / left.len() as f64);
            right.fill(right[0] - on.shift / right.len() as f64);
        }
        let floor = 1e-9 * scale;
        let mut pairs = Vec::new();
        // A span of no length (two anchors at one point) has no direction of its own: the cable
        // bends from the span before it straight into the span after, whichever way the route
        // lies. Joined to its directions, it pulled the cable towards world +X there.
        let mut before: Option<(usize, f64)> = None;
        for s in 0..spans {
            if !(held[s] > 0.0) {
                continue;
            }
            for (i, pair) in steps[s].windows(2).enumerate() {
                pairs.push(Pair { a: (s, i), b: (s, i + 1), inv_h: 1.0 / (0.5 * (pair[0] + pair[1])).max(floor) });
            }
            if let Some((b, h_b)) = before {
                pairs.push(Pair { a: (b, n[b] - 1), b: (s, 0), inv_h: 2.0 / (h_b + steps[s][0].max(floor)) });
            }
            before = Some((s, steps[s][n[s] - 1].max(floor)));
        }
        Ok(Self {
            anchors: points,
            chords,
            lengths: held,
            n,
            steps,
            fixed_start,
            fixed_end,
            frozen,
            tangent_col,
            pairs,
            unknowns: col,
            closure_row,
            wall,
            constraints: row,
            scale,
            taut,
        })
    }

    /// The starting directions: a seed's, turned so each span's chord points where the new one
    /// does; else each span a circular arc of its length through its anchors.
    fn start(&self, seed: Option<&Shape>) -> State {
        let spans = self.chords.len();
        let seed = seed.filter(|sh| sh.spans.len() == spans);
        let mut t = Vec::with_capacity(spans);
        for s in 0..spans {
            let chord = self.chords[s];
            let mut ts: Vec<Vec3> = if self.frozen[s] {
                vec![chord.normalized().unwrap_or(Vec3::new(1.0, 0.0, 0.0)); self.n[s]]
            } else if let Some(sh) = seed.filter(|sh| !sh.spans[s].pulled_straight()) {
                // A span the seed had pulled straight has all its directions alike, which
                // cannot open into a slack span: it starts from an arc instead.
                let old = &sh.spans[s];
                let before = match (old.points.first(), old.points.last()) {
                    (Some(a), Some(b)) => *b - *a,
                    _ => chord,
                };
                let turn = minimal_rotation(before, chord);
                if old.tangents.len() == self.n[s] && elastica::same_grid(&old.points, &self.steps[s]) {
                    old.tangents.iter().map(|&v| turn(v)).collect()
                } else {
                    elastica::resample(&old.points, &old.tangents, &self.steps[s])
                        .map(|ts| ts.into_iter().map(turn).collect())
                        .unwrap_or_else(|| self.arc(s))
                }
            } else {
                self.arc(s)
            };
            if !self.frozen[s] {
                if let (Some(d), Some(first)) = (self.fixed_start[s], ts.first_mut()) {
                    *first = d;
                }
                if let (Some(d), Some(last)) = (self.fixed_end[s], ts.last_mut()) {
                    *last = d;
                }
            }
            t.push(ts);
        }
        State {
            t,
            mu: (0..spans).map(|s| seed.filter(|_| !self.frozen[s] && self.wall.is_none()).map_or(Vec3::ZERO, |sh| sh.spans[s].force)).collect(),
            reaction: vec![0.0; self.wall.as_ref().map_or(0, |(_, on)| on.held.len())],
        }
    }

    /// Equal segments on a circular arc of the span's length that closes on its anchors, bowed
    /// to carry on the way the cable came in (or along the anchor's direction).
    fn arc(&self, s: usize) -> Vec<Vec3> {
        let n = self.n[s];
        let chord = self.chords[s];
        let d = chord.len();
        let h = self.lengths[s] / n as f64;
        // The way it came in: past spans of no length, which have no direction.
        let incoming = self.fixed_start[s].or_else(|| self.chords[..s].iter().rev().find_map(|c| c.normalized()));
        let fallback = Vec3::new(0.0, 0.0, 1.0);
        let (c, b) = match chord.normalized() {
            Some(c) => {
                let bow =
                    incoming.map(|v| v - c * v.dot(c)).and_then(|v| v.normalized()).unwrap_or_else(|| c.any_perp().normalized().unwrap_or(fallback));
                (c, bow)
            }
            // A loop back to where it started: a circle leaving along the anchor's direction.
            None => {
                let along = incoming.unwrap_or(Vec3::new(1.0, 0.0, 0.0));
                (-along, along.any_perp().normalized().unwrap_or(fallback))
            }
        };
        // Half the arc's angle θ: the chord over a segment is sin θ / sin(θ/n), falling from n
        // (straight) to 0 (a full circle).
        let want = if h > 0.0 { d / h } else { 0.0 };
        let (mut lo, mut hi) = (0.0_f64, std::f64::consts::PI);
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            let ratio = if mid == 0.0 { n as f64 } else { mid.det_sin() / (mid / n as f64).det_sin() };
            if ratio > want {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let theta = 0.5 * (lo + hi);
        (0..n)
            .map(|i| {
                let angle = theta - (2 * i + 1) as f64 * theta / n as f64;
                c * angle.det_cos() + b * angle.det_sin()
            })
            .collect()
    }

    fn energy(&self, st: &State) -> f64 {
        self.pairs.iter().map(|p| (st.t[p.a.0][p.a.1] - st.t[p.b.0][p.b.1]).len2() * p.inv_h).sum()
    }

    /// How far each span's end misses its anchor, and the held node its wall.
    fn residual(&self, st: &State) -> Vec<f64> {
        let mut c = vec![0.0; self.constraints];
        for s in 0..self.chords.len() {
            if let Some(r) = self.closure_row[s] {
                let miss = elastica::closure(&st.t[s], &self.steps[s], self.chords[s]);
                c[r] = miss.x;
                c[r + 1] = miss.y;
                c[r + 2] = miss.z;
            }
        }
        if let Some((wall, on)) = &self.wall {
            let base = self.closure_count();
            for (idx, &k) in on.held.iter().enumerate() {
                c[base + idx] = wall.clearance(self.node_position(st, on.span, k));
            }
        }
        c
    }

    /// The closure rows' count: the wall's rows come after them.
    fn closure_count(&self) -> usize {
        self.constraints - self.wall.as_ref().map_or(0, |(_, on)| on.held.len())
    }

    fn node_normal(&self, st: &State, surface: Support, span: usize, node: usize) -> Option<Vec3> {
        let p = self.node_position(st, span, node);
        surface.at(p).outward(p)
    }

    /// The node's world position: the span's anchor plus its first `node` segments.
    fn node_position(&self, st: &State, span: usize, node: usize) -> Vec3 {
        let mut p = self.anchors[span];
        for (t, &h) in st.t[span].iter().zip(&self.steps[span]).take(node) {
            p += *t * h;
        }
        p
    }

    fn normals(&self, st: &State) -> Vec<Option<Vec3>> {
        match &self.wall {
            Some((surface, on)) => on.held.iter().map(|&k| self.node_normal(st, *surface, on.span, k)).collect(),
            None => Vec::new(),
        }
    }

    /// A wall row reads every direction before its node, projected on the
    /// normal there. Projection, Newton and the force check share these rows.
    fn jacobian(&self, st: &State, normals: &[Option<Vec3>]) -> Vec<f64> {
        let nx = self.unknowns;
        let mut a = vec![0.0; self.constraints * nx];
        for (s, ts) in st.t.iter().enumerate() {
            let Some(r) = self.closure_row[s] else { continue };
            for (i, &t) in ts.iter().enumerate() {
                let h = self.steps[s][i];
                let Some(ci) = self.tangent_col[s][i] else { continue };
                let (u, v) = tangent_basis(t);
                for (x, w) in [u, v].iter().enumerate() {
                    for (axis, comp) in [w.x, w.y, w.z].iter().enumerate() {
                        a[(r + axis) * nx + ci + x] = h * comp;
                    }
                }
                if let Some((_, on)) = &self.wall
                    && on.span == s
                {
                    for (idx, &k) in on.held.iter().enumerate() {
                        if i >= k {
                            continue;
                        }
                        let Some(n) = normals[idx] else { continue };
                        let [x, y] = tangent_shares(u, v, n);
                        let base = (self.closure_count() + idx) * nx + ci;
                        a[base] = h * x;
                        a[base + 1] = h * y;
                    }
                }
            }
        }
        a
    }

    /// The model at `st`, in the unknowns (each free direction's two turns in its tangent
    /// plane): the Lagrangian's Hessian (`nx × nx`, the sphere's own curvature included), the
    /// energy's gradient, and the closures' Jacobian (`m × nx`), row-major.
    fn model(&self, st: &State) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
        let nx = self.unknowns;
        let held_normals = self.normals(st);
        let spans = self.chords.len();
        let zero = Vec3::new(0.0, 0.0, 0.0);
        let mut h = vec![0.0; nx * nx];
        let mut g = vec![0.0; nx];
        let a = self.jacobian(st, &held_normals);
        let mut g_t: Vec<Vec<Vec3>> = (0..spans).map(|s| vec![zero; self.n[s]]).collect();
        for p in &self.pairs {
            let diff = st.t[p.a.0][p.a.1] - st.t[p.b.0][p.b.1];
            g_t[p.a.0][p.a.1] += diff * (2.0 * p.inv_h);
            g_t[p.b.0][p.b.1] -= diff * (2.0 * p.inv_h);
        }
        for p in &self.pairs {
            let ends = [
                (self.tangent_col[p.a.0][p.a.1], tangent_basis(st.t[p.a.0][p.a.1]), 1.0),
                (self.tangent_col[p.b.0][p.b.1], tangent_basis(st.t[p.b.0][p.b.1]), -1.0),
            ];
            for &(ci, bi, si) in &ends {
                let Some(ci) = ci else { continue };
                for &(cj, bj, sj) in &ends {
                    let Some(cj) = cj else { continue };
                    let w = 2.0 * p.inv_h * si * sj;
                    for (x, ux) in [bi.0, bi.1].iter().enumerate() {
                        for (y, uy) in [bj.0, bj.1].iter().enumerate() {
                            h[(ci + x) * nx + cj + y] += w * ux.dot(*uy);
                        }
                    }
                }
            }
        }
        for (s, gradients) in g_t.iter().enumerate() {
            for (i, &gradient) in gradients.iter().enumerate() {
                let step = self.steps[s][i];
                let Some(ci) = self.tangent_col[s][i] else { continue };
                let t = st.t[s][i];
                // The sphere's own curvature, with the closures' multipliers and the wall's
                // hold: each held node's constraint reads the span's directions before it,
                // its normal read where the solve leaves that node (a plane's own, a
                // cylinder's the radial one at the touch).
                let hold = match &self.wall {
                    Some((_, on)) if on.span == s => {
                        on.held.iter().enumerate().filter(|&(_, &k)| i < k).fold(Vec3::new(0.0, 0.0, 0.0), |acc, (idx, _)| {
                            held_normals[idx].map(|normal| acc + normal * (st.reaction[idx] * step)).unwrap_or(acc)
                        })
                    }
                    _ => Vec3::new(0.0, 0.0, 0.0),
                };
                let normal = t.dot(gradient + st.mu[s] * step + hold);
                h[ci * nx + ci] -= normal;
                h[(ci + 1) * nx + ci + 1] -= normal;
                let (u, v) = tangent_basis(t);
                g[ci] = gradient.dot(u);
                g[ci + 1] = gradient.dot(v);
            }
        }
        // Curvature of signed clearance matters to the stability test. For a
        // cylinder, D²gap = b bᵀ / r with b the circumferential unit tangent.
        if let Some((surface, on)) = &self.wall {
            for (idx, &k) in on.held.iter().enumerate() {
                let p = self.node_position(st, on.span, k);
                let Wall::Cylinder { origin, axis, radius } = surface.at(p) else { continue };
                let Some((_, b)) = cyl_basis(origin, axis, p) else { continue };
                let w = st.reaction[idx] / (radius + surface.clearance(p));
                if w == 0.0 {
                    continue;
                }
                let mut row = Vec::new();
                for i in 0..k {
                    let Some(ci) = self.tangent_col[on.span][i] else { continue };
                    let (u, v) = tangent_basis(st.t[on.span][i]);
                    let [x, y] = tangent_shares(u, v, b);
                    let h = self.steps[on.span][i];
                    row.extend([(ci, x * h), (ci + 1, y * h)]);
                }
                for &(i, x) in &row {
                    for &(j, y) in &row {
                        h[i * nx + j] += w * x * y;
                    }
                }
            }
        }
        (h, g, a)
    }

    fn stiffness(&self) -> f64 {
        self.pairs.iter().map(|p| 2.0 * p.inv_h).fold(1e-12, f64::max)
    }

    /// A rotated bow can graze a plane without a reaction. Verify
    /// equilibrium and stability on the free span after releasing the wall.
    fn free_graze(&self, seed: &Shape, wall: Wall, node: usize, tol: f64) -> Option<Shape> {
        let mut st = self.start(Some(seed));
        if self.constraints != 3 || !self.residual(&st).iter().all(|c| c.abs() < 1e-9 * self.scale) {
            return None;
        }
        // A second touch needs the active set. Check the rebuilt points
        // before testing the stability of a candidate we cannot use.
        let turned = self.shape(&st, seed.iterations);
        let [span] = turned.spans.as_slice() else { return None };
        if !span.points.iter().enumerate().all(|(k, &p)| {
            let gap = wall.clearance(p);
            if k == node { gap.abs() <= tol } else { gap > tol }
        }) {
            return None;
        }
        self.drive(&mut st, 4, Vec3::ZERO, &mut LiveWorkspace::default()).ok()?;
        st.t[0].iter().zip(&span.tangents).all(|(a, b)| (*a - *b).len() < 1e-8).then(|| self.shape(&st, seed.iterations))
    }

    /// Damping can make a Newton step arbitrarily small without balancing the cable.
    /// Check the undamped equation at the returned directions. Every component
    /// of ∇E + Aᵀλ must be within 1e-9 of the bending stiffness. `lean` releases
    /// pulling nodes before reporting contact.
    fn stationary(&self, st: &State, lambda: &[f64], stiffness: f64) -> bool {
        let (_, g, a) = self.model(st);
        g.iter().enumerate().all(|(i, gradient)| {
            let reaction: f64 = lambda.iter().enumerate().map(|(r, l)| a[r * self.unknowns + i] * l).sum();
            (gradient + reaction).abs() <= 1e-9 * stiffness
        })
    }

    /// Newton's method on the stationarity of the energy with the closures held, every iterate
    /// projected back onto the closures so the line search compares energies alone. Newton's
    /// step goes to the nearest stationary point, which can be a saddle between two shapes; a
    /// shape it settles on is tested, and left downhill when it is one.
    fn solve(&self, st: &mut State, max_iterations: usize) -> Result<usize, ShapeError> {
        self.drive(st, max_iterations, Vec3::ZERO, &mut LiveWorkspace::default()).map_err(|e| ShapeError::Unsettled {
            iterations: e.iterations(),
            residual_mm: self.residual(st).iter().fold(0.0_f64, |m, c| m.max(c.abs())),
        })
    }

    // Active wall constraints couple distant directions. Only these systems
    // require a dense saddle solve.
    fn wall_step(&self, st: &State, damping: f64) -> Option<Vec<f64>> {
        self.wall.as_ref()?;
        let nx = self.unknowns;
        let size = nx + self.constraints;
        let (h, g, a) = self.model(st);
        let mut k = vec![0.0; size * size];
        let mut rhs = vec![0.0; size];
        for i in 0..nx {
            k[i * size..i * size + nx].copy_from_slice(&h[i * nx..(i + 1) * nx]);
            k[i * size + i] += damping;
            rhs[i] = -g[i];
        }
        for (r, c) in self.residual(st).into_iter().enumerate() {
            for i in 0..nx {
                let v = a[r * nx + i];
                k[(nx + r) * size + i] = v;
                k[i * size + nx + r] = v;
            }
            rhs[nx + r] = -c;
        }
        lu_solve(&mut k, size, rhs)
    }

    /// Where `st` is a saddle rather than a least: a direction on the closures' surface along
    /// which the energy curves down, from the Lagrangian's Hessian reduced to that surface
    /// (Householder reflections of the closures' rows split off the surface; inverse iteration
    /// finds the lowest curvature). `None` at a least, curvatures within `1e-8` of the
    /// stiffness counted as flat (a span turning about its chord changes nothing).
    fn downhill(&self, st: &State, stiffness: f64) -> Option<Vec<f64>> {
        let nx = self.unknowns;
        let m = self.constraints;
        let (h, _, a) = self.model(st);
        let reflectors = householder_rows(&a, m, nx)?;
        let free = nx - m;
        // Qᵀ H Q, then its block on the surface.
        let mut b = h;
        for (k, (v, vv)) in reflectors.iter().enumerate() {
            for j in 0..nx {
                let dot: f64 = v.iter().enumerate().map(|(r, vr)| vr * b[(k + r) * nx + j]).sum();
                if dot != 0.0 {
                    for (r, vr) in v.iter().enumerate() {
                        b[(k + r) * nx + j] -= 2.0 * dot / vv * vr;
                    }
                }
            }
            for i in 0..nx {
                let row = &mut b[i * nx..(i + 1) * nx];
                let dot: f64 = v.iter().enumerate().map(|(c, vc)| vc * row[k + c]).sum();
                if dot != 0.0 {
                    for (c, vc) in v.iter().enumerate() {
                        row[k + c] -= 2.0 * dot / vv * vc;
                    }
                }
            }
        }
        let reduced = |shift: f64| {
            let mut out = vec![0.0; free * free];
            for p in 0..free {
                for q in 0..free {
                    out[p * free + q] = 0.5 * (b[(m + p) * nx + m + q] + b[(m + q) * nx + m + p]);
                }
                out[p * free + p] += shift;
            }
            out
        };
        let flat = 1e-8 * stiffness;
        if cholesky_ok(reduced(flat), free) {
            return None;
        }
        let mut shift = 2.0 * flat;
        while !cholesky_ok(reduced(shift), free) {
            shift *= 4.0;
            if shift > 1e12 * stiffness {
                return None;
            }
        }
        // The lowest curvature lies between −shift and −shift/4: inverse iteration just below it.
        let mut x: Vec<f64> = (0..free).map(|i| 1.0 + 0.1 * (i % 7) as f64).collect();
        for _ in 0..12 {
            let next = lu_solve(&mut reduced(0.999 * shift), free, x.clone())?;
            let norm = next.iter().map(|v| v * v).sum::<f64>().sqrt();
            if !(norm > 0.0) {
                return None;
            }
            x = next.iter().map(|v| v / norm).collect();
        }
        let mut dx: Vec<f64> = std::iter::repeat_n(0.0, m).chain(x).collect();
        for (k, (v, vv)) in reflectors.iter().enumerate().rev() {
            let dot: f64 = v.iter().enumerate().map(|(r, vr)| vr * dx[k + r]).sum();
            for (r, vr) in v.iter().enumerate() {
                dx[k + r] -= 2.0 * dot / vv * vr;
            }
        }
        Some(dx)
    }

    /// Simultaneous projection of wall gaps and closures.
    fn project(&self, mut st: State) -> Option<State> {
        self.wall.as_ref()?;
        for _ in 0..30 {
            let c = self.residual(&st);
            if c.iter().all(|x| x.abs() <= 1e-12 * self.scale) {
                return Some(st);
            }
            let nx = self.unknowns;
            let m = self.constraints;
            let normals = self.normals(&st);
            if normals.iter().any(Option::is_none) || m > nx {
                return None;
            }
            let a = self.jacobian(&st, &normals);
            let mut gram = vec![0.0; m * m];
            for i in 0..m {
                for j in 0..=i {
                    let v = (0..nx).map(|k| a[i * nx + k] * a[j * nx + k]).sum();
                    gram[i * m + j] = v;
                    gram[j * m + i] = v;
                }
            }
            let y = lu_solve(&mut gram, m, c)?;
            let d: Vec<_> = (0..nx).map(|i| (0..m).map(|r| -a[r * nx + i] * y[r]).sum()).collect();
            st = self.moved(&st, &d, 1.0)?;
        }
        self.residual(&st).iter().all(|c| c.abs() <= 1e-9 * self.scale).then_some(st)
    }

    /// The state after a step of `alpha` along `dx`: each direction turned in its tangent plane
    /// and renormalised.
    fn moved(&self, st: &State, dx: &[f64], alpha: f64) -> Option<State> {
        let mut t = st.t.clone();
        for (s, ts) in t.iter_mut().enumerate() {
            for (i, v) in ts.iter_mut().enumerate() {
                let Some(ci) = self.tangent_col[s][i] else { continue };
                *v = elastica::retract(*v, dx, ci, alpha)?;
            }
        }
        Some(State { t, mu: st.mu.clone(), reaction: st.reaction.clone() })
    }

    fn shape(&self, st: &State, iterations: usize) -> Shape {
        let mut spans = Vec::with_capacity(self.chords.len());
        for s in 0..self.chords.len() {
            let mut points = Vec::with_capacity(self.n[s] + 1);
            let mut p = self.anchors[s];
            points.push(p);
            for (&v, &h) in st.t[s].iter().zip(&self.steps[s]) {
                p += v * h;
                points.push(p);
            }
            // The last point is the anchor; closure leaves only rounding between them.
            if let Some(last) = points.last_mut() {
                *last = self.anchors[s + 1];
            }
            spans.push(SpanShape { length_mm: self.lengths[s], points, tangents: st.t[s].clone(), force: st.mu[s] });
        }
        // A span of no length runs the way the cable does there, so its directions add no turn
        // to the arcs swept along it.
        for s in 0..spans.len() {
            if spans[s].length_mm > 0.0 {
                continue;
            }
            let before = spans[..s].iter().rev().find(|sp| sp.length_mm > 0.0).and_then(|sp| sp.tangents.last().copied());
            let after = || spans[s + 1..].iter().find(|sp| sp.length_mm > 0.0).and_then(|sp| sp.tangents.first().copied());
            if let Some(along) = before.or_else(after) {
                spans[s].tangents.iter_mut().for_each(|t| *t = along);
            }
        }
        Shape { spans, energy: self.energy(st), iterations, taut: self.taut }
    }
}

/// The rotation taking direction `from` to direction `to` by the smallest angle, as a map on
/// vectors; identity where either has no direction.
fn minimal_rotation(from: Vec3, to: Vec3) -> impl Fn(Vec3) -> Vec3 {
    let (a, b) = (from.normalized(), to.normalized());
    let (axis, sin, cos) = match (a, b) {
        (Some(a), Some(b)) => {
            let cross = a.cross(b);
            let sin = cross.len();
            let cos = a.dot(b);
            match cross.normalized() {
                Some(axis) => (axis, sin, cos),
                // Parallel: none; opposite: a half turn about any perpendicular.
                None if cos < 0.0 => (a.any_perp().normalized().unwrap_or(Vec3::new(0.0, 0.0, 1.0)), 0.0, -1.0),
                None => (Vec3::new(0.0, 0.0, 1.0), 0.0, 1.0),
            }
        }
        _ => (Vec3::new(0.0, 0.0, 1.0), 0.0, 1.0),
    };
    move |v: Vec3| v * cos + axis.cross(v) * sin + axis * (axis.dot(v) * (1.0 - cos))
}

/// Closest non-neighbouring pair. At distances x,y along the two segments
/// the travel test is y−x > limit. The caller excludes an empty feasible set.
fn segment_distance(p0: Vec3, p1: Vec3, q0: Vec3, q1: Vec3, limit: f64) -> (f64, Vec3) {
    let (d1, d2, r) = (p1 - p0, q1 - q0, p0 - q0);
    let (a, e, f) = (d1.len2(), d2.len2(), d2.dot(r));
    let (s, t) = if a <= 1e-300 && e <= 1e-300 {
        (0.0, 0.0)
    } else if a <= 1e-300 {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= 1e-300 {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom > 1e-300 { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };
    let (l1, l2) = (a.sqrt(), e.sqrt());
    let (cp, cq) = if t * l2 - s * l1 > limit {
        (p0 + d1 * s, q0 + d2 * t)
    } else {
        // Squared distance is convex. If the unrestricted closest pair
        // lies in the excluded triangle, minimise on its cut y = x+limit.
        // Take the first representable distance inside the allowed side.
        let cut = limit.next_up().min(l2);
        let u = if l1 > 0.0 { d1 / l1 } else { Vec3::ZERO };
        let v = if l2 > 0.0 { d2 / l2 } else { Vec3::ZERO };
        let (lo, hi) = ((-cut).max(0.0), l1.min(l2 - cut));
        let dir = u - v;
        let x = if dir.len2() > 0.0 { (normal_share(q0 - p0 + v * cut, dir) / dir.len2()).max(lo).min(hi) } else { lo };
        (p0 + u * x, q0 + v * (x + cut))
    };
    ((cp - cq).len(), (cp + cq) * 0.5)
}

/// One step of the null-space method for `min ½ dxᵀ H dx + gᵀ dx` subject to `A dx = −c`
/// (`H` `nx × nx`, `A` `m × nx`, row-major): `A`'s rows are factored by Householder
/// reflections, `Aᵀ = Q [R; 0]`, whose first `m` columns span the constraints' rows and whose
/// others span the surface they leave free. The constraints are met in the first part, and the
/// model is minimised on the surface with `H` damped by at least `damping` until it is positive
/// there. Returns the step, the constraints' multipliers and the damping used; `None` when the
/// constraints are dependent or `H` cannot be made positive.
/// Leave a saddle along `away` (scaled to turn a direction by at most 0.05 rad), whichever way
/// bends less once back on the closures.
fn continue_from(problem: &Problem, st: &mut State, away: &[f64]) {
    let turn = problem.tangent_col.iter().flat_map(|cols| cols.iter().flatten()).fold(0.0_f64, |acc, &ci| acc.max(away[ci].det_hypot(away[ci + 1])));
    if !(turn > 0.0) {
        return;
    }
    let size = 0.05 / turn;
    let best = [size, -size]
        .into_iter()
        .filter_map(|k| problem.moved(st, away, k).and_then(|t| problem.project(t)))
        .min_by(|x, y| problem.energy(x).total_cmp(&problem.energy(y)));
    if let Some(best) = best {
        *st = best;
    }
}

/// Householder reflections that take the `m × nx` row-major `a`'s rows to the first `m` axes:
/// reflection k acts on indices k.. as `I − 2 v vᵀ / (vᵀv)`. `None` when the rows are dependent.
fn householder_rows(a: &[f64], m: usize, nx: usize) -> Option<Vec<(Vec<f64>, f64)>> {
    if m > nx || a.len() != m * nx {
        return None;
    }
    let mut w = vec![0.0; nx * m];
    for k in 0..m {
        for i in 0..nx {
            w[i * m + k] = a[k * nx + i];
        }
    }
    let mut out = Vec::with_capacity(m);
    let mut largest = 0.0_f64;
    for k in 0..m {
        let norm = (k..nx).map(|i| w[i * m + k] * w[i * m + k]).sum::<f64>().sqrt();
        largest = largest.max(norm);
        if !(norm > 1e-13 * largest) {
            return None;
        }
        let alpha = if w[k * m + k] > 0.0 { -norm } else { norm };
        let mut v: Vec<f64> = (k..nx).map(|i| w[i * m + k]).collect();
        v[0] -= alpha;
        let vv: f64 = v.iter().map(|x| x * x).sum();
        if !(vv > 0.0) {
            return None;
        }
        for j in k..m {
            let dot: f64 = v.iter().enumerate().map(|(r, vr)| vr * w[(k + r) * m + j]).sum();
            for (r, vr) in v.iter().enumerate() {
                w[(k + r) * m + j] -= 2.0 * dot / vv * vr;
            }
        }
        out.push((v, vv));
    }
    Some(out)
}

/// Whether the symmetric `n × n` row-major `a` is positive definite (Cholesky's factorisation
/// goes through).
fn cholesky_ok(mut a: Vec<f64>, n: usize) -> bool {
    if a.len() != n * n {
        return false;
    }
    for j in 0..n {
        let mut d = a[j * n + j];
        for k in 0..j {
            d -= a[j * n + k] * a[j * n + k];
        }
        if !(d > 0.0) {
            return false;
        }
        let d = d.sqrt();
        a[j * n + j] = d;
        for i in j + 1..n {
            let mut s = a[i * n + j];
            for k in 0..j {
                s -= a[i * n + k] * a[j * n + k];
            }
            a[i * n + j] = s / d;
        }
    }
    true
}

/// Solve `a x = b` for an `n × n` row-major `a` by elimination with partial pivoting, in place.
/// `None` when a pivot vanishes.
fn lu_solve(a: &mut [f64], n: usize, mut b: Vec<f64>) -> Option<Vec<f64>> {
    if a.len() != n * n || b.len() != n {
        return None;
    }
    let largest = a.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let tiny = 1e-15 * largest.max(1e-300);
    for col in 0..n {
        let (pivot, value) = (col..n).map(|r| (r, a[r * n + col].abs())).max_by(|x, y| x.1.total_cmp(&y.1))?;
        if !(value > tiny) {
            return None;
        }
        if pivot != col {
            for k in 0..n {
                a.swap(col * n + k, pivot * n + k);
            }
            b.swap(col, pivot);
        }
        let p = a[col * n + col];
        for r in col + 1..n {
            let factor = a[r * n + col] / p;
            if factor == 0.0 {
                continue;
            }
            for k in col + 1..n {
                a[r * n + k] -= factor * a[col * n + k];
            }
            b[r] -= factor * b[col];
        }
    }
    for col in (0..n).rev() {
        let sum: f64 = (col + 1..n).map(|k| a[col * n + k] * b[k]).sum();
        b[col] = (b[col] - sum) / a[col * n + col];
    }
    b.iter().all(|v| v.is_finite()).then_some(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn tied(p: Vec3) -> ShapeAnchor {
        ShapeAnchor { point: p, hold: Hold::Tied, direction: None }
    }

    #[test]
    fn live_unloaded_and_scaled_equilibria() {
        let a = [tied(Vec3::ZERO), tied(Vec3::X * 100.0)];
        let live = LiveOptions { segments_per_span: 32, ..LiveOptions::default() };
        let free = solve_live(&a, &[110.0], None, live).unwrap();
        let dense = shape(&a, &[110.0], Some(&free.shape), ShapeOptions { segments: 16, ..ShapeOptions::default() }).unwrap();
        assert_eq!(dense.spans[0].points.len(), 17);
        let fine = shape(&a, &[110.0], Some(&dense), ShapeOptions { segments: 32, ..ShapeOptions::default() }).unwrap();
        assert!((free.shape.energy - fine.energy).abs() < 1e-10);
        let g = solve_live(&a, &[110.0], None, LiveOptions { gravity_world: Some([0.0, 0.0, -9.80665]), ..loaded(32) }).unwrap();
        let unit = solve_live(&a, &[110.0], None, loaded(32)).unwrap();
        for (p, q) in g.shape.points().iter().zip(unit.shape.points()) {
            assert!((*p - q).len() < 1e-9);
        }
    }

    #[test]
    fn live_bordered_step_satisfies_the_dense_equations_across_a_free_eye() {
        let mut a = [tied(Vec3::ZERO), tied(v(50.0, 10.0, -5.0)), tied(v(100.0, 0.0, 15.0))];
        a[0].direction = Some(Vec3::X);
        let p = Problem::new(&a, &[58.0, 60.0], None, Grid::Live(loaded(16), Vec::new()), None).unwrap();
        let mut state = p.start(None);
        state.mu = vec![v(0.001, 0.002, 0.003), v(-0.003, 0.002, -0.001)];
        let (h, g, j) = p.model(&state);
        let c = p.residual(&state);
        let load = [Vec3::ZERO; 16];
        let spans: Vec<_> = state
            .t
            .iter()
            .enumerate()
            .map(|(s, t)| elastica::Span {
                t,
                h: &p.steps[s],
                columns: &p.tangent_col[s],
                load: &load,
                force: state.mu[s],
                miss: Some(v(c[3 * s], c[3 * s + 1], c[3 * s + 2])),
            })
            .collect();
        let shift = 0.02;
        let step = elastica::newton_step(&spans, &p.pairs, shift).unwrap();
        let dx = &step.turns;
        let n = p.unknowns;
        let lambda: Vec<_> = step.forces.iter().flat_map(|f| [f.x, f.y, f.z]).collect();
        for i in 0..n {
            let balance = g[i]
                + shift * dx[i]
                + (0..n).map(|k| h[i * n + k] * dx[k]).sum::<f64>()
                + (0..c.len()).map(|k| j[k * n + i] * lambda[k]).sum::<f64>();
            assert!(balance.abs() < 1e-10, "{i} {balance}");
        }
        for r in 0..c.len() {
            let miss = c[r] + (0..n).map(|k| j[r * n + k] * dx[k]).sum::<f64>();
            assert!(miss.abs() < 1e-10, "{r} {miss}");
        }
    }

    #[test]
    fn unequal_chords_and_shared_eyes() {
        let points = vec![Vec3::ZERO, Vec3::X, v(1.0, 3.0, 0.0)];
        let shape = Shape { spans: vec![SpanShape::from_points(4.0, points.clone()).unwrap()], energy: 0.0, taut: false, iterations: 0 };
        assert!((shape.tightest().unwrap().radius_mm - 10.0_f64.sqrt() / 2.0).abs() < 1e-12);
        let a = points.into_iter().map(tied).collect::<Vec<_>>();
        let result = solve_live(&a, &[1.0, 3.0], None, loaded(16)).unwrap();
        assert!(result.spans.iter().all(|s| s.taut && !s.below_min_radius && s.min_bend_radius_mm.is_none()));
        let zero = solve_live(&a, &[0.0, 3.0], None, loaded(16)).unwrap_err();
        assert!(zero.spans[0].overstretch && zero.spans[0].min_axial_strain.is_none());
        let mut a = a;
        a[1].hold = Hold::Sliding;
        let fail = solve_live(&a, &[5.0, 0.0], None, LiveOptions { max_iterations: 1, ..loaded(16) }).unwrap_err();
        assert!(fail.spans.iter().all(|s| !s.overstretch));
    }

    #[test]
    fn live_saddle_requires_updated_closure_forces() {
        // Reflect a pinned half-wave through its endpoint. Equal tangents
        // there give zero moment, so this is the second buckling mode.
        let a = [tied(Vec3::ZERO), tied(Vec3::X * 40.0)];
        let opt = LiveOptions { segments_per_span: 16, ..LiveOptions::default() };
        let half = solve_live(&a, &[50.0], None, opt).unwrap().shape;
        let mut points = half.points();
        points.extend(half.points().iter().rev().skip(1).map(|p| Vec3::X * 80.0 - *p));
        let saddle = Shape { spans: vec![SpanShape::from_points(100.0, points).unwrap()], energy: 2.0 * half.energy, iterations: 0, taut: false };
        let a = [tied(Vec3::ZERO), tied(Vec3::X * 80.0)];
        let opt = LiveOptions { segments_per_span: 32, ..opt };
        let result = solve_live(&a, &[100.0], Some(&saddle), opt).unwrap();
        assert!(result.stats.iterations > 1 && result.shape.energy < saddle.energy * 0.5);
    }

    #[test]
    fn live_continuum_limits() {
        // Catenary with scale a=50 and x/a=1 at either support.
        // L=2a sinh(1), sag=a(cosh(1)-1).
        let a = [tied(Vec3::ZERO), tied(Vec3::X * 100.0)];
        let heavy = solve_live(&a, &[117.520_119_364_380_14], None, LiveOptions { elastogravity_length_mm: Some(1.0), ..loaded(160) }).unwrap();
        let mid = heavy.shape.spans[0].points[80];
        assert!((mid.z + 27.154_031_740_762_19).abs() < 0.01, "{mid:?}");
        // Euler's pinned solution k=sin(pi/6), d/L=2E(k)/K(k)-1.
        let a = [tied(Vec3::ZERO), tied(Vec3::X * 74.101_960_607_635_88)];
        let light = solve_live(&a, &[100.0], None, LiveOptions { elastogravity_length_mm: Some(1e4), ..loaded(160) }).unwrap();
        assert!((light.shape.spans[0].tangents[0].x - 0.5).abs() < 0.001);
    }

    #[test]
    fn live_clamped_quarter_circle_refines() {
        let (anchors, lengths) = r20();
        let mut last = (f64::INFINITY, f64::INFINITY);
        for n in [16, 32, 64, 160] {
            let solved = solve_live(&anchors, &lengths, None, LiveOptions { segments_per_span: n, ..LiveOptions::default() }).unwrap();
            let points = &solved.shape.spans[0].points;
            let radial = points.iter().map(|p| ((*p - v(-10.0, 30.0, 12.0)).len() - 20.0).abs()).fold(0.0_f64, f64::max);
            let peak = (solved.spans[0].kappa_max_per_mm.unwrap() - 0.05).abs();
            assert!(radial < last.0 && peak < last.1, "{n}: {radial} {peak} vs {last:?}");
            last = (radial, peak);
        }
        assert!(last.0 < 0.01 && last.1 < 0.001, "{last:?}");
    }

    #[test]
    fn live_equal_count_regrids_both_ways() {
        let (anchors, len) = r20();
        let dense = ShapeOptions { segments: 32, ..ShapeOptions::default() };
        let first = shape(&anchors, &len, None, dense).unwrap();
        let live = LiveOptions { segments_per_span: 32, ..LiveOptions::default() };
        let p = Problem::new(&anchors, &len, Some(&first), Grid::Live(live, Vec::new()), None).unwrap();
        let initial = p.start(Some(&first));
        assert!((initial.t[0][4] - first.spans[0].tangents[4]).len() > 0.01);
        let graded = solve_live(&anchors, &len, Some(&first), live).unwrap().shape;
        let p = Problem::new(&anchors, &len, Some(&graded), dense, None).unwrap();
        assert!((p.start(Some(&graded)).t[0][4] - graded.spans[0].tangents[4]).len() > 0.01);
        let roundtrip = shape(&anchors, &len, Some(&graded), dense).unwrap();
        assert!((roundtrip.energy - first.energy).abs() < 1e-9);
    }

    #[test]
    fn live_near_taut_boundary_layer() {
        let mut a = [tied(Vec3::ZERO), tied(Vec3::X * 100.0)];
        a[0].direction = Some(v(1.0, 0.2, 0.0));
        a[1].direction = Some(v(1.0, -0.2, 0.0));
        for spare in [1e-5, 1e-4, 1e-3, 0.01] {
            let sh = solve_live(&a, &[100.0 + spare], None, loaded(16)).unwrap();
            check_clamps(&a, &sh.shape);
            let h: Vec<_> = sh.shape.spans[0].points.windows(2).map(|p| (p[1] - p[0]).len()).collect();
            assert!(h.windows(2).all(|x| x[0].max(x[1]) <= 2.51 * x[0].min(x[1])));
        }
    }

    #[test]
    fn live_gravity_moves_the_sliding_split() {
        // The two spans have identical clamps. Use the transverse load
        // as a baseline on this branch. Tilting gravity along the route
        // rewards moving material into the lower span.
        let mut a = [tied(Vec3::ZERO), tied(Vec3::X * 80.0), tied(Vec3::X * 160.0)];
        a[1].hold = Hold::Sliding;
        for clamp in &mut a {
            clamp.direction = Some(v(1.0, 0.0, -0.4));
        }
        let solve = |x| {
            solve_live(
                &a,
                &[90.0, 90.0],
                None,
                LiveOptions { gravity_world: Some([x, 0.0, -1.0]), elastogravity_length_mm: Some(20.0), ..loaded(24) },
            )
            .unwrap()
        };
        let level = solve(0.0);
        let down = solve(-1.0);
        let up = solve(1.0);
        let baseline = level.shape.spans[0].length_mm;
        assert!(down.shape.spans[0].length_mm > baseline && up.shape.spans[0].length_mm < baseline);
        for sh in [down, up] {
            assert!((sh.shape.length_mm() - 180.0).abs() < 1e-10);
            assert!((sh.shape.spans.iter().map(measured).sum::<f64>() - 180.0).abs() < 1e-7);
        }
    }

    #[test]
    fn live_ar4_slew_60hz() {
        use std::hint::black_box;
        // 90 degrees/s shoulder, sampled at 60 Hz. The wrist is about
        // 275 mm out (7.2 mm per sample). The middle joint flexes while
        // the last span has just 0.01 mm spare. Gravity stays world-fixed.
        let lengths = [110.0, 107.0, 85.01];
        let mut ws = LiveWorkspace::default();
        let mut seed = None;
        let mut samples = Vec::new();
        let mut iters = 0;
        for i in -32..1024 {
            let a = (1.5 * f64::from(i)).to_radians();
            let frame = Rigid3::frame(Vec3::ZERO, v(a.det_cos(), 0.0, a.det_sin()), Vec3::Y).unwrap();
            let mut local = arm(a);
            local[3].point = local[2].point + Vec3::X * 85.0;
            local[2].direction = Some(v(1.0, 0.0, 0.2));
            local[3].direction = Some(v(1.0, 0.0, -0.2));
            let anchors = moved_anchors(&local, &frame);
            let options = LiveOptions { frame: Some(frame), ..loaded(24) };
            let start = std::time::Instant::now();
            let sh = black_box(solve_live_with(&mut ws, black_box(&anchors), &lengths, seed.as_ref(), options))
                .unwrap_or_else(|e| panic!("frame {i}: {e:?}"));
            let us = start.elapsed().as_secs_f64() * 1e6;
            if i >= 0 {
                samples.push(us);
                iters += sh.stats.iterations;
            }
            check_clamps(&anchors, &sh.shape);
            if let Some(before) = seed {
                let travel = (sh.shape.spans[2].points.last().unwrap().to_owned() - *before.spans[2].points.last().unwrap()).len();
                assert!((5.0..10.0).contains(&travel));
                let max = before.points().iter().zip(sh.shape.points()).map(|(p, q)| (*p - q).len()).fold(0.0_f64, f64::max);
                assert!(max < 12.0, "frame {i} jumped {max} mm");
            }
            seed = Some(sh.shape);
        }
        samples.sort_by(f64::total_cmp);
        let percentile = |p: usize| samples[(samples.len() * p).div_ceil(100) - 1];
        println!(
            "AR4 60 Hz n={} mean iterations={:.2} p50={:.3} p95={:.3} p99={:.3} us",
            samples.len(),
            iters as f64 / samples.len() as f64,
            percentile(50),
            percentile(95),
            percentile(99)
        );
    }
    fn loaded(segments: usize) -> LiveOptions {
        LiveOptions {
            segments_per_span: segments,
            elastogravity_length_mm: Some(38.0),
            effective_radius_mm: 1.5,
            min_radius_mm: Some(100.0),
            ..LiveOptions::default()
        }
    }

    fn measured(span: &SpanShape) -> f64 {
        span.points.windows(2).map(|w| (w[1] - w[0]).len()).sum()
    }

    fn check_clamps(anchors: &[ShapeAnchor], sh: &Shape) {
        for (a, s) in anchors.windows(2).zip(&sh.spans) {
            assert!((measured(s) / s.length_mm - 1.0).abs() < 0.001);
            let p = &s.points;
            let n = p.len() - 1;
            // The public polyline snaps its last point to the anchor.
            // Also integrate the solved tangents before that snap.
            let chord = a[1].point - a[0].point;
            let steps = if a.iter().any(|anchor| anchor.direction.is_some()) {
                elastica::spacing(n, s.length_mm, s.length_mm - chord.len())
            } else {
                vec![s.length_mm / n as f64; n]
            };
            let end = s.tangents.iter().zip(steps).fold(a[0].point, |p, (&t, h)| p + t * h);
            assert!((end - a[1].point).len() < 0.01);
            for (anchor, end, along) in [(a[0], p[0], p[1] - p[0]), (a[1], p[n], p[n] - p[n - 1])] {
                assert!((end - anchor.point).len() < 0.01);
                if let Some(axis) = anchor.direction {
                    let angle = axis.cross(along).len().det_atan2(axis.dot(along));
                    assert!(angle.to_degrees() < 0.1, "{angle}");
                }
            }
        }
    }

    #[test]
    fn live_taut_deficit_and_loss_are_distinct() {
        let mut a = [tied(Vec3::ZERO), tied(Vec3::X * 100.0)];
        a[0].direction = Some(Vec3::X);
        let straight = solve_live(&a, &[100.0], None, loaded(16)).unwrap();
        let d = straight.spans[0];
        assert!(d.taut && d.kappa_max_per_mm == Some(0.0) && d.min_bend_radius_mm.is_none());
        assert!(straight.shape.spans[0].points.iter().all(|p| p.y == 0.0 && p.z == 0.0));
        a[0].direction = Some(Vec3::Y);
        let fail = solve_live(&a, &[100.0], None, loaded(16)).unwrap_err();
        assert_eq!(fail.error, LiveError::InfeasibleClamp { span: 0, anchor: 0 });
        let short = solve_live(&a, &[80.0], None, loaded(16)).unwrap_err();
        assert_eq!(short.error, LiveError::TooShort { first: 0, last: 0, deficit_mm: 20.0 });
        let d = short.spans[0];
        assert!(d.overstretch && d.slack_mm == -20.0 && d.deficit_mm == 20.0 && d.min_axial_strain == Some(0.25) && d.kappa_max_per_mm.is_none());
        let loss = solve_live(&a, &[110.0], None, LiveOptions { max_iterations: 1, ..loaded(16) }).unwrap_err();
        assert!(matches!(loss.error, LiveError::IterationLimit { .. }) && !loss.spans[0].branch_loss);
        for l in [f64::NAN, 0.0, -1.0, f64::INFINITY] {
            let bad = LiveOptions { elastogravity_length_mm: Some(l), ..loaded(16) };
            assert!(matches!(solve_live(&a, &[110.0], None, bad).unwrap_err().error, LiveError::Invalid(_)));
        }
    }

    #[test]
    fn live_refined_clamps_leave_room_for_a_nearly_taut_turn() {
        let mut anchors = [tied(Vec3::ZERO), tied(Vec3::X * 100.0)];
        anchors[0].direction = Some(v(1.0, 0.2, 0.0));
        anchors[1].direction = Some(v(1.0, -0.2, 0.0));
        let sh = solve_live(&anchors, &[100.01], None, loaded(16)).unwrap();
        check_clamps(&anchors, &sh.shape);
        let d = sh.spans[0];
        assert!(d.below_min_radius && !d.taut);
        assert!((d.max_bend_strain.unwrap() - 1.5 / d.min_bend_radius_mm.unwrap()).abs() < 1e-12);
    }

    #[test]
    fn live_sag_reverses_and_rotates_with_the_load() {
        let a = [tied(Vec3::ZERO), tied(Vec3::X * 100.0)];
        let options = loaded(32);
        let down = solve_live(&a, &[110.0], None, options).unwrap();
        assert!(down.shape.spans[0].points[16].z < -1.0);
        let up = solve_live(&a, &[110.0], Some(&down.shape), LiveOptions { gravity_world: Some([0.0, 0.0, 1.0]), ..options }).unwrap();
        let frame = Rigid3::frame(v(50.0, -25.0, 3.0), Vec3::Y, Vec3::Z).unwrap();
        let moved = moved_anchors(&a, &frame);
        let turned =
            solve_live(&moved, &[110.0], None, LiveOptions { frame: Some(frame), gravity_world: Some(frame.vector(-Vec3::Z).into()), ..options })
                .unwrap();
        let fixed = solve_live(&moved, &[110.0], Some(&turned.shape), LiveOptions { frame: Some(frame), ..options }).unwrap();
        assert!(fixed.shape.spans[0].points[16].z < moved[0].point.z - 1.0);
        for ((p, q), r) in down.shape.points().iter().zip(up.shape.points()).zip(turned.shape.points()) {
            assert!((*p - v(q.x, q.y, -q.z)).len() < 1e-3);
            assert!((frame.point(*p) - r).len() < 1e-3);
        }
    }

    #[test]
    fn live_refinement_converges_in_centreline_and_peak_curvature() {
        let a = [tied(Vec3::ZERO), tied(Vec3::X * 100.0)];
        let mut previous: Option<LiveShape> = None;
        let mut last = (f64::INFINITY, f64::INFINITY);
        for n in [16, 32, 64, 160] {
            let sh = solve_live(&a, &[112.0], previous.as_ref().map(|s| &s.shape), loaded(n)).unwrap();
            let p = &sh.shape.spans[0].points;
            assert_eq!(p.len(), n + 1);
            check_clamps(&a, &sh.shape);
            if let Some(prev) = &previous {
                // Equal material fractions, shared by all four uniform meshes.
                let q = &prev.shape.spans[0].points;
                let delta = (0..=16).map(|i| (p[i * n / 16] - q[i * (q.len() - 1) / 16]).len()).fold(0.0_f64, f64::max);
                let dk = (sh.spans[0].kappa_max_per_mm.unwrap() - prev.spans[0].kappa_max_per_mm.unwrap()).abs();
                assert!(delta < last.0 && dk < last.1, "{n} {delta} {dk} vs {last:?}");
                last = (delta, dk);
            }
            previous = Some(sh);
        }
        assert!(last.0 < 0.1 && last.1 < 1e-4, "{last:?}");
    }

    #[test]
    fn live_sliding_guide_redistributes_a_single_cut() {
        let mut a = [tied(Vec3::ZERO), tied(v(50.0, 0.0, -10.0)), tied(v(140.0, 0.0, 0.0))];
        a[1].hold = Hold::Sliding;
        let sh = solve_live(&a, &[80.0, 80.0], None, loaded(16)).unwrap();
        check_clamps(&a, &sh.shape);
        assert!((sh.shape.spans.iter().map(measured).sum::<f64>() - 160.0).abs() < 1e-7);
        assert!(sh.shape.spans[1].length_mm > 90.0);
    }

    // Three tied spans along a moving arm. Each clamp translates and the
    // intermediate clamps rotate. Timings exclude fixture generation and checks.
    fn arm(phase: f64) -> [ShapeAnchor; 4] {
        let s = phase.det_sin();
        let c = phase.det_cos();
        let mut a = [
            tied(Vec3::ZERO),
            tied(v(100.0, 5.0 * s, 6.0 * c)),
            tied(v(190.0 + 3.0 * c, 12.0 * s, 36.0 + 4.0 * s)),
            tied(v(275.0 + 4.0 * c, 24.0 * s, 26.0 + 8.0 * c)),
        ];
        for (anchor, slope) in a.iter_mut().zip([-0.45, 0.15, 0.25, 0.48]) {
            anchor.direction = Some(v(1.0, 0.06 * s, slope + 0.03 * c));
        }
        a
    }

    #[test]
    fn live_warm_arm_sweep() {
        let lengths = [110.0, 107.0, 98.0];
        let mut seed = None;
        let mut samples = Vec::new();
        for i in -32..1024 {
            let anchors = arm(f64::from(i) * std::f64::consts::TAU / 1024.0);
            let start = std::time::Instant::now();
            let sh = solve_live(&anchors, &lengths, seed.as_ref(), loaded(24)).unwrap_or_else(|e| panic!("pose {i} {e:?}"));
            let elapsed = start.elapsed().as_secs_f64() * 1e6;
            if i >= 0 {
                samples.push(elapsed);
            }
            check_clamps(&anchors, &sh.shape);
            if let Some(before) = seed {
                // One pose advances the farthest clamp by under 0.2 mm.
                let movement = before.points().iter().zip(sh.shape.points()).map(|(p, q)| (*p - q).len()).fold(0.0_f64, f64::max);
                assert!(movement < 1.0, "pose {i} jumped {movement} mm");
            }
            seed = Some(sh.shape);
        }
        samples.sort_by(f64::total_cmp);
        let percentile = |p: usize| samples[(samples.len() * p).div_ceil(100) - 1];
        println!("warm 3 × 24, n={} p50={:.3} p95={:.3} p99={:.3} us", samples.len(), percentile(50), percentile(95), percentile(99));
    }

    /// The R20 quarter circle of the #3719 fixtures: a cable of exactly 10π between clamps at
    /// (−10, 10, 12) and (10, 30, 12), leaving them along +X and +Y. At rest its least-bending
    /// shape is the quarter circle about (−10, 30, 12), whose midpoint (4.142, 15.858, 12)
    /// bulges 5.86 mm past the anchors' chord towards (1, −1, 0).
    fn r20() -> (Vec<ShapeAnchor>, Vec<f64>) {
        (
            vec![
                ShapeAnchor { point: v(-10.0, 10.0, 12.0), hold: Hold::Tied, direction: Some(v(1.0, 0.0, 0.0)) },
                ShapeAnchor { point: v(10.0, 30.0, 12.0), hold: Hold::Tied, direction: Some(v(0.0, 1.0, 0.0)) },
            ],
            vec![10.0 * std::f64::consts::PI],
        )
    }

    /// A wall `delta` mm past the anchors' chord, towards the arc's bulge: its plane parallel
    /// to the chord, the anchors' side the free one.
    fn chord_wall(delta: f64) -> Wall {
        let inv = 1.0 / 2.0f64.sqrt();
        Wall::Plane { point: v(0.0, 20.0, 12.0) + v(inv, -inv, 0.0) * delta, normal: v(-inv, inv, 0.0) }
    }

    /// Every interior node's signed height over the wall.
    fn heights(sh: &Shape, wall: &Wall) -> Vec<f64> {
        sh.spans.iter().flat_map(|span| span.points.iter().skip(1).take(span.points.len().saturating_sub(2))).map(|p| wall.clearance(*p)).collect()
    }

    #[test]
    fn a_stretch_cannot_stand_in_for_two_landings() {
        let (anchors, lengths) = r20();
        // The two clamps aim across the plane. The old split folded a free arc
        // through more than 60 degrees in one step and called it a single landing.
        let result = shape_with_wall(&anchors, &lengths, None, &chord_wall(0.586), ShapeOptions::default());
        assert!(matches!(result, Err(WallError::Unsupported(why)) if why.contains("stretch")), "{:?}", result.map(|w| w.contact));
    }

    #[test]
    fn a_pinned_stretch_does_not_depend_on_the_unit_of_length() {
        let options = ShapeOptions::default();
        let solve = |k: f64| {
            let chord = 100.0 * k;
            let anchors = [tied(v(0.0, 0.0, 0.0)), tied(v(chord, 0.0, 0.0))];
            let lengths = [chord * 1.001];
            let free = shape(&anchors, &lengths, None, options).unwrap();
            let mid = free.spans[0].points[options.segments / 2];
            let bulge = v(0.0, mid.y, mid.z);
            let wall = Wall::Plane { point: bulge * 0.7, normal: -bulge.normalized().unwrap() };
            let w = shape_with_wall(&anchors, &lengths, None, &wall, options).unwrap();
            assert!(heights(&w.shape, &wall).iter().all(|h| *h >= -1e-9 * lengths[0]));
            let c = w.contact.unwrap();
            assert_eq!((c.first, c.last), (options.segments / 2, options.segments / 2));
            let again = shape_with_wall(&anchors, &lengths, Some(&w.shape), &wall, options).unwrap();
            assert_eq!(again.contact.map(|p| (p.first, p.last)), Some((c.first, c.last)));
            // A rigid rotation about the chord fits without changing any
            // angle: no extra energy can be required to touch this plane.
            assert!((w.shape.energy - free.energy).abs() * lengths[0] < 1e-8);
            w.shape.energy * lengths[0]
        };
        let a = solve(1.0);
        for k in [0.1, 30.0] {
            let b = solve(k);
            assert!((a - b).abs() < 1e-8, "dimensionless energies {a} and {b}");
        }
    }

    #[test]
    fn a_nearly_straight_clamped_bow_can_graze_a_plane_without_a_pull() {
        let x = v(1.0, 0.0, 0.0);
        let options = ShapeOptions::default();
        let mid = options.segments / 2;
        for scale in [1.0, 0.01, 10.0] {
            let ends = [0.0, 3000.0 * scale].map(|d| ShapeAnchor { point: x * d, hold: Hold::Tied, direction: Some(x) });
            let lengths = [3000.03 * scale];
            let free = shape(&ends, &lengths, None, options).unwrap();
            // OD 2: the wall heights 7.014397 and 7.019816 include the cable's radius.
            for height in [6.014397, 6.019816] {
                let wall = Wall::Plane { point: v(0.0, 0.0, height * scale), normal: v(0.0, 0.0, -1.0) };
                assert!(wall.clearance(free.spans[0].points[mid]) < 0.0);
                let held = shape_with_wall(&ends, &lengths, None, &wall, options).unwrap();
                let contact = held.contact.unwrap();
                assert_eq!((contact.first, contact.last), (mid, mid));
                let p = held.shape.spans[0].points[mid];
                assert!((p.x - 1500.0 * scale).abs() < 1e-9 * lengths[0]);
                assert!(wall.clearance(p).abs() < 1e-9 * lengths[0]);
                assert!(heights(&held.shape, &wall).into_iter().all(|h| h >= -1e-9 * lengths[0]));
                closes(&held.shape, &ends, &lengths);
                // Both clamps point along the chord. A rotation about it changes no bend.
                assert!((held.shape.energy - free.energy).abs() * lengths[0] < 1e-10);
            }
        }
    }

    #[test]
    fn a_bow_clamped_along_its_chord_can_turn_without_an_interval_search() {
        let x = v(1.0, 0.0, 0.0);
        let ends = [0.0, 100.0].map(|d| ShapeAnchor { point: x * d, hold: Hold::Tied, direction: Some(x) });
        let options = ShapeOptions::default();
        let free = shape(&ends, &[130.0], None, options).unwrap();
        let mid = free.spans[0].points[options.segments / 2];
        let off = v(0.0, mid.y, mid.z);
        let wall = Wall::Plane { point: off * 0.5, normal: -off.normalized().unwrap() };
        let w = shape_with_wall(&ends, &[130.0], None, &wall, options).unwrap();
        assert!((w.shape.energy - free.energy).abs() < 1e-10);
        assert!(heights(&w.shape, &wall).iter().all(|h| *h >= -1e-7));
        // Count work, not wall time. The rotated minimum needs only a
        // stationarity check, not another search over possible landings.
        assert!(w.shape.iterations <= free.iterations + 2);
    }

    /// A wall that just meets the top of a clamped bow. Held in its own plane the bow is pressed
    /// flat there and is not at rest: it slips aside along the wall, by 3.4% of its length, and
    /// bends less (#36971). Before, the solve ended unsettled.
    #[test]
    fn a_bow_met_at_its_top_by_a_plane_slips_aside() {
        let (cos, sin) = (0.8, 0.6);
        let ends = [(0.0, v(cos, sin, 0.0)), (100.0, v(cos, -sin, 0.0))].map(|(x, d)| ShapeAnchor {
            point: v(x, 0.0, 0.0),
            hold: Hold::Tied,
            direction: Some(d),
        });
        let length = 130.0;
        let options = ShapeOptions::default();
        let free = shape(&ends, &[length], None, options).unwrap();
        let top = free.spans[0].points.iter().fold(0.0_f64, |h, p| h.max(p.y));
        let wall = Wall::Plane { point: v(0.0, 0.98 * top, 0.0), normal: v(0.0, -1.0, 0.0) };
        let held = shape_with_wall(&ends, &[length], None, &wall, options).unwrap();
        // The bend times the length: 6.962 free, 7.148 slipped aside, 7.175 pressed flat in its plane.
        let bend = held.shape.energy * length;
        assert!((bend - 7.148).abs() < 0.005, "{bend}");
        let aside = held.shape.spans[0].points.iter().fold(0.0_f64, |m, p| m.max(p.z.abs())) / length;
        assert!((aside - 0.034).abs() < 0.002, "{aside}");
        assert!(held.contact.is_some());
        assert!(heights(&held.shape, &wall).into_iter().all(|h| h >= -1e-6));
        closes(&held.shape, &ends, &[length]);
    }

    #[test]
    fn lifting_a_stretch_edge_cannot_release_bending_energy() {
        let (anchors, lengths) = r20();
        let wall = chord_wall(3.0);
        let w = shape_with_wall(&anchors, &lengths, None, &wall, ShapeOptions::default()).unwrap();
        let c = w.contact.unwrap();
        assert!(c.last > c.first);
        let p = &w.shape.spans[0].points;
        // Rotate one edge node around its two neighbours. This keeps both
        // lengths and all other nodes, including the clamps, exactly fixed.
        let energy = |q: &[Vec3]| {
            let t = q.windows(2).map(|w| (w[1] - w[0]).normalized().unwrap()).collect::<Vec<_>>();
            t.windows(2).map(|u| (u[0] - u[1]).len2()).sum::<f64>()
        };
        for i in [c.first, c.last] {
            let d = (p[i + 1] - p[i - 1]).normalized().unwrap();
            let r = p[i] - p[i - 1];
            let r = r - d * d.dot(r);
            for a in [-0.01_f64, 0.01] {
                let mut q = p.clone();
                q[i] += r * (a.det_cos() - 1.0) + d.cross(r) * a.det_sin();
                if wall.clearance(q[i]) > 0.0 {
                    assert!(energy(&q) >= energy(p) - 1e-12, "edge {i} needs the wall to pull");
                }
            }
        }
    }

    #[test]
    fn the_guide_bend_reads_the_actual_corner_not_the_mean_node_spacing() {
        let profile = GuideProfile { join: v(-8.0, 2.0, 0.0), along: v(1.0, 0.0, 0.0), centre: v(-8.0, -8.0, 0.0), radius: 10.0 };
        // The long straight run must not dilute the short steps around R8 + OD/2.
        let points = [-40.0, 0.0, 0.5, 1.0, 1.5].map(|s| profile.point(s)).to_vec();
        let length = points.windows(2).map(|w| (w[1] - w[0]).len()).sum();
        let span = SpanShape::from_points(length, points).unwrap();
        let cable = Shape { spans: vec![span], energy: 0.0, iterations: 0, taut: false };
        let bends = cable.bends_tighter_than(11.0);
        assert_eq!(bends.len(), 2);
        assert!(bends.iter().all(|b| (b.radius_mm - 10.0).abs() < 1e-6));
    }

    #[test]
    fn a_guide_cannot_hide_a_clamp_inside_the_support() {
        let profile = GuideProfile { join: v(-8.0, 2.0, 0.0), along: v(1.0, 0.0, 0.0), centre: v(-8.0, -8.0, 0.0), radius: 10.0 };
        let ends = [tied(v(-12.0, 1.9, 0.0)), tied(v(-12.0, 33.9, 0.0))];
        assert!(matches!(shape_along_guide(&ends, &[32.0], None, profile, ShapeOptions::default()), Err(WallError::Unsupported(_))));
    }

    #[test]
    fn capped_wall_solve_is_not_contact() {
        let (anchors, lengths) = r20();
        // Three steps settle the free quarter circle, but not the extra bend needed
        // to clear the plane. Projection alone can already put the midpoint on it.
        let wall = chord_wall(5.5);
        let options = ShapeOptions { max_iterations: 3, ..ShapeOptions::default() };
        let free = shape(&anchors, &lengths, None, options).unwrap();
        assert!(heights(&free, &wall).iter().any(|h| *h < -0.2));
        let pose = shape_with_wall(&anchors, &lengths, None, &wall, options);
        assert!(matches!(pose, Err(WallError::Unsettled { iterations: 3, .. })), "{:?}", pose.map(|w| w.contact));
    }

    #[test]
    fn a_projected_touch_still_needs_force_balance() {
        let (anchors, lengths) = r20();
        let options = ShapeOptions::default();
        let wall = chord_wall(5.5);
        let free = shape(&anchors, &lengths, None, options).unwrap();
        let on = WallOn { span: 0, held: vec![options.segments / 2], shift: 0.0 };
        let problem = Problem::new(&anchors, &lengths, Some(&free), options, Some((Support::Wall(wall), on))).unwrap();
        let mut st = problem.start(Some(&free));
        let stiffness = 2.0 * options.segments as f64 / lengths[0];
        let multipliers = |s: &State| [s.mu[0].x, s.mu[0].y, s.mu[0].z, s.reaction[0]];
        // The first iterate already closes, clears the wall and has a pushing
        // reaction. The gradient still says there is energy to lose.
        assert!(matches!(problem.solve(&mut st, 1), Err(ShapeError::Unsettled { iterations: 1, .. })));
        assert!(problem.residual(&st).iter().all(|v| v.abs() < 1e-8));
        assert!(heights(&problem.shape(&st, 1), &wall).into_iter().all(|h| h > -1e-7));
        assert!(st.reaction[0] < 0.0);
        assert!(!problem.stationary(&st, &multipliers(&st), stiffness));
        let before = problem.energy(&st);
        problem.solve(&mut st, options.max_iterations).unwrap();
        assert!(problem.energy(&st) < before);
        assert!(problem.stationary(&st, &multipliers(&st), stiffness));
    }

    #[test]
    fn a_guide_with_length_to_spare_but_no_landing_explains_why() {
        // Both clamps are on the straight support. The 20 mm chord fits, but the
        // first clamp directs the cable straight into the support.
        let profile = GuideProfile { join: v(0.0, 0.0, 0.0), along: v(1.0, 0.0, 0.0), centre: v(0.0, -2.0, 0.0), radius: 2.0 };
        let anchors = [
            ShapeAnchor { direction: Some(v(0.0, -1.0, 0.0)), ..tied(v(-30.0, 0.0, 0.0)) },
            ShapeAnchor { direction: Some(v(0.0, 1.0, 0.0)), ..tied(v(-10.0, 0.0, 0.0)) },
        ];
        let options = ShapeOptions { segments: 16, ..ShapeOptions::default() };
        let free = shape(&anchors, &[24.0], None, options).unwrap();
        assert!(profile.clearance(free.spans[0].points[1]) < -ARC_TOL);
        let err = shape_along_guide(&anchors, &[24.0], None, profile, options).unwrap_err();
        assert_eq!(err, WallError::Unsupported("no resting interval was found on the guide that fits the cable length"));
    }

    #[test]
    fn a_sliding_anchor_route_clear_of_the_wall_keeps_shapes_own_answer() {
        // A route with a sliding anchor: its free solve shares the spans' length out to where
        // the cable bends least. A wall it never touches must not un-share it — the answer is
        // the shape `shape` itself gives, the same energy to the last bit.
        let anchors = vec![
            ShapeAnchor { point: v(-10.0, 10.0, 0.0), hold: Hold::Tied, direction: Some(v(1.0, 0.0, 0.0)) },
            ShapeAnchor { point: v(0.0, 16.0, 0.0), hold: Hold::Sliding, direction: None },
            ShapeAnchor { point: v(10.0, 10.0, 0.0), hold: Hold::Tied, direction: Some(v(-1.0, 0.0, 0.0)) },
        ];
        let lengths = vec![13.0, 13.0];
        let wall = Wall::Plane { point: v(0.0, 30.0, 0.0), normal: v(0.0, -1.0, 0.0) };
        let free = shape(&anchors, &lengths, None, ShapeOptions::default()).unwrap();
        let solved = shape_with_wall(&anchors, &lengths, None, &wall, ShapeOptions::default()).unwrap();
        assert!(solved.contact.is_none());
        assert!((free.energy - solved.shape.energy).abs() < 1e-12, "free {}, wall-path {}", free.energy, solved.shape.energy);
    }

    #[test]
    fn a_wall_the_cable_would_cross_bends_it_off_and_names_the_touch() {
        let (anchors, lengths) = r20();
        // The wall 5.5 mm past the chord: the arc's 5.86 mm bulge dips 0.36 mm under it, a dip
        // narrow enough that one held point lifts the whole cable clear — the point-contact
        // regime this solve is for. A deeper, parallel dip (the wall nearer the chord) is a
        // contact interval, refused below.
        let wall = chord_wall(5.5);
        let free = shape(&anchors, &lengths, None, ShapeOptions::default()).unwrap();
        let deepest = heights(&free, &wall).into_iter().fold(f64::INFINITY, f64::min);
        assert!((-0.5..-0.2).contains(&deepest), "the free arc dips under the wall: {deepest}");
        let leaned = shape_with_wall(&anchors, &lengths, None, &wall, ShapeOptions::default()).unwrap();
        let touch = leaned.contact.expect("the cable leans on the wall");
        // Every held node of the run rests on the wall's surface.
        for &at in &leaned.shape.spans[touch.span].points[touch.first..=touch.last] {
            assert!(wall.clearance(at).abs() < 1e-6, "{at:?}");
        }
        // No node is under the plane: the lean holds the whole cable off the wall.
        for h in heights(&leaned.shape, &wall) {
            assert!(h > -1e-6, "a node sits under the wall: {h}");
        }
        // Holding the cable back can only bend it more.
        assert!(leaned.shape.energy >= free.energy - 1e-9, "free {}, leaned {}", free.energy, leaned.shape.energy);
        // Both anchors stand clear of the wall, as they were placed.
        for a in &anchors {
            assert!(wall.clearance(a.point) > 0.0);
        }
    }

    /// A cylinder of `radius` (the centreline's own clearance, no cable radius) that the free
    /// R20 arc dips `dip` mm into at its midpoint, propping from the concave side: its axis
    /// runs along z, placed so the arc's midpoint sits `radius − dip` from it. A radius below
    /// the arc's own 20 curves tighter than the arc, so the dip stays narrow — one touch
    /// holds it; a radius above 20 would have the arc curl into the cylinder along a stretch.
    fn prop_cylinder(radius: f64, dip: f64) -> Wall {
        let inv = 1.0 / 2.0f64.sqrt();
        let mid = v(4.142, 15.858, 12.0);
        let place = radius - dip;
        Wall::Cylinder { origin: mid + v(-inv, inv, 0.0) * place, axis: v(0.0, 0.0, 1.0), radius }
    }

    #[test]
    fn the_midpoint_between_wrap_nodes_uses_the_same_axis_as_the_solve() {
        let (anchors, lengths) = r20();
        // An odd mesh puts halfway between two nodes. By symmetry the wrap
        // crosses the bisector at R18 in the cable's plane, not on the chord.
        let radial = v(1.0, -1.0, 0.0).normalized().unwrap();
        let origin = v(4.142, 15.858, 0.0) - radial * (18.0 - 0.05);
        let wall = Wall::Cylinder { origin, axis: v(0.0, 0.0, 2.0), radius: 18.0 };
        let options = ShapeOptions { segments: 159, ..ShapeOptions::default() };
        let solved = shape_with_wall(&anchors, &lengths, None, &wall, options).unwrap();
        let touch = solved.contact.unwrap();
        assert_eq!(touch.first + touch.last, options.segments);
        let at = touch.midpoint(&solved.shape, &wall).unwrap();
        let expected = origin + radial * 18.0 + v(0.0, 0.0, 12.0);
        assert!((at - expected).len() < 1e-6, "{at:?} against {expected:?}");
    }

    #[test]
    fn pulling_a_cable_taut_cannot_move_it_through_a_cylinder() {
        let x = v(1.0, 0.0, 0.0);
        let anchors = |d: f64| [tied(-x * d), tied(x * d)];
        let o = ShapeOptions::default();
        let s = shape(&anchors(10.0), &[21.0], None, o).unwrap();
        let mid = s.spans[0].points[o.segments / 2];
        let up = v(0.0, mid.y, mid.z).normalized().unwrap();
        let wall = Wall::Cylinder { origin: up * 1.5, axis: x.cross(up), radius: 0.5 };
        let start = shape_with_wall(&anchors(10.0), &[21.0], Some(&s), &wall, o).unwrap();
        assert!(start.contact.is_none());
        let end = shape_with_wall(&anchors(10.5), &[21.0], Some(&start.shape), &wall, o);
        assert!(matches!(end,Err(WallError::Unsupported(why)) if why.contains("wrap")), "{end:?}");
    }

    #[test]
    fn a_point_touch_does_not_borrow_the_walls_curvature() {
        let (anchors, lengths) = r20();
        let o = ShapeOptions::default();
        let free = shape(&anchors, &lengths, None, o).unwrap();
        let p = &free.spans[0].points;
        let i = o.segments / 2;
        let t = (p[i + 1] - p[i]).normalized().unwrap();
        let z = v(0.0, 0.0, 1.0);
        let origin = p[i] + t * 0.08 - t.cross(z) * (1.0_f64 - 0.08 * 0.08).sqrt();
        let wall = Wall::Cylinder { origin, axis: z, radius: 1.000001 };
        assert!(wall.segment_clearance(p[i], p[i + 1]) < -0.003);
        // The chord next to a point contact on this R20 cable can dip by
        // about h²/(8*20) = 0.00024, not the R1 wall's 0.0048 mm.
        let s = shape_with_wall(&anchors, &lengths, None, &wall, o).unwrap();
        let c = s.contact.expect("the free arc crosses the wall");
        assert_eq!(c.first, c.last);
        let pts = &s.shape.spans[0].points;
        assert!(pts.windows(2).all(|w| wall.segment_clearance(w[0], w[1]) >= -0.0003));
        let length = pts.windows(2).map(|w| (w[1] - w[0]).len()).sum::<f64>();
        assert!((length - lengths[0]).abs() < 1e-8);
        let q = pts[c.first];
        let tangent = (pts[c.first + 1] - pts[c.first - 1]).normalized().unwrap();
        assert!(tangent.dot(q - origin).abs() < 1e-4);
    }

    #[test]
    fn a_rounded_wall_props_the_cables_bend_open_at_the_touch() {
        let (anchors, lengths) = r20();
        let options = ShapeOptions::default();
        let free = shape(&anchors, &lengths, None, options).unwrap();
        let wall = prop_cylinder(15.0, 0.05);
        // The free arc dips under the cylinder's surface at its midpoint.
        let deepest = heights(&free, &wall).into_iter().fold(f64::INFINITY, f64::min);
        assert!((-0.1..-0.02).contains(&deepest), "the free arc dips: {deepest}");
        let leaned = shape_with_wall(&anchors, &lengths, None, &wall, options).unwrap();
        let touch = leaned.contact.expect("the cable leans on the rounded wall");
        for &at in &leaned.shape.spans[touch.span].points[touch.first..=touch.last] {
            assert!(wall.clearance(at).abs() < 1e-6, "{at:?}");
        }
        for h in heights(&leaned.shape, &wall) {
            assert!(h > -1e-6, "a node sits inside the cylinder: {h}");
        }
        assert!(leaned.shape.energy >= free.energy - 1e-9, "free {}, leaned {}", free.energy, leaned.shape.energy);
        // The propping: a cable leaning on a rounded wall cannot bend tighter than the wall
        // where it touches — its centreline keeps at least the wall's own radius there, the
        // cylinder's surface curving away under it no faster.
        let leaned_bend = leaned
            .shape
            .bends()
            .into_iter()
            .filter(|b| b.span == touch.span && b.node >= touch.first && b.node <= touch.last)
            .map(|b| b.radius_mm)
            .fold(f64::INFINITY, f64::min);
        assert!(leaned_bend >= 15.0 * 0.95, "the touch's bend: {leaned_bend}");
    }

    #[test]
    fn a_rounded_wall_moved_past_the_cable_is_never_touched() {
        let (anchors, lengths) = r20();
        let options = ShapeOptions::default();
        let free = shape(&anchors, &lengths, None, options).unwrap();
        // The same cylinder 3 mm deeper: the free arc already stands clear of it.
        let wall = prop_cylinder(15.0, -3.0);
        assert!(heights(&free, &wall).into_iter().fold(f64::INFINITY, f64::min) > 0.0);
        let solved = shape_with_wall(&anchors, &lengths, None, &wall, options).unwrap();
        assert!(solved.contact.is_none());
        assert!((solved.shape.energy - free.energy).abs() < 1e-12, "the same solve, untouched");
    }

    #[test]
    fn a_wall_across_a_sliding_anchors_spans_is_solved_as_one() {
        // The eye fixes a point, not a share of the cable. The ceiling changes
        // both shares, without moving the eye to the point of contact.
        let anchors = vec![
            ShapeAnchor { point: v(-10.0, 10.0, 0.0), hold: Hold::Tied, direction: None },
            ShapeAnchor { point: v(0.0, 16.0, 0.0), hold: Hold::Sliding, direction: None },
            ShapeAnchor { point: v(10.0, 10.0, 0.0), hold: Hold::Tied, direction: None },
        ];
        let lengths = vec![13.0, 13.0];
        // The wall the free solve's fold dips under: a plane over the sliding anchor's bow,
        // the cable's own side below it (the anchors at y = 10 stand clear).
        let wall = Wall::Plane { point: v(0.0, 16.4, 0.0), normal: v(0.0, -1.0, 0.0) };
        let free = shape(&anchors, &lengths, None, ShapeOptions::default()).unwrap();
        assert!(deepest_crossing(&free, Support::Wall(wall)).is_some_and(|(_, _, depth)| depth < 0.0), "the free solve dips");
        let leaned = shape_with_wall(&anchors, &lengths, None, &wall, ShapeOptions::default()).unwrap();
        // The touch on the ceiling: the bow pressed to one point, the run's whole length
        // still held (the shares redistributed by the wall's own hold), the answer's spans
        // the route's own two.
        let touch = leaned.contact.expect("the cable leans on the ceiling");
        assert_eq!(touch.first, touch.last, "a touch, its ends meeting");
        let at = leaned.shape.spans[touch.span].points[touch.first];
        assert!(wall.clearance(at).abs() < 1e-6, "the touch is on the ceiling: {at:?}");
        let held: f64 = leaned.shape.spans.iter().map(|sp| sp.length_mm).sum();
        assert!((held - 26.0).abs() < 1e-9, "the run's whole length: {held}");
        assert_eq!(leaned.shape.spans.len(), 2, "the route's own two spans");
        assert_eq!(leaned.shape.spans[0].points.last(), Some(&anchors[1].point));
        assert_eq!(leaned.shape.spans[1].points.first(), Some(&anchors[1].point));
        for sp in &leaned.shape.spans {
            for p in &sp.points {
                assert!(wall.clearance(*p) >= -1e-7, "a node through the ceiling: {p:?}");
            }
        }
    }

    #[test]
    #[ignore = "the band map, run by hand when the convergence work moves: 30 s of solves"]
    fn probe_band_map() {
        // The convergence band, mapped: which dips the interval solve holds and which come
        // back honestly unsettled. The open work's own record.
        let (anchors, lengths) = r20();
        for delta in [0.36, 0.8, 1.0, 1.2, 1.5, 2.0, 2.5, 3.0, 4.0, 4.86] {
            let wall = chord_wall(delta);
            let r = shape_with_wall(&anchors, &lengths, None, &wall, ShapeOptions::default());
            let desc = match &r {
                Ok(w) => format!("contact {}..{}", w.contact.map(|c| c.first).unwrap_or(0), w.contact.map(|c| c.last).unwrap_or(0)),
                Err(e) => format!("{e:?}"),
            };
            eprintln!("delta {delta}: {desc}");
        }
    }

    #[test]
    fn the_folds_tight_corner_is_a_touch_not_a_wrap() {
        // The engine's hairpin fixture, retold at the unit level: A(0,10)+Y, B(0,30)−Y, the
        // length 60; the R0.5 cylinder 2.4 below the fold's own tip. The fold's free bend
        // 7.63 mm would pinch the corner - and under the fixed tolerance the wrap cannot
        // stand clear: refused with the reason, never a contact that hangs through.
        let anchors = vec![
            ShapeAnchor { point: v(0.0, 10.0, 12.0), hold: Hold::Tied, direction: Some(v(0.0, 1.0, 0.0)) },
            ShapeAnchor { point: v(-7.76, 28.98, 12.0), hold: Hold::Tied, direction: Some(v(0.0, -1.0, 0.0)) },
        ];
        let lengths = vec![60.0];
        let wall = Wall::Cylinder { origin: v(-0.41, 41.69, 12.0), axis: v(0.0, 0.0, 1.0), radius: 2.5 };
        // The strict gate's own verdict: the fold's tight wrap would hang its arcs past
        // the fixed tolerance, and the pose is refused with the reason - the cable through
        // the wall is never a contact, and a wrap that cannot stand clear is not held.
        let refused = shape_with_wall(&anchors, &lengths, None, &wall, ShapeOptions::default()).unwrap_err();
        assert!(
            matches!(refused, WallError::Unsupported(why) if why.contains("stretch the hold cannot keep")),
            "the tight corner's wrap refused with its reason: {refused:?}"
        );
    }

    /// The fixed-cut reference (guide/FIXED-LENGTH.md): the same 104 mm of OD4 cable, the
    /// eyes at A = (−48, 2) and B = 55(cos α, sin α), the guide's top-right corner rounded at
    /// R0.5 or R8, the hinge swept +15° to −60°. The R8 guide props the cable round its
    /// corner (the bend keeping the corner's own 10 mm); the R0.5 guide pinches it past
    /// −29.30669°, short by the reference's own numbers.
    #[test]
    fn a_guide_of_no_radius_is_said_so() {
        // The guide's own geometry is checked before any of it: a corner of no radius is not
        // a guide, and the reason is the reply's own.
        let profile = GuideProfile { join: v(-1.0, 2.0, 0.0), along: v(1.0, 0.0, 0.0), centre: v(-1.0, -1.0, 0.0), radius: 0.0 };
        let anchors = vec![
            ShapeAnchor { point: v(-48.0, 2.0, 0.0), hold: Hold::Tied, direction: None },
            ShapeAnchor { point: v(55.0, 0.0, 0.0), hold: Hold::Tied, direction: None },
        ];
        let err = shape_along_guide(&anchors, &[104.0], None, profile, ShapeOptions::default()).unwrap_err();
        assert_eq!(err, WallError::Unsupported("a guide's corner radius must be a finite mm above 0"));
    }

    #[test]
    fn a_straight_cable_touches_between_nodes_and_along_the_face() {
        let guide = GuideProfile::over_edge(Vec3::ZERO, v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), 8.0, 2.0).unwrap();
        // (-2, 0) is 50 mm from the first eye. The radius (6, 8) is normal to (4, -3).
        let eyes = |dy| [tied(v(-42.0, 30.0 + dy, 0.0)), tied(v(42.0, -33.0 + dy, 0.0))];
        for segments in [160, 210] {
            let options = ShapeOptions { segments, ..ShapeOptions::default() };
            let solve = |dy| shape_along_guide(&eyes(dy), &[105.0], None, guide, options);
            let wall = Wall::Cylinder { origin: guide.centre, axis: v(0.0, 0.0, 1.0), radius: 10.0 };
            for solved in [solve(0.0).unwrap(), shape_with_wall(&eyes(0.0), &[105.0], None, &wall, options).unwrap()] {
                let contact = solved.contact.expect("the tangent point is not necessarily a mesh node");
                let (from, to) = contact.endpoints(&solved.shape).unwrap();
                assert_eq!(from, to);
                assert!((from - v(-2.0, 0.0, 0.0)).len() < 1e-9);
                assert_eq!(solved.shape.length_mm(), 105.0);
                assert!(solved.shape.bends().is_empty());
            }
            assert!(solve(0.001).unwrap().contact.is_none());
            assert!(solve(-0.001).is_err());
        }
        for end in [-20.0, 4.0] {
            let eyes = [tied(v(-40.0, 2.0, 0.0)), tied(v(end, 2.0, 0.0))];
            let held = shape_along_guide(&eyes, &[40.0 + end], None, guide, ShapeOptions::default()).unwrap();
            let c = held.contact.expect("lies on the face up to the eye or the join");
            let (a, b) = c.endpoints(&held.shape).unwrap();
            assert_eq!(a, eyes[0].point);
            assert!((b - v(end.min(-8.0), 2.0, 0.0)).len() < 1e-9);
            assert!((c.midpoint_on(&held.shape, Support::Guide(guide)).unwrap() - (a + b) * 0.5).len() < 1e-9);
        }
    }

    #[test]
    fn splitting_a_straight_landing_does_not_move_the_cable_or_change_a_bend() {
        let g = GuideProfile::over_edge(Vec3::ZERO, Vec3::X, Vec3::Y, 8.0, 2.0).unwrap();
        let opts = ShapeOptions::default();
        let check = |mut points: [Vec3; 3], mut start: Vec3, mut end: Vec3| {
            for _ in 0..2 {
                let lengths = [(points[1] - points[0]).len(), (points[2] - points[1]).len()];
                let eyes = points.map(tied);
                let free = shape(&eyes, &lengths, None, opts).unwrap();
                let held = shape_along_guide(&eyes, &lengths, None, g, opts).unwrap();
                assert_eq!(free.points(), held.shape.points());
                let c = held.contact.unwrap();
                let (a, b) = c.endpoints(&held.shape).unwrap();
                assert!((a - start).len() < 1e-9 && (b - end).len() < 1e-9);
                let mid = c.midpoint_on(&held.shape, Support::Guide(g)).unwrap();
                assert!((mid - (start + end) * 0.5).len() < 1e-9);
                if let Some(turn) = free.tightest() {
                    assert!(c.includes(&turn));
                    assert_eq!(held.shape.tightest().unwrap().radius_mm, turn.radius_mm);
                }
                points.reverse();
                std::mem::swap(&mut start, &mut end);
            }
        };
        let flat = [v(-40.0, 2.0, 0.0), v(-20.0, 2.0, 0.0), v(-10.0, 2.0, 0.0)];
        check(flat, flat[0], flat[2]);
        let p = v(-2.0, 0.0, 0.0);
        check([v(-42.0, 30.0, 0.0), p, v(42.0, -33.0, 0.0)], p, p);
        // Just 0.01 mm of contact after the eye. Moving the first node to
        // the join would almost halve the measured radius there.
        let eye = v(-8.01, 2.0, 0.0);
        check([v(-18.01, 2.5, 0.0), eye, v(41.99, 2.0, 0.0)], eye, g.join);
    }

    #[test]
    fn a_repeated_anchor_between_two_landings_keeps_one_landing() {
        let g = GuideProfile::over_edge(Vec3::ZERO, Vec3::X, Vec3::Y, 8.0, 2.0).unwrap();
        let opts = ShapeOptions::default();
        let points = [v(-40.0, 2.0, 0.0), v(-20.0, 2.0, 0.0), v(-20.0, 2.0, 0.0), v(-10.0, 2.0, 0.0)];
        let lengths = [20.0, 0.0, 10.0];
        let eyes = points.map(tied);
        let free = shape(&eyes, &lengths, None, opts).unwrap();
        let held = shape_along_guide(&eyes, &lengths, None, g, opts).unwrap();
        assert_eq!(free.points(), held.shape.points());
        let c = held.contact.unwrap();
        let (a, b) = c.endpoints(&held.shape).unwrap();
        assert!((a - points[0]).len() < 1e-9 && (b - points[3]).len() < 1e-9);
        let mid = c.midpoint_on(&held.shape, Support::Guide(g)).unwrap();
        assert!((mid - (points[0] + points[3]) * 0.5).len() < 1e-9);
        // Two landings the support does not hold are still one shape: the
        // longer landing is the contact, and the lifted span between them
        // costs nothing.
        let off = v(-15.0, 30.0, 0.0);
        let apart = [points[0], points[1], off, v(-14.0, 2.0, 0.0), v(-10.0, 2.0, 0.0)];
        let lengths = [20.0, (off - apart[1]).len(), (apart[3] - off).len(), 4.0];
        let free = shape(&apart.map(tied), &lengths, None, opts).unwrap();
        let held = shape_along_guide(&apart.map(tied), &lengths, None, g, opts).unwrap();
        assert_eq!(free.points(), held.shape.points());
        let (a, b) = held.contact.unwrap().endpoints(&held.shape).unwrap();
        assert!((a - apart[0]).len() < 1e-9 && (b - apart[1]).len() < 1e-9);
    }

    #[test]
    fn two_landings_on_a_wall_keep_the_shape_and_report_one() {
        // Eyes along a wall with two spans lifted off it: a second straight
        // touch is no reason to throw the solved shape away. The landings
        // being equal, the first is the contact.
        let opts = ShapeOptions::default();
        let wall = Wall::Plane { point: Vec3::ZERO, normal: v(0.0, 1.0, 0.0) };
        let eyes = [v(0.0, 0.0, 0.0), v(50.0, 0.0, 0.0), v(75.0, 30.0, 0.0), v(100.0, 0.0, 0.0), v(150.0, 0.0, 0.0)];
        let slant = v(25.0, 30.0, 0.0).len();
        let lengths = [50.0, slant, slant, 50.0];
        let free = shape(&eyes.map(tied), &lengths, None, opts).unwrap();
        let held = shape_with_wall(&eyes.map(tied), &lengths, None, &wall, opts).unwrap();
        assert_eq!(free.points(), held.shape.points());
        let (a, b) = held.contact.unwrap().endpoints(&held.shape).unwrap();
        assert!((a - eyes[0]).len() < 1e-9 && (b - eyes[1]).len() < 1e-9);
        // The same landings on a guide's face read the same way.
        let g = GuideProfile::over_edge(Vec3::ZERO, Vec3::X, Vec3::Y, 8.0, 2.0).unwrap();
        let eyes = eyes.map(|p| p + v(-170.0, 2.0, 0.0));
        let free = shape(&eyes.map(tied), &lengths, None, opts).unwrap();
        let held = shape_along_guide(&eyes.map(tied), &lengths, None, g, opts).unwrap();
        assert_eq!(free.points(), held.shape.points());
        let (a, b) = held.contact.unwrap().endpoints(&held.shape).unwrap();
        assert!((a - eyes[0]).len() < 1e-9 && (b - eyes[1]).len() < 1e-9);
    }

    #[test]
    fn a_loaded_contact_stays_reported_beside_a_straight_landing() {
        // The hinge's wrap the round holds, with a taut span lying on the
        // flat before it: the loaded contact is the one reported, and the
        // shape is the solve's own.
        let opts = ShapeOptions::default();
        let g = GuideProfile::over_edge(Vec3::ZERO, Vec3::X, Vec3::Y, 8.0, 2.0).unwrap();
        let angle = -30.0_f64.to_radians();
        let eyes = [tied(v(-100.0, 2.0, 12.0)), tied(v(-48.0, 2.0, 12.0)), tied(v(55.0 * angle.det_cos(), 55.0 * angle.det_sin(), 12.0))];
        let lengths = [52.0, 104.0];
        let held = shape_along_guide(&eyes, &lengths, None, g, opts).unwrap();
        let c = held.contact.unwrap();
        assert_eq!(c.span, 1);
        for (k, &at) in (c.first..).zip(&held.shape.spans[1].points[c.first..=c.last]) {
            assert!(g.clearance(at).abs() < 1e-3, "node {k} off the guide");
        }
        // The taut landing lies on the flat, unreported.
        assert!(held.shape.spans[0].points.iter().all(|&p| (p.y - 2.0).abs() < 1e-9));
    }

    #[test]
    fn a_guide_can_cost_length_before_the_first_mesh_node() {
        let g = GuideProfile::over_edge(Vec3::ZERO, Vec3::X, Vec3::Y, 0.5, 2.0).unwrap();
        let b = g.join + v(600.0, -800.0, 0.0);
        let d = b - g.centre;
        let tangent = (d.len2() - g.radius * g.radius).sqrt();
        let phi = d.y.det_atan2(d.x) + tangent.det_atan2(g.radius);
        let deficit = tangent + g.radius * (std::f64::consts::FRAC_PI_2 - phi) - 1000.0;
        for eyes in [[tied(g.join), tied(b)], [tied(b), tied(g.join)]] {
            let err = shape_along_guide(&eyes, &[1000.0], None, g, ShapeOptions::default()).unwrap_err();
            assert!(matches!(err, WallError::GuideTooShort { first: 0, last: 0, deficit_mm } if (deficit_mm - deficit).abs() < 1e-8));
        }
    }

    #[test]
    fn picking_further_along_the_same_edge_keeps_the_touch() {
        let angle = -std::f64::consts::PI / 12.0;
        let ends = [tied(v(-48.0, 2.0, 0.0)), tied(v(55.0 * angle.det_cos(), 55.0 * angle.det_sin(), 0.0))];
        let touch = |z| {
            let profile = GuideProfile::over_edge(v(0.0, 0.0, z), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), 0.5, 2.0).unwrap();
            let w = shape_along_guide(&ends, &[104.0], None, profile, ShapeOptions::default()).unwrap();
            w.contact.unwrap().midpoint_on(&w.shape, Support::Guide(profile)).unwrap()
        };
        assert!((touch(0.0) - touch(50.0)).len() < 1e-8);
    }

    #[test]
    fn repeating_a_shallow_touch_keeps_the_same_contact() {
        let a = 2.0_f64.to_radians();
        let ends = [tied(v(-48.0, 2.0, 0.0)), tied(v(55.0 * a.det_cos(), 55.0 * a.det_sin(), 0.0))];
        for radius in [0.5, 8.0] {
            let g = GuideProfile::over_edge(Vec3::ZERO, Vec3::X, Vec3::Y, radius, 2.0).unwrap();
            let solve = |seed| shape_along_guide(&ends, &[104.0], seed, g, ShapeOptions::default()).unwrap();
            let first = solve(None);
            let again = solve(Some(&first.shape));
            let at = |w: &WallShape| w.contact.unwrap().midpoint_on(&w.shape, Support::Guide(g)).unwrap();
            assert!((at(&first) - at(&again)).len() < 1e-6);
        }
    }

    #[test]
    fn an_isolated_guide_touch_can_fall_at_the_join_or_between_stations() {
        let guide = GuideProfile::over_edge(Vec3::ZERO, v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), 8.0, 2.0).unwrap();
        for deg in [2.0_f64, -41.0, -47.0, -52.0, -53.0, -58.0, -59.0] {
            let a = deg.to_radians();
            let ends = [tied(v(-48.0, 2.0, 0.0)), tied(v(55.0 * a.det_cos(), 55.0 * a.det_sin(), 0.0))];
            let solve = |segments| {
                let opts = ShapeOptions { segments, ..ShapeOptions::default() };
                let w = shape_along_guide(&ends, &[104.0], None, guide, opts).unwrap();
                let c = w.contact.unwrap();
                assert_eq!(c.first, c.last, "a single touch at {deg} degrees");
                let sp = &w.shape.spans[0];
                assert_eq!(sp.length_mm, 104.0);
                assert!(sp.points.iter().all(|&p| guide.clearance(p) >= -1e-7));
                assert!(guide.clearance(sp.points[c.first]).abs() < 1e-7);
                assert!(touch_slope(sp, c.first, Support::Guide(guide)).unwrap().0.abs() <= 1e-7);
                assert!(w.shape.tightest().unwrap().radius_mm > guide.radius);
                sp.points[c.first]
            };
            assert!((solve(160) - solve(320)).len() < 0.001, "touch at {deg} degrees");
        }
    }

    #[test]
    fn the_fixed_cut_reference_r8_props_and_r05_pinches() {
        for (rounding, pinches) in [(0.5, true), (8.0, false)] {
            let h = rounding + 2.0;
            let profile = GuideProfile { join: v(-rounding, 2.0, 0.0), along: v(1.0, 0.0, 0.0), centre: v(-rounding, -rounding, 0.0), radius: h };
            for deg in [15.0_f64, 0.0, -17.0, -29.0, -45.0, -60.0] {
                // The eye's own station, each swept angle's cosine and sine written out
                // (no trigonometry call in a test either): 55·(cos α, sin α).
                let b = match deg {
                    15.0 => v(53.148075, 14.234249, 0.0),
                    0.0 => v(55.0, 0.0, 0.0),
                    -17.0 => v(52.594521, -16.068574, 0.0),
                    -29.0 => v(48.113003, -26.652170, 0.0),
                    -45.0 => v(38.890873, -38.890873, 0.0),
                    _ => v(27.5, -47.631397, 0.0),
                };
                let anchors = vec![
                    ShapeAnchor { point: v(-48.0, 2.0, 0.0), hold: Hold::Tied, direction: None },
                    ShapeAnchor { point: b, hold: Hold::Tied, direction: None },
                ];
                let lengths = vec![104.0];
                let solved = shape_along_guide(&anchors, &lengths, None, profile, ShapeOptions::default());
                match solved {
                    Ok(w) => {
                        // The R8 guide holds every pose of the sweep; the R0.5 holds only
                        // the poses before its pinch at −29.30669°.
                        if pinches && deg < -29.30669 {
                            panic!("the near-sharp guide pinches at {deg}°, not holds: contact {:?}", w.contact.map(|c| (c.first, c.last)));
                        }
                        // The loaded phase must hold a contact at all - a free answer
                        // there is a regression the old test would have let pass.
                        if !pinches && deg <= -29.0 {
                            assert!(w.contact.is_some(), "the loaded pose holds: {deg}°, {w:?}");
                        }
                        let Some(touch) = w.contact else { continue };
                        // The tangent–arc–tangent construction bounds length, not
                        // equilibrium. A pinned rod can take a gentler bend and
                        // touch once. Forcing it to wrap would apply a couple.
                        let sp = &w.shape.spans[touch.span];
                        assert!(sp.points.iter().all(|p| profile.clearance(*p) >= -1e-7));
                        assert!(profile.clearance(sp.points[touch.first]).abs() < 1e-7);
                        if deg <= -29.0 {
                            assert_eq!(touch.first, touch.last, "a pinned touch at {deg}°");
                            let bend = w.shape.tightest().unwrap().radius_mm;
                            assert!(bend > h, "the bow is gentler than the corner: {bend} at {deg}°");
                            // Four successive nodes tracking a planar circle
                            // alone cost two turns of energy h_step / radius².
                            // The entire R8 bow at −29° costs less than that.
                            if !pinches && deg == -29.0 {
                                assert!(w.shape.energy < 2.0 * sp.length_mm / (sp.tangents.len() as f64 * h * h));
                            }
                        }
                    }
                    Err(WallError::GuideTooShort { deficit_mm, .. }) => {
                        // The pinch: past −29.30669° the R0.5 guide's own budget exceeds the
                        // cut, at −60° by the reference's 0.96510 mm.
                        assert!(pinches, "the R8 guide never pinches in the sweep: {deg}°");
                        assert!(deg < -29.30669, "the pinch starts past −29.30669°, not at {deg}°");
                        if deg == -60.0 {
                            assert!((deficit_mm - 0.96510).abs() < 2e-3, "the reference's own shortfall at −60°: {deficit_mm}");
                        }
                    }
                    Err(e) => panic!("an answer not honestly given at {deg}°: {e:?}"),
                }
            }
        }
    }

    #[test]
    fn a_resolved_guide_wrap_has_the_corners_curvature() {
        // An R20 free bend pressed 0.05 mm into a concentric-side R18
        // corner. Scale to the same R8 + OD/2 guide as the fixed cut.
        let (mut anchors, lengths) = r20();
        let scale = 10.0 / 18.0;
        for a in &mut anchors {
            a.point = a.point * scale;
        }
        let q = (2.0 + 0.05) * std::f64::consts::FRAC_1_SQRT_2;
        let centre = v(-10.0 + q, 30.0 - q, 12.0) * scale;
        let profile = GuideProfile { join: centre - v(0.0, 10.0, 0.0), centre, along: v(1.0, 0.0, 0.0), radius: 10.0 };
        let solved = shape_along_guide(&anchors, &[lengths[0] * scale], None, profile, ShapeOptions::default()).unwrap();
        let c = solved.contact.unwrap();
        let points = &solved.shape.spans[0].points;
        assert!((points[c.first] - points[c.last]).len() > 0.5);
        assert!(points[c.first..=c.last].iter().all(|p| profile.clearance(*p).abs() < 1e-7));
        let inside = solved.shape.bends().into_iter().filter(|b| b.node > c.first && b.node < c.last).collect::<Vec<_>>();
        assert!(!inside.is_empty());
        assert!(inside.iter().all(|b| (b.radius_mm - 10.0).abs() < 1e-5));
    }

    #[test]
    fn the_scale_record_no_node_through_the_wall_at_any_length() {
        // The review's own minimal contrast, now its own assertion: the R20 dip fixture
        // scaled sixteen times - 502 mm of cable, the wall's placement scaled with it,
        // the same shape. The tolerance is a fixed mm, the same at any cable length:
        // before it the gate read the node spacing, and this fixture's answer carried
        // 5.6 mm through the wall with the reply calling it a contact.
        let k = 16.0;
        let anchors = vec![
            ShapeAnchor { point: v(-10.0 * k, 10.0 * k, 12.0), hold: Hold::Tied, direction: Some(v(1.0, 0.0, 0.0)) },
            ShapeAnchor { point: v(10.0 * k, 30.0 * k, 12.0), hold: Hold::Tied, direction: Some(v(0.0, 1.0, 0.0)) },
        ];
        let lengths = vec![10.0 * std::f64::consts::PI * k];
        let inv = 1.0 / 2.0f64.sqrt();
        let wall = Wall::Plane { point: v(0.0, 20.0 * k, 12.0) + v(inv, -inv, 0.0) * 2.0 * k, normal: v(-inv, inv, 0.0) };
        let solved = shape_with_wall(&anchors, &lengths, None, &wall, ShapeOptions::default());
        match solved {
            Ok(w) => {
                // No node through the wall past the fixed tolerance - a contact is a
                // contact, not a cable hanging through the wall by a spacing's worth.
                w.contact.expect("an interval at this scale");
                let worst = w.shape.spans.iter().flat_map(|sp| sp.points.iter()).map(|p| wall.clearance(*p)).fold(f64::INFINITY, f64::min);
                assert!(worst >= -ARC_TOL, "no node through the wall: {worst} vs -{ARC_TOL}");
            }
            Err(e) => panic!("the scale record expected the interval answer, got {e:?}"),
        }
    }

    #[test]
    fn the_bow_stays_on_the_installed_side_as_the_wall_moves() {
        // Mirror images have identical energy. Returning the other one
        // half way through a motion would invent a displacement and can
        // move the cable straight through a neighbouring part.
        let (anchors, lengths) = r20();
        let mut seed: Option<Shape> = None;
        let mut bows = Vec::new();
        for k in 0..8 {
            let w = chord_wall(3.0 + k as f64 * 0.25);
            let sh = shape_with_wall(&anchors, &lengths, seed.as_ref(), &w, ShapeOptions::default()).unwrap();
            let touch = sh.contact.expect("the interval holds");
            let mid = (touch.first + touch.last) / 2;
            let bow = sh.shape.spans[touch.span].points[mid].z - 12.0;
            bows.push(bow);
            seed = Some(sh.shape);
        }
        assert!(bows.windows(2).all(|w| w[0] * w[1] > 0.0), "{bows:?}");
    }

    #[test]
    fn the_contact_rows_jacobian_matches_the_residuals_turn() {
        let wall = Wall::Cylinder { origin: v(0.0, 0.0, 0.0), axis: v(0.0, 0.0, 1.0), radius: 10.0 };
        // A helical seed: 40 nodes rising along the cylinder, one turn.
        let n = 40;
        let mut points = Vec::with_capacity(n);
        for k in 0..n {
            let a = k as f64 / (n - 1) as f64 * std::f64::consts::TAU;
            points.push(v(10.0 * a.det_cos(), 10.0 * a.det_sin(), 6.0 * k as f64 / (n - 1) as f64));
        }
        let polyline: f64 = points.windows(2).map(|w| (w[1] - w[0]).len()).sum();
        let seed = Shape { spans: vec![SpanShape::from_points(polyline, points.clone()).unwrap()], energy: 0.0, iterations: 0, taut: false };
        let anchors = vec![
            ShapeAnchor { point: points[0], hold: Hold::Tied, direction: None },
            ShapeAnchor { point: points[n - 1], hold: Hold::Tied, direction: None },
        ];
        let held = WallOn { span: 0, held: (5..n - 5).step_by(4).collect(), shift: 0.0 };
        let problem = Problem::new(&anchors, &[polyline], Some(&seed), ShapeOptions::default(), Some((Support::Wall(wall), held.clone()))).unwrap();
        let mut st = problem.start(Some(&seed));
        st.reaction.fill(-1.0);
        let (h, _, a) = problem.model(&st);
        let nx = problem.unknowns;
        // Every actual clearance row, including both lift-off nodes.
        let eps = 1e-5;
        for j in 0..n {
            let Some(cj) = problem.tangent_col[0].get(j).copied().flatten() else { continue };
            let t0 = st.t[0][j];
            let (u, v) = tangent_basis(t0);
            for (dir, col) in [(u, cj), (v, cj + 1)] {
                let perturb = |sign: f64| {
                    let mut t = st.t.clone();
                    t[0][j] = (t0 + dir * (sign * eps)).normalized().filter(|q| q.is_finite()).unwrap_or(t0);
                    problem.residual(&State { t, mu: st.mu.clone(), reaction: st.reaction.clone() })
                };
                let rp = perturb(1.0);
                let rm = perturb(-1.0);
                // Check the change of normal too: a constant normal at a
                // cylinder would give the right Jacobian but wrong stability.
                let d = 1e-3;
                let lagrangian = |x: f64| {
                    let mut q = State { t: st.t.clone(), mu: st.mu.clone(), reaction: st.reaction.clone() };
                    q.t[0][j] = (t0 + dir * x).normalized().unwrap();
                    problem.energy(&q) - problem.residual(&q)[problem.closure_count()..].iter().sum::<f64>()
                };
                let second = (lagrangian(d) - 2.0 * lagrangian(0.0) + lagrangian(-d)) / (d * d);
                assert!((h[col * nx + col] - second).abs() < 1e-4, "{j} {col} {second}");
                for (idx, name) in held.held.iter().enumerate() {
                    let row = problem.closure_count() + idx;
                    let numeric = (rp[row] - rm[row]) / (2.0 * eps);
                    let analytic = a[row * nx + col];
                    assert!(
                        (numeric - analytic).abs() < 1e-4 * numeric.abs().max(1.0),
                        "contact {name} Jacobian at segment {j} column {col}: analytic {analytic:.9}, numeric {numeric:.9}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_stretch_rests_node_by_node_not_two_touches_spanned() {
        // The stretch the reply names is one the cable rests on, every node between its ends
        // on the wall's surface — not two touches with a hovering middle spanned as one
        // stretch. (A single plane's dip is one contiguous stretch by geometry; the probe
        // that became this test checked the deep dip's solved interior and found it resting
        // to the last node.)
        let (anchors, lengths) = r20();
        let wall = chord_wall(3.0);
        let leaned = shape_with_wall(&anchors, &lengths, None, &wall, ShapeOptions::default()).unwrap();
        let touch = leaned.contact.unwrap();
        for (k, &at) in (touch.first..).zip(&leaned.shape.spans[touch.span].points[touch.first..=touch.last]) {
            assert!(wall.clearance(at).abs() < 0.05, "node {k} off the wall");
        }
    }

    #[test]
    fn a_deep_parallel_dip_lies_along_the_wall() {
        let (anchors, lengths) = r20();
        // The wall 1 mm past the chord: the arc's bulge dips 4.86 mm under along a stretch —
        // the contact interval the point-contact solve refused. The cable now lies along the
        // wall over the stretch, its two ends leaving the wall along it, and the whole cable
        // stays off the wall's own side. (The lean may bow out of the wall's plane along the
        // stretch: the wall holds its normal only, and the bow is the 3D minimum the solve
        // finds from the planar seed.)
        let wall = chord_wall(1.0);
        let free = shape(&anchors, &lengths, None, ShapeOptions::default()).unwrap();
        let deepest = heights(&free, &wall).into_iter().fold(f64::INFINITY, f64::min);
        assert!(deepest < -4.0, "the free arc dips deep: {deepest}");
        let leaned = shape_with_wall(&anchors, &lengths, None, &wall, ShapeOptions::default()).unwrap();
        let touch = leaned.contact.expect("the cable lies along the wall");
        // The stretch spans the dip geometrically - its two ends' own distance - whatever the
        // span's own discretization.
        let ends = (&leaned.shape.spans[touch.span].points[touch.first], &leaned.shape.spans[touch.span].points[touch.last]);
        let spanned = (*ends.1 - *ends.0).len();
        assert!(spanned > 5.0, "the stretch spans the dip: {spanned} mm, {}..{}", touch.first, touch.last);
        // The stretch's own nodes rest on the wall - the lean's hold, read node by node.
        for (k, &at) in (touch.first..).zip(&leaned.shape.spans[touch.span].points[touch.first..=touch.last]) {
            assert!(wall.clearance(at).abs() < 1e-3, "node {k} rests on the wall: {}", wall.clearance(at));
        }
        // No node is under the plane: the lean holds the whole cable off the wall.
        for h in heights(&leaned.shape, &wall) {
            assert!(h > -1e-6, "a node sits under the wall: {h}");
        }
        // Holding the cable back can only bend it more.
        assert!(leaned.shape.energy >= free.energy - 1e-9, "free {}, leaned {}", free.energy, leaned.shape.energy);
    }

    #[test]
    fn a_wall_beyond_the_cables_bulge_is_never_touched() {
        let (anchors, lengths) = r20();
        let free = shape(&anchors, &lengths, None, ShapeOptions::default()).unwrap();
        // The wall a little past the arc's whole bulge (5.86 mm deep): the free shape already
        // stands clear of it.
        let wall = chord_wall(7.0);
        assert!(heights(&free, &wall).into_iter().fold(f64::INFINITY, f64::min) > 0.0);
        let solved = shape_with_wall(&anchors, &lengths, None, &wall, ShapeOptions::default()).unwrap();
        assert!(solved.contact.is_none(), "nothing to lean on");
        assert!((solved.shape.energy - free.energy).abs() < 1e-12, "the same solve, untouched");
    }

    #[test]
    fn the_cable_leaves_the_wall_as_it_moves_away() {
        let (anchors, lengths) = r20();
        let options = ShapeOptions::default();
        // The wall slides deeper past the chord, past the arc's 5.86 mm bulge: the lean holds
        // while the free shape dips under, and the cable stands free once the wall is past it —
        // the same chain, pose to pose.
        let mut seed = shape_with_wall(&anchors, &lengths, None, &chord_wall(5.5), options).unwrap();
        assert!(seed.contact.is_some());
        for delta in [5.7, 5.9, 6.1, 7.0] {
            seed = shape_with_wall(&anchors, &lengths, Some(&seed.shape), &chord_wall(delta), options).unwrap();
            let deepest = heights(&seed.shape, &chord_wall(delta)).into_iter().fold(f64::INFINITY, f64::min);
            assert!(deepest > -1e-6, "delta {delta}: a node sits under the wall: {deepest}");
        }
        assert!(seed.contact.is_none(), "the wall has moved past the bulge");
    }

    fn closes(sh: &Shape, anchors: &[ShapeAnchor], lengths: &[f64]) {
        for (s, span) in sh.spans.iter().enumerate() {
            let h = span.length_mm / span.tangents.len() as f64;
            let end = span.tangents.iter().fold(anchors[s].point, |p, &t| p + t * h);
            assert!((end - anchors[s + 1].point).len() < 1e-7, "span {s} misses its anchor by {}", (end - anchors[s + 1].point).len());
            for t in &span.tangents {
                assert!((t.len() - 1.0).abs() < 1e-12);
            }
        }
        let total: f64 = lengths.iter().sum();
        assert!((sh.length_mm() - total).abs() < 1e-9 * total);
    }

    #[test]
    fn a_cable_as_long_as_its_anchors_are_apart_is_pulled_straight() {
        let anchors = [tied(v(0.0, 0.0, 0.0)), tied(v(30.0, 40.0, 0.0))];
        let sh = shape(&anchors, &[50.0], None, ShapeOptions::default()).unwrap();
        assert!(sh.taut);
        assert_eq!(sh.energy, 0.0);
        for p in sh.points() {
            assert!((p.x * 4.0 - p.y * 3.0).abs() < 1e-9, "off the line: {p:?}");
        }
    }

    #[test]
    fn a_cable_cut_just_over_its_ties_distances_settles() {
        // Four ties along a bent run 390 mm from the origin, the cable cut to each span's
        // straight length rounded up to the next hundredth and a hundredth more (10.45, 12.38
        // and 10.83 mm), and others from a hundred-thousandth of a millimetre to a tenth over.
        // The spans are nearly straight, so each turns its corners close to its ties, under a
        // tension far above its bending: the energy alone refused every step that closed the
        // spans' last 1e-11 mm, and the solve stalled microradians from the shape.
        let points = [v(46.45, -12.05, 388.1467026603861), v(48.0, -22.2, 390.0), v(51.0, -22.2, 378.0), v(60.0, -22.2, 372.0)];
        let anchors: Vec<ShapeAnchor> = points.iter().map(|&p| tied(p)).collect();
        let chords: Vec<f64> = points.windows(2).map(|p| (p[1] - p[0]).len()).collect();
        let mut cuts: Vec<Vec<f64>> = vec![vec![10.45, 12.38, 10.83]];
        for spare in [1e-5, 1e-4, 1e-3, 1e-2, 0.1] {
            cuts.push(chords.iter().map(|c| c + spare).collect());
        }
        for lengths in cuts {
            let solved = shape(&anchors, &lengths, None, ShapeOptions::default()).unwrap_or_else(|e| panic!("{lengths:?}: {e:?}"));
            // Each span holds its length and ends on its tie.
            for ((span, &length), pair) in solved.spans.iter().zip(&lengths).zip(points.windows(2)) {
                assert!((span.length_mm - length).abs() < 1e-12 * length, "{lengths:?}: {} against {length}", span.length_mm);
                let (first, last) = (span.points.first().unwrap(), span.points.last().unwrap());
                assert!((*first - pair[0]).len() < 1e-9 && (*last - pair[1]).len() < 1e-9, "{lengths:?}: {first:?} {last:?}");
                let walked: f64 = span.points.windows(2).map(|p| (p[1] - p[0]).len()).sum();
                assert!((walked - length).abs() < 1e-9, "{lengths:?}: walked {walked} against {length}");
            }
        }
    }

    #[test]
    fn a_cable_shorter_than_its_anchors_are_apart_is_refused_with_its_shortfall() {
        let anchors = [tied(v(0.0, 0.0, 0.0)), tied(v(30.0, 40.0, 0.0)), tied(v(30.0, 40.0, 10.0))];
        let err = shape(&anchors, &[48.0, 12.0], None, ShapeOptions::default()).unwrap_err();
        match err {
            ShapeError::TooShort { first: 0, last: 0, deficit_mm } => assert!((deficit_mm - 2.0).abs() < 1e-9),
            other => panic!("{other:?}"),
        }
    }

    /// Pinned at both ends, the least-bending cable is Euler's buckled elastica. With its ends
    /// leaving the chord at α, k = sin(α/2) and the chord over the length is 2E(k)/K(k) − 1:
    /// at α = 60°, 0.7410196060763588 (K(0.25) = 1.685750354812596, E(0.25) = 1.467462209339454).
    #[test]
    fn a_pinned_cable_takes_eulers_elastica() {
        let length = 100.0;
        let chord = 0.741_019_606_076_358_8 * length;
        let anchors = [tied(v(0.0, 0.0, 0.0)), tied(v(chord, 0.0, 0.0))];
        let sh = shape(&anchors, &[length], None, ShapeOptions { segments: 400, ..ShapeOptions::default() }).unwrap();
        closes(&sh, &anchors, &[length]);
        let span = &sh.spans[0];
        // The end slope, read from the first segment's direction half a segment in: the
        // elastica's angle there is within its curvature (0 at a pinned end) of α.
        let first = span.tangents[0];
        let angle = first.cross(v(1.0, 0.0, 0.0)).len().det_atan2(first.x).to_degrees();
        assert!((angle - 60.0).abs() < 0.05, "end angle {angle}");
        // Symmetric about the middle, and flat at the pins (no bending moment there).
        let n = span.tangents.len();
        for i in 0..n {
            let (a, b) = (span.tangents[i], span.tangents[n - 1 - i]);
            assert!((a.x - b.x).abs() < 1e-6 && (a.y + b.y).abs() < 1e-6 && (a.z + b.z).abs() < 1e-6, "not symmetric at {i}");
        }
        let bends = sh.bends();
        let (end, middle) = (bends[0].radius_mm, bends[n / 2 - 1].radius_mm);
        assert!(end > 20.0 * middle, "a pinned end bends: {end} against {middle} mid-span");
    }

    /// Leaving and returning to one point along the same direction, the least-bending loop is a
    /// circle of the cable's length.
    #[test]
    fn a_cable_looping_back_to_its_anchor_along_its_direction_is_a_circle() {
        let length = 60.0;
        let along = Some(v(1.0, 0.0, 0.0));
        let anchors = [
            ShapeAnchor { point: v(5.0, 5.0, 5.0), hold: Hold::Tied, direction: along },
            ShapeAnchor { point: v(5.0, 5.0, 5.0), hold: Hold::Tied, direction: along },
        ];
        let sh = shape(&anchors, &[length], None, ShapeOptions::default()).unwrap();
        closes(&sh, &anchors, &[length]);
        let pts = sh.points();
        let centre = pts.iter().fold(v(0.0, 0.0, 0.0), |a, &p| a + p) * (1.0 / pts.len() as f64);
        // The first and last segments both run along the direction, so the anchor splits one
        // side of the polygon: a circle of the length to within the segments' size.
        let radius = length / (2.0 * std::f64::consts::PI);
        for p in &pts {
            assert!(((*p - centre).len() - radius).abs() < 0.03 * radius, "{p:?} off the circle");
        }
        // It leaves and returns along +x, so the loop lies in a plane holding x.
        let tight = sh.tightest().unwrap().radius_mm;
        assert!((tight - radius).abs() < 0.03 * radius, "tightest {tight} against {radius}");
        assert!(sh.bends_tighter_than(radius * 0.95).is_empty());
        assert!(sh.bends_tighter_than(radius * 1.05).len() > sh.bends().len() / 2);
    }

    #[test]
    fn an_anchors_direction_is_kept() {
        let up = v(0.0, 0.0, 1.0);
        let anchors = [
            ShapeAnchor { point: v(0.0, 0.0, 0.0), hold: Hold::Tied, direction: Some(up * 3.0) },
            ShapeAnchor { point: v(40.0, 0.0, 0.0), hold: Hold::Tied, direction: Some(-up) },
        ];
        let sh = shape(&anchors, &[70.0], None, ShapeOptions::default()).unwrap();
        closes(&sh, &anchors, &[70.0]);
        let ts = &sh.spans[0].tangents;
        assert!((ts[0] - up).len() < 1e-12);
        assert!((ts[ts.len() - 1] + up).len() < 1e-12);
        // An arch over the gap: everything above the anchors.
        assert!(sh.points().iter().all(|p| p.z >= -1e-9));
    }

    #[test]
    fn a_sliding_anchor_lets_length_move_between_its_spans_and_a_tie_does_not() {
        let points = [v(0.0, 0.0, 0.0), v(50.0, 0.0, 0.0), v(100.0, 0.0, 0.0)];
        let lengths = [62.0, 54.0];
        let mid = |hold| [tied(points[0]), ShapeAnchor { point: points[1], hold, direction: None }, tied(points[2])];

        let held = mid(Hold::Tied);
        let sh = shape(&held, &lengths, None, ShapeOptions::default()).unwrap();
        closes(&sh, &held, &lengths);
        assert!((sh.spans[0].length_mm - 62.0).abs() < 1e-9 && (sh.spans[1].length_mm - 54.0).abs() < 1e-9);

        let tied_energy = sh.energy;

        let ring = mid(Hold::Sliding);
        let sh = shape(&ring, &lengths, None, ShapeOptions::default()).unwrap();
        // The ring holds only the sum; the spans' share moved, and the cable bends less for it.
        closes(&sh, &ring, &lengths);
        assert!((sh.spans[0].length_mm - 62.0).abs() > 1e-3, "{}", sh.spans[0].length_mm);
        assert!(sh.energy < tied_energy, "{} against {tied_energy}", sh.energy);
    }

    /// The next pose, seeded with this one, stays on its branch and settles in a few steps.
    #[test]
    fn a_seeded_solve_follows_the_motion() {
        let pose = |x: f64| [tied(v(0.0, 0.0, 0.0)), tied(v(x, 10.0, 0.0)), tied(v(x + 20.0, 10.0, 15.0))];
        let lengths = [70.0, 40.0];
        let first = shape(&pose(40.0), &lengths, None, ShapeOptions::default()).unwrap();
        let mut previous = first.clone();
        for step in 1..=10 {
            let anchors = pose(40.0 + step as f64);
            let next = shape(&anchors, &lengths, Some(&previous), ShapeOptions::default()).unwrap();
            closes(&next, &anchors, &lengths);
            assert!(next.iterations <= 12, "step {step}: {} iterations", next.iterations);
            // A small motion moves the cable a little: no jump to the other branch.
            let moved = next.points().iter().zip(previous.points()).map(|(a, b)| (*a - b).len()).fold(0.0, f64::max);
            assert!(moved < 5.0, "step {step} jumped {moved} mm");
            previous = next;
        }
    }

    /// A slack cable with no directions to keep has to pick which way to bow; solved in its
    /// part's frame it picks the same way however the part is turned, so moving the parts
    /// moves the cable as one piece. Leaning on a wall moves with them too.
    #[test]
    fn a_cable_solved_in_its_parts_frame_moves_with_the_part() {
        let anchors = vec![tied(v(0.0, 0.0, 0.0)), tied(v(20.0, 0.0, 0.0)), tied(v(30.0, 10.0, 0.0))];
        let lengths = [26.0, 18.0];
        let home = Rigid3::IDENTITY;
        let [x, y, _] = cad_geom::frame::frame([0.3, -0.8, 0.5], [0.9, 0.4, 0.1]).unwrap();
        let turn = Rigid3::frame(v(40.0, -7.0, 3.0), Vec3::from(x), Vec3::from(y)).unwrap();
        let moved = moved_anchors(&anchors, &turn);
        let at = |frame| ShapeOptions { frame: Some(frame), ..ShapeOptions::default() };
        let near = |a: &Shape, b: &Shape| {
            a.points().iter().zip(b.points()).all(|(p, q)| (turn.point(*p) - q).len() < 1e-6) && a.points().len() == b.points().len()
        };
        let still = shape(&anchors, &lengths, None, at(home)).unwrap();
        let carried = shape(&moved, &lengths, None, at(turn)).unwrap();
        assert!(near(&still, &carried), "the turned part's cable is the cable turned");
        // A seed is read in the frame too: the next pose follows the turned cable.
        let followed = shape(&moved, &lengths, Some(&carried), at(turn)).unwrap();
        assert!(near(&still, &followed));
        let wall = Wall::Plane { point: v(0.0, -2.0, 0.0), normal: v(0.0, 1.0, 0.0) };
        let turned = moved_wall(&wall, &turn);
        let leaned = shape_with_wall(&anchors, &lengths, None, &wall, at(home)).unwrap();
        let leaned_moved = shape_with_wall(&moved, &lengths, None, &turned, at(turn)).unwrap();
        assert!(near(&leaned.shape, &leaned_moved.shape));
        let a = leaned.contact.and_then(|c| c.midpoint(&leaned.shape, &wall)).map(|p| turn.point(p));
        let b = leaned_moved.contact.and_then(|c| c.midpoint(&leaned_moved.shape, &turned));
        assert_eq!(a.is_some(), b.is_some());
        assert!(a.zip(b).is_none_or(|(a, b)| (a - b).len() < 1e-6));
    }

    /// A cable lying along a guide moves with the part as one leaning on a wall does.
    #[test]
    fn a_cable_along_a_guide_moves_with_the_part() {
        let guide = GuideProfile::over_edge(Vec3::ZERO, Vec3::X, Vec3::Y, 8.0, 2.0).unwrap();
        let eyes = [v(-40.0, 6.0, 0.0), v(6.0, -40.0, 0.0)].map(tied);
        // The shortest way over this guide is two tangents of 33.47 mm and 13.27 mm of arc, 80.2 mm.
        let length = [90.0];
        let [x, y, _] = cad_geom::frame::frame([0.3, -0.8, 0.5], [0.9, 0.4, 0.1]).unwrap();
        let turn = Rigid3::frame(v(40.0, -7.0, 3.0), Vec3::from(x), Vec3::from(y)).unwrap();
        let at = |frame| ShapeOptions { frame: Some(frame), ..ShapeOptions::default() };
        let still = shape_along_guide(&eyes, &length, None, guide, at(Rigid3::IDENTITY)).unwrap();
        let carried = shape_along_guide(&moved_anchors(&eyes, &turn), &length, None, moved_guide(&guide, &turn), at(turn)).unwrap();
        let (still_at, carried_at) = (still.shape.points(), carried.shape.points());
        assert_eq!(still_at.len(), carried_at.len());
        assert!(still_at.iter().zip(&carried_at).all(|(p, q)| (turn.point(*p) - *q).len() < 1e-6));
        assert_eq!(still.contact.is_some(), carried.contact.is_some());
    }

    #[test]
    fn a_hairpin_whose_legs_lie_closer_than_the_diameter_touches_itself() {
        // Out along +x and back along −x, 4 mm apart: a U whose legs are near each other.
        let anchors = [
            ShapeAnchor { point: v(0.0, 0.0, 0.0), hold: Hold::Tied, direction: Some(v(1.0, 0.0, 0.0)) },
            ShapeAnchor { point: v(0.0, 4.0, 0.0), hold: Hold::Tied, direction: Some(v(-1.0, 0.0, 0.0)) },
        ];
        let sh = shape(&anchors, &[120.0], None, ShapeOptions::default()).unwrap();
        closes(&sh, &anchors, &[120.0]);
        let touch = sh.closest_contact(6.0).expect("the legs touch");
        assert!(touch.distance_mm < 6.0);
        // A thin cable on the same path does not.
        assert!(sh.closest_contact(1.0).is_none());
    }

    /// A cable crossing a lid's hinge (about X, opening 0…120°) between a tie on the lid and a
    /// tie on the base, solved at every 5° from the pose before. Whether the base's clip folds
    /// the cable back decides the tightest bend, and slack does not open it: folded back, the
    /// bend stays under R10 even with 30 mm to spare, while a cable run along the hinge axis
    /// keeps above R10 with 5 mm.
    #[test]
    fn a_clip_that_folds_the_cable_back_bends_it_tighter_than_slack_can_open() {
        let hinge = |p: Vec3, a: f64| {
            let a = a.to_radians();
            v(p.x, p.y * a.det_cos() - p.z * a.det_sin(), p.y * a.det_sin() + p.z * a.det_cos())
        };
        // The tightest bend over the opening and the most steps a pose took, for a cable the
        // longest chord plus `slack`; every pose must settle.
        let sweep = |lid: (Vec3, Vec3), base: (Vec3, Vec3), slack: f64| {
            let angles: Vec<f64> = (0..=24).map(|k| 5.0 * k as f64).collect();
            let longest = angles.iter().map(|&a| (base.0 - hinge(lid.0, a)).len()).fold(0.0, f64::max);
            let (mut seed, mut tightest, mut steps) = (None::<Shape>, f64::INFINITY, 0);
            for &a in &angles {
                let anchors = [
                    ShapeAnchor { point: hinge(lid.0, a), hold: Hold::Tied, direction: Some(hinge(lid.1, a)) },
                    ShapeAnchor { point: base.0, hold: Hold::Tied, direction: Some(base.1) },
                ];
                let sh = shape(&anchors, &[longest + slack], seed.as_ref(), ShapeOptions { segments: 80, ..ShapeOptions::default() }).unwrap();
                closes(&sh, &anchors, &[longest + slack]);
                assert!(sh.closest_contact(4.0).is_none(), "touches itself at {a}°");
                tightest = sh.tightest().map_or(tightest, |b| tightest.min(b.radius_mm));
                steps = steps.max(sh.iterations);
                seed = Some(sh);
            }
            (tightest, steps)
        };
        let lid = (v(0.0, 30.0, 6.0), v(0.0, -1.0, 0.0));
        let folded = (v(10.0, -25.0, -6.0), v(0.0, 1.0, 0.0));
        for slack in [5.0, 15.0, 30.0] {
            let (tightest, steps) = sweep(lid, folded, slack);
            assert!(tightest < 9.5, "folded back, +{slack} mm: tightest {tightest}");
            assert!(steps <= 40, "{steps} steps");
        }
        let (tightest, steps) = sweep((v(-25.0, 4.0, 3.0), v(1.0, 0.0, 0.0)), (v(25.0, -4.0, -3.0), v(1.0, 0.0, 0.0)), 5.0);
        assert!(tightest > 12.0, "along the axis: tightest {tightest}");
        assert!(steps <= 40, "{steps} steps");
    }

    #[test]
    fn lengths_for_a_cut_share_the_spare_by_distance() {
        let pts = [v(0.0, 0.0, 0.0), v(30.0, 0.0, 0.0), v(30.0, 10.0, 0.0)];
        let ls = lengths_for_cut(&pts, 48.0).unwrap();
        assert!((ls[0] - 36.0).abs() < 1e-12 && (ls[1] - 12.0).abs() < 1e-12);
        assert!(lengths_for_cut(&pts, 39.0).is_none());
    }

    #[test]
    fn hostile_input_is_refused_not_crashed_on() {
        let a = [tied(v(0.0, 0.0, 0.0)), tied(v(1.0, 0.0, 0.0))];
        assert!(matches!(shape(&a[..1], &[], None, ShapeOptions::default()), Err(ShapeError::Invalid(_))));
        assert!(matches!(shape(&a, &[1.0, 2.0], None, ShapeOptions::default()), Err(ShapeError::Invalid(_))));
        assert!(matches!(shape(&a, &[f64::NAN], None, ShapeOptions::default()), Err(ShapeError::Invalid(_))));
        let bad = [ShapeAnchor { point: v(0.0, 0.0, 0.0), hold: Hold::Tied, direction: Some(v(0.0, 0.0, 0.0)) }, a[1]];
        assert!(matches!(shape(&bad, &[2.0], None, ShapeOptions::default()), Err(ShapeError::Invalid(_))));
        let far = [tied(v(f64::MAX, 0.0, 0.0)), tied(v(-f64::MAX, 0.0, 0.0))];
        assert!(shape(&far, &[1.0], None, ShapeOptions::default()).is_err());
        assert!(matches!(shape(&a, &[2.0], None, ShapeOptions { segments: 0, ..ShapeOptions::default() }), Err(ShapeError::Invalid(_))));
        // The dense Newton matrix is bounded before it is made.
        let many = ShapeOptions { segments: MAX_SEGMENTS + 1, ..ShapeOptions::default() };
        assert!(matches!(shape(&a, &[2.0], None, many), Err(ShapeError::Invalid(_))));
        // It is the segments the solve takes that are bounded, not only the ones asked for: at
        // the floor of 4 a span, 400 spans take 1,600 whatever was asked. The most anchors the
        // route commands take (64) are far inside.
        let chain: Vec<ShapeAnchor> = (0..=400).map(|i| tied(v(f64::from(i), 0.0, 0.0))).collect();
        assert!(matches!(shape(&chain, &[1.0; 400], None, ShapeOptions::default()), Err(ShapeError::Invalid(_))));
        assert!(shape(&chain[..64], &[1.0; 63], None, ShapeOptions::default()).is_ok());
        // Nor may the count wrap. 160 times a length of 2e306 is more than a double holds, so
        // that span's share comes out as the largest count there is, and two of those and a 4
        // add up to 2.
        assert!(matches!(shape(&chain[..4], &[2e306, 2e306, 1.0], None, ShapeOptions::default()), Err(ShapeError::Invalid(_))));
    }

    #[test]
    fn a_short_cable_is_as_short_far_from_the_origin() {
        for x in [0.0, 1e6, 1e9] {
            let a = [tied(v(x, 0.0, 0.0)), tied(v(x + 50.0, 0.0, 0.0))];
            match shape(&a, &[49.5], None, ShapeOptions::default()) {
                Err(ShapeError::TooShort { deficit_mm, .. }) => assert!((deficit_mm - 0.5).abs() < 1e-3, "{x}: {deficit_mm}"),
                other => panic!("{x}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_taut_span_cannot_leave_an_anchor_across_its_direction() {
        let along = |d: Vec3| [ShapeAnchor { point: v(0.0, 0.0, 0.0), hold: Hold::Tied, direction: Some(d) }, tied(v(50.0, 0.0, 0.0))];
        assert!(matches!(
            shape(&along(v(0.0, 1.0, 0.0)), &[50.0], None, ShapeOptions::default()),
            Err(ShapeError::Straightened { span: 0, anchor: 0 })
        ));
        let straight = shape(&along(v(1.0, 0.0, 0.0)), &[50.0], None, ShapeOptions::default()).unwrap();
        assert!(straight.taut && straight.tightest().is_none());
    }

    #[test]
    fn a_cable_pulled_straight_at_one_pose_goes_slack_at_the_next() {
        let at = |x: f64| [tied(v(0.0, 0.0, 0.0)), tied(v(x, 0.0, 0.0))];
        let taut = shape(&at(100.0), &[100.0], None, ShapeOptions::default()).unwrap();
        assert!(taut.taut);
        let slack = shape(&at(90.0), &[100.0], Some(&taut), ShapeOptions::default()).unwrap();
        assert!((slack.length_mm() - 100.0).abs() < 1e-6 && slack.tightest().is_some(), "{slack:?}");
    }

    /// Where arc piece `piece` ends, and its direction there.
    /// Where a piece ends, and its direction there.
    fn end_of(piece: &PathSpan) -> (Vec3, Vec3) {
        (piece.end(), piece.tangents().unwrap().1)
    }

    #[test]
    fn biarcs_join_tangent_and_end_where_and_as_asked() {
        let points = [v(0.0, 0.0, 0.0), v(10.0, 4.0, 1.0), v(12.0, 15.0, -3.0), v(0.0, 20.0, 0.0)];
        let directions = [v(1.0, 0.0, 0.0), unit_direction(v(1.0, 1.0, 0.0)).unwrap(), v(0.0, 1.0, 0.0), v(-1.0, 0.0, 0.0)];
        let arcs = biarcs(&points, &directions).unwrap();
        assert_eq!(arcs.len(), 6);
        for pair in arcs.windows(2) {
            let (end, along) = end_of(&pair[0]);
            let (start, leaving) = (pair[1].start(), pair[1].tangents().unwrap().0);
            assert!((end - start).len() < 1e-9 && (along - leaving).len() < 1e-9, "{pair:?}");
        }
        for (k, piece) in arcs.iter().enumerate().skip(1).step_by(2) {
            let (end, along) = end_of(piece);
            assert!((end - points[k / 2 + 1]).len() < 1e-9 && (along - directions[k / 2 + 1]).len() < 1e-9, "{k}: {end:?} {along:?}");
        }
        // Points on a circle, along it: arcs of its radius.
        let r = 7.0;
        let on = |angle: f64| PathSpan::Arc { a: v(r, 0.0, 0.0), center: Vec3::ZERO, axis: v(0.0, 0.0, 1.0), angle }.along(1.0).unwrap();
        let angles = [0.0, 0.7, 1.5, 2.6];
        let arcs = biarcs(&angles.map(|a| on(a).0), &angles.map(|a| on(a).1)).unwrap();
        for piece in &arcs {
            let PathSpan::Arc { a, center, .. } = piece else { panic!("{piece:?}") };
            assert!(((*a - *center).len() - r).abs() < 1e-9 && center.len() < 1e-9, "{piece:?}");
        }
        // Alike directions: along the chord a line; across it an S; back from it none.
        let ends = [v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)];
        let x = v(1.0, 0.0, 0.0);
        assert_eq!(
            biarcs(&ends, &[x, x]).unwrap(),
            vec![PathSpan::Line { a: ends[0], b: v(5.0, 0.0, 0.0) }, PathSpan::Line { a: v(5.0, 0.0, 0.0), b: ends[1] }]
        );
        let across = biarcs(&ends, &[v(0.0, 1.0, 0.0), v(0.0, 1.0, 0.0)]).unwrap();
        let (end, along) = end_of(across.last().unwrap());
        assert!((end - ends[1]).len() < 1e-9 && (along - v(0.0, 1.0, 0.0)).len() < 1e-9, "{across:?}");
        assert_eq!(biarcs(&ends, &[x * -1.0, x * -1.0]), None);
    }

    #[test]
    fn a_solved_cable_as_arcs_keeps_its_length_and_bends() {
        let a = [ShapeAnchor { point: v(0.0, 0.0, 0.0), hold: Hold::Tied, direction: Some(v(0.0, 1.0, 0.0)) }, tied(v(30.0, 0.0, 0.0))];
        let solved = shape(&a, &[50.0], None, ShapeOptions::default()).unwrap();
        let arcs = solved.arcs(0.2).unwrap();
        let length: f64 = arcs.iter().map(|p| p.length().unwrap()).sum();
        assert!((length - 50.0).abs() < 0.05, "{length}");
        let tightest = arcs
            .iter()
            .filter_map(|p| if let PathSpan::Arc { a, center, .. } = p { Some((*a - *center).len()) } else { None })
            .fold(f64::INFINITY, f64::min);
        let solved_tightest = solved.tightest().unwrap().radius_mm;
        assert!((tightest - solved_tightest).abs() < 0.1 * solved_tightest, "{tightest} against {solved_tightest}");
        let (end, _) = end_of(arcs.last().unwrap());
        assert!((end - v(30.0, 0.0, 0.0)).len() < 1e-9);
    }

    #[test]
    fn arcs_into_an_anchor_bend_the_way_the_cable_does() {
        // A cable along a circle of radius 3 that turns 0.12 rad at each of 8 segments: its
        // bends are all of radius 3, and the points kept every 0.2 rad (after segments 3, 5 and
        // 7) leave one segment to the anchor. Along that segment, which the solve holds along the
        // anchor's direction, the arcs bent past it to 2.0 mm and back (#30248).
        let (radius, turn) = (3.0, 0.12);
        let points: Vec<Vec3> = (0..=8).map(|i| v(radius * (turn * f64::from(i)).det_cos(), radius * (turn * f64::from(i)).det_sin(), 0.0)).collect();
        let length = 8.0 * (points[1] - points[0]).len();
        let span = SpanShape::from_points(length, points).unwrap();
        let cable = Shape { spans: vec![span], energy: 0.0, iterations: 0, taut: false };
        assert!((cable.tightest().unwrap().radius_mm - radius).abs() < 1e-9);
        let arcs = cable.arcs(0.2).unwrap();
        // Each arc's radius and its turn about +z: every one turns the way the cable does.
        let turns: Vec<(f64, f64)> = arcs
            .iter()
            .map(|piece| match *piece {
                PathSpan::Arc { a, center, axis, angle } => ((a - center).len(), axis.z * angle),
                _ => panic!("{arcs:?}"),
            })
            .collect();
        assert!(turns.iter().all(|&(_, t)| t > 0.0), "{turns:?}");
        // The cable is the same read from either end, and so are its arcs: the anchor's stretch
        // is fitted as the first one is, which holds two segments.
        for (first, last) in turns.iter().zip(turns.iter().rev()) {
            assert!((first.0 - last.0).abs() < 1e-9 && (first.1 - last.1).abs() < 1e-9, "{turns:?}");
        }
        let (end, _) = end_of(arcs.last().unwrap());
        assert!((end - v(radius * (8.0 * turn).det_cos(), radius * (8.0 * turn).det_sin(), 0.0)).len() < 1e-9);
    }

    #[test]
    fn a_span_of_no_length_makes_no_bend() {
        let a = [tied(v(0.0, 0.0, 0.0)), tied(v(0.0, 0.0, 0.0)), tied(v(0.0, 10.0, 0.0))];
        let solved = shape(&a, &[0.0, 10.0], None, ShapeOptions::default()).unwrap();
        assert!(solved.tightest().is_none(), "{:?}", solved.bends());
        // Its arcs start where the cable has length, with no line of none.
        let arcs = solved.arcs(0.2).unwrap();
        assert!(!arcs.is_empty() && arcs.iter().all(|p| !matches!(p, PathSpan::Line { a, b } if a == b)), "{arcs:?}");
        assert_eq!(arcs.first().map(|p| end_of(p).0.y > 0.0), Some(true), "{arcs:?}");
    }

    #[test]
    fn a_span_of_no_length_in_the_middle_changes_nothing_whichever_way_the_route_lies() {
        // A slack cable through a clip at (0, 10, 0), given once or twice: the cable is the same,
        // and turned a quarter about z it bends as much. Before, the doubled clip pulled the
        // cable towards world +X: its tightest bend went from 4.5 mm to 2.2 mm, or to 0.5 mm and
        // out of its plane with the route turned.
        let points = [v(0.0, 0.0, 0.0), v(0.0, 10.0, 0.0), v(0.0, 20.0, 0.0)];
        let mut tightest = None;
        for turn in [false, true] {
            let at = |p: Vec3| if turn { v(-p.y, p.x, p.z) } else { p };
            let once = shape(&points.map(|p| tied(at(p))), &[12.0, 12.0], None, ShapeOptions::default()).unwrap();
            let twice = [tied(at(points[0])), tied(at(points[1])), tied(at(points[1])), tied(at(points[2]))];
            let solved = shape(&twice, &[12.0, 0.0, 12.0], None, ShapeOptions::default()).unwrap();
            assert!((solved.energy - once.energy).abs() < 1e-9 * once.energy, "turned {turn}: {} against {}", solved.energy, once.energy);
            let bend = solved.tightest().unwrap().radius_mm;
            let want = *tightest.get_or_insert(once.tightest().unwrap().radius_mm);
            assert!((bend - want).abs() < 1e-6 * want, "turned {turn}: {bend} against {want}");
            // The span of no length adds only points at its anchor.
            let mut got = solved.points();
            got.dedup();
            let want = once.points();
            assert_eq!(got.len(), want.len());
            for (p, q) in got.iter().zip(&want) {
                assert!((*p - *q).len() < 1e-6, "turned {turn}: {p:?} against {q:?}");
            }
            // Its arcs turn no more than the cable's do.
            assert_eq!(solved.arcs(0.2).map(|a| a.len()), once.arcs(0.2).map(|a| a.len()), "turned {turn}");
        }
    }
}

#[cfg(test)]
#[path = "shape_contact_tests.rs"]
mod contact_tests;

// ---------------------------------------------------------------------------------------------
// Leaning on a wall

/// Equilibrium of [`shape`] against a plane or cylinder. Add a normal
/// constraint at the deepest crossing and release any that pull. Follow
/// the installation across poses, including when the cable leaves the wall.
///
/// What is not solved here is said, never passed off as clear: a cable that would cross the
/// wall at more than one place at once, or lean on a span pulled straight, is
/// [`WallError::Unsupported`].
pub fn shape_with_wall(
    anchors: &[ShapeAnchor],
    lengths: &[f64],
    seed: Option<&Shape>,
    wall: &Wall,
    options: ShapeOptions,
) -> Result<WallShape, WallError> {
    if let Some(frame) = options.frame.filter(|f| *f != Rigid3::IDENTITY) {
        let back = frame.inverse();
        let seed = seed.map(|s| moved_shape(s, &back));
        let local = ShapeOptions { frame: None, ..options };
        let solved = shape_with_wall(&moved_anchors(anchors, &back), lengths, seed.as_ref(), &moved_wall(wall, &back), local)?;
        return Ok(WallShape { shape: moved_shape(&solved.shape, &frame), contact: solved.contact });
    }
    supported(anchors, lengths, seed, Support::Wall(canonical_wall(wall)?), options)
}

/// The solve and the contact report must measure clearance with the same unit normal or axis.
fn canonical_wall(wall: &Wall) -> Result<Wall, WallError> {
    Ok(match *wall {
        Wall::Plane { point, .. } | Wall::Cylinder { origin: point, .. } if !point.is_finite() => {
            return Err(WallError::Unsupported("a wall needs a finite point"));
        }
        Wall::Plane { point, normal } => {
            Wall::Plane { point, normal: unit_direction(normal).ok_or(WallError::Unsupported("a wall's normal has no length"))? }
        }
        Wall::Cylinder { origin, axis, radius } => {
            if !radius.is_finite() || radius < 0.0 {
                return Err(WallError::Unsupported("a wall's radius must be a finite mm not below 0"));
            }
            Wall::Cylinder { origin, axis: unit_direction(axis).ok_or(WallError::Unsupported("a wall's axis has no length"))?, radius }
        }
    })
}

/// The cable's own scale, for tolerances that must not ask more of a small cable than a big
/// one: the length it holds, and nowhere it lies — a wall's tolerance is as tight a
/// millimetre from the origin as a kilometre away.
fn cable_scale(lengths: &[f64]) -> f64 {
    lengths.iter().sum::<f64>().max(1e-9)
}
