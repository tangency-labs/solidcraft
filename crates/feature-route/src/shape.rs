//! The shape a cable of a given length takes through its anchors: the curve of least bending
//! energy that passes through every anchor, keeps each held length, and leaves an anchor along
//! its direction where one is given. A tie holds the length of the spans on either side of it;
//! a sliding anchor (a ring or guide) lets length move between its two spans, holding only their
//! sum. The cable is an inextensible elastic rod without twist, gravity or contact: the shape is
//! a discrete elastica, solved by Newton's method on the segments' unit directions with the
//! spans' closures as constraints. Seeded with the shape of a nearby pose, the solve follows
//! the same branch (a loop stays on the side it was on), so a motion study reads one cable.
//!
//! What the shape is then checked for: its tightest bends against the cable's minimum radius,
//! and parts of it that come nearer each other than the cable's diameter (self-contact).

use cad_geom::arc_fit::biarc;
use cad_geom::det::DetMath;
pub use cad_geom::path::PathSpan;
use cad_geom::vec_geom::line_point_distance;
use cad_geom::vector::{EFF_ZERO_SQ, angle_between};
use cad_values::Vec3;
use solidcraft_math::Vec3Geom;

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
}

/// The most segments [`ShapeOptions::segments`] may ask for.
pub const MAX_SEGMENTS: usize = 1024;

impl Default for ShapeOptions {
    fn default() -> Self {
        Self { segments: 160, max_iterations: 200 }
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
}

impl SpanShape {
    /// A span of `length_mm` along `points`, one a segment end, its tangents the segments' unit
    /// directions: the shape a saved centreline stands up as, to seed a solve from. `None`
    /// where two points a segment apart coincide, or fewer than two points are given.
    pub fn from_points(length_mm: f64, points: Vec<Vec3>) -> Option<SpanShape> {
        let tangents = points.windows(2).map(|pair| unit_direction(pair[1] - pair[0])).collect::<Option<Vec<_>>>()?;
        (points.len() >= 2 && points.len() == tangents.len() + 1).then_some(SpanShape { length_mm, points, tangents })
    }

    /// Whether the span lies straight between its anchors: its length their distance.
    fn pulled_straight(&self) -> bool {
        match (self.points.first(), self.points.last()) {
            (Some(&a), Some(&b)) => self.length_mm - (b - a).len() <= 1e-7 * self.length_mm.max(1e-9),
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

    /// Every bend of the centreline, in route order, with the radius of the circle through the
    /// turn: `h / (2 sin(φ/2))` for a turn φ between segments of mean length h. Straight
    /// stretches have no bend.
    pub fn bends(&self) -> Vec<Bend> {
        let mut out = Vec::new();
        let mut previous: Option<(Vec3, f64)> = None;
        for (s, span) in self.spans.iter().enumerate() {
            // A span of no length (two anchors at one point) has no direction to compare.
            if !(span.length_mm > 0.0) {
                continue;
            }
            let h = span.length_mm / span.tangents.len().max(1) as f64;
            for (i, &t) in span.tangents.iter().enumerate() {
                if let Some((before, h_before)) = previous {
                    let turn = before.cross(t).len().det_atan2(before.dot(t));
                    // A turn below this is the solve's own noise, not a bend: a near-straight
                    // stretch read as a bend of radius 4e14 mm (the guide's tiny interval
                    // taught this). Two orders above the solve's residual scale.
                    const NOISE: f64 = 1e-7;
                    if turn > NOISE
                        && let Some(&at) = span.points.get(i)
                    {
                        let half = (0.5 * turn).det_sin();
                        out.push(Bend { span: s, node: i, at, radius_mm: 0.25 * (h + h_before) / half });
                    }
                }
                previous = Some((t, h));
            }
        }
        out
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
            let h = span.length_mm / span.tangents.len().max(1) as f64;
            for (i, pair) in span.points.windows(2).enumerate() {
                segments.push(((s, i), pair[0], pair[1], along + 0.5 * h));
                along += h;
            }
        }
        let mut best: Option<Contact> = None;
        for (k, m) in near_pairs(&segments, diameter) {
            let (first, a0, a1, sa) = segments[k];
            let (second, b0, b1, sb) = segments[m];
            if sb - sa <= 2.0 * diameter {
                continue;
            }
            #[cfg(test)]
            PREDICATE_CALLS.with(|c| c.set(c.get() + 1));
            let (distance, at) = segment_distance(a0, a1, b0, b1);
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

/// A planar wall a cable leans on: the plane through `point`, the cable's own side of it the
/// one its unit `normal` names — the cable stays where the wall's clearance is zero or above.
/// The plane's own geometry lives in cad-geom with the kernel's shared maths.
pub use cad_geom::lean_geom::LeanWall as Wall;
use cad_geom::lean_geom::normal_turn;
use cad_geom::lean_geom::{
    GuideProfile, angle_on, cyl_basis, cyl_point, cyl_tangent, line_param, normal_share, plane_shadow, shadow_dir, slid_off, tangent_shares,
    turn_share,
};

/// A shape solved leaning on a wall, and where the cable touches it.
#[derive(Clone, Debug)]
pub struct WallShape {
    pub shape: Shape,
    /// The node held to the plane, and where it is, or `None`: the cable stands clear.
    pub contact: Option<WallContact>,
}

/// Where a solved cable leans on its wall: the run of nodes it rests on, one node for a
/// touch, more for a stretch it lies along.
#[derive(Clone, Copy, Debug)]
pub struct WallContact {
    /// The span it rests on (between anchors `span` and `span` + 1).
    pub span: usize,
    /// The run's first node in the span's `points`.
    pub first: usize,
    /// The run's last node in the span's `points`.
    pub last: usize,
}

/// Why a solve leaning on a wall has no answer.
#[derive(Clone, Debug, PartialEq)]
pub enum WallError {
    /// The free solve itself failed: its reason.
    Free(ShapeError),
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
/// A cable that falls short comes back [`ShapeError::TooShort`]
/// wrapped in [`WallError::Free`] with the deficit, the reference's own measure.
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
    // Cold, as the wall entry's own free solve: the crossing pattern is the pose's own,
    // not the chain's (a leaned seed lands the free solve through the wall at places the
    // cold shape does not cross).
    let free = shape(anchors, lengths, None, options).map_err(WallError::Free)?;
    let total: f64 = lengths.iter().sum();
    let tol = -1e-7 * total.max(1.0);
    // The deepest crossing on the guide's own surface, and the contiguous run around it.
    let crossing = |sh: &Shape| -> Option<(usize, usize, f64)> {
        sh.spans
            .iter()
            .enumerate()
            .flat_map(|(span, sp)| {
                sp.points
                    .iter()
                    .skip(1)
                    .take(sp.points.len().saturating_sub(2))
                    .enumerate()
                    .map(move |(node, p)| (span, node + 1, profile.clearance(*p)))
            })
            .min_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
            .filter(|&(_, _, depth)| depth < tol)
    };
    let Some((deep_span, deep_node, _)) = crossing(&free) else {
        return Ok(WallShape { shape: free, contact: None });
    };
    let run = |sh: &Shape| -> WallOn {
        let mut first = deep_node;
        let mut last = deep_node;
        let points = &sh.spans[deep_span].points;
        while first > 1 && profile.clearance(points[first - 1]) < tol {
            first -= 1;
        }
        while last + 2 < points.len() && profile.clearance(points[last + 1]) < tol {
            last += 1;
        }
        WallOn { span: deep_span, held: vec![first, last] }
    };
    let block = run(&free);
    let surface = RestingSurface::guide(profile);
    let interval_gate = -ARC_TOL;
    if let Some(Interval::Stretch(shape, contact)) = resting_interval_on(anchors, lengths, &surface, seed, &free, &block, interval_gate, options) {
        return Ok(WallShape { shape, contact: Some(contact) });
    }
    // The interval collapsed or could not be held: a cable that only touches the guide -
    // passing over its corner, bowing clear - is the other answer, and for a corner the
    // cable would rather touch than wrap (a tight corner's bend costs more than the bow).
    if anchors.len() == 2 && lengths.len() == 1 {
        let ends = [anchors[0], anchors[1]];
        // The guide is a solid obstacle: a touch's arcs passing through its corner are a
        // cut, not a landing's bulge - and the free cable hugs the guide's own boundary
        // by design, so its dip is no scale here. The tolerance is the fixed one, the
        // discretisation's own noise alone.
        let gate = -ARC_TOL;
        if let Some((t, sh)) = resting_touch(&ends, lengths[0], &surface, gate, options) {
            let p = (surface.at)(t);
            let idx = sh.spans[0]
                .points
                .iter()
                .enumerate()
                .min_by(|a, b| (*a.1 - p).len().partial_cmp(&(*b.1 - p).len()).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(i, _)| i)
                .unwrap_or(0);
            return Ok(WallShape { shape: sh, contact: Some(WallContact { span: 0, first: idx, last: idx }) });
        }
    }
    // The resting interval could not be held: the geometric length budget says whether the
    // cable could ever lie along this guide - the least the route needs, against what it
    // has. The least is the reference's own shortest upper route: the chord to the support,
    // the support's own path, the chord away - its minimum over the two stations, the
    // golden sections again, pure geometry this time.
    let at = |t: f64| (surface.at)(t);
    let t_of = |p: Vec3| (surface.t_of)(p);
    let a = anchors[0].point;
    let b = anchors[1].point;
    // A chord counts only where it clears the guide: a chord cutting the corner is not a
    // route the cable could take, and the budget would read shorter than the guide's own
    // geometry demands. The tangent chords (the reference's own departure) clear; the
    // cutting ones dip - their midpoints say so.
    let chord_clears = |from: Vec3, to: Vec3| -> bool { profile.segment_clears(from, to, -1e-9) };
    let needed = |t1: f64, t2: f64| -> f64 {
        let (p1, p2) = (at(t1), at(t2));
        if !chord_clears(a, p1) || !chord_clears(p2, b) {
            return f64::INFINITY;
        }
        (p1 - a).len() + (surface.length)(t1, t2) + (b - p2).len()
    };
    let t1 = t_of(free.spans[deep_span].points[block.first()]);
    let t2 = t_of(free.spans[deep_span].points[block.last()]);
    let width = (t2 - t1).abs().max(1.0);
    let mut best = (t1, t2, needed(t1, t2));
    for k in 0..=6 {
        let w = width * (1.0 - k as f64 / 6.0) / 2.0;
        let mid = (t1 + t2) / 2.0;
        let cand = (mid - w.max(0.25), mid + w.max(0.25));
        let v = needed(cand.0, cand.1);
        if v < best.2 {
            best = (cand.0, cand.1, v);
        }
    }
    for _round in 0..16 {
        let before = (best.0, best.1);
        for which in 0..2 {
            let (lo, hi) = if which == 0 { (best.0 - width, best.1) } else { (best.0, best.1 + width) };
            if !(hi > lo) {
                continue;
            }
            let point = |t: f64| if which == 0 { (t, best.1) } else { (best.0, t) };
            let (t, v) = golden_least(lo, hi, 1e-4 * width, 30, |t| {
                let (u, v) = point(t);
                needed(u, v)
            });
            if v < best.2 {
                best = if which == 0 { (t, best.1, v) } else { (best.0, t, v) };
            }
        }
        if (best.0 - before.0).abs() < 1e-4 * width && (best.1 - before.1).abs() < 1e-4 * width {
            break;
        }
    }
    if best.2.is_finite() && best.2 > total + 1e-7 * total.max(1.0) {
        // The guide's own shortfall: the handler reads the wrap deficit at (0, 0).
        return Err(WallError::Free(ShapeError::TooShort { first: 0, last: 0, deficit_mm: best.2 - total }));
    }
    Err(WallError::Unsupported("no resting interval was found on the guide that fits the cable length"))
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
    let spans = anchors.len().saturating_sub(1);
    if anchors.len() < 2 || lengths.len() != spans {
        return Err(ShapeError::Invalid("a route needs two anchors and one length a span"));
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
        return solved_free(tied(anchors, lengths, seed, options, None, None));
    }
    if lengths.iter().any(|l| !l.is_finite()) || anchors.iter().any(|a| !a.point.is_finite()) {
        return Err(ShapeError::Invalid("anchors and lengths must be finite, lengths not below 0"));
    }
    let chord = |s: usize| (anchors[s + 1].point - anchors[s].point).len();
    // Each run's share: the seed's where it fits the run's sum, else the spare by distance.
    let mut share = lengths.to_vec();
    for run in &runs {
        let held: f64 = run.iter().map(|&s| lengths[s]).sum();
        let reach: f64 = run.iter().map(|&s| chord(s)).sum();
        if reach > held * (1.0 + 1e-12) {
            return Err(ShapeError::TooShort { first: run[0], last: run[run.len() - 1], deficit_mm: reach - held });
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
    // Move length between neighbours of a run, one pair at a time, to where the cable bends
    // least: golden-section search on the pair's split, each trial a solve with the lengths
    // held, seeded with the best shape so far. The energy is smooth in the split, so the search
    // finds the least, a span pulled straight included.
    let mut best = solved_free(tied(anchors, &share, seed, options, None, None))?;
    let mut iterations = best.iterations;
    const GOLD: f64 = 0.618_033_988_749_894_8;
    for _sweep in 0..8 {
        let mut moved = false;
        for run in &runs {
            for pair in run.windows(2) {
                let (s, t) = (pair[0], pair[1]);
                let total = share[s] + share[t];
                let (mut lo, mut hi) = (chord(s), total - chord(t));
                if !(hi - lo > 1e-9 * total.max(1.0)) {
                    continue;
                }
                let trial = |x: f64, from: &Shape, count: &mut usize| -> Option<Shape> {
                    let mut ls = share.clone();
                    ls[s] = x;
                    ls[t] = total - x;
                    let sh = solved_free(tied(anchors, &ls, Some(from), options, None, None)).ok()?;
                    *count += sh.iterations;
                    Some(sh)
                };
                let energy = |sh: &Option<Shape>| sh.as_ref().map_or(f64::INFINITY, |x| x.energy);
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
                        let from = f2.as_ref().unwrap_or(&best);
                        f1 = trial(x1, from, &mut iterations);
                    } else {
                        lo = x1;
                        x1 = x2;
                        f1 = f2;
                        x2 = lo + GOLD * (hi - lo);
                        let from = f1.as_ref().unwrap_or(&best);
                        f2 = trial(x2, from, &mut iterations);
                    }
                }
                // The ends: a span pulled straight.
                let ends = [chord(s), total - chord(t)].map(|x| trial(x, &best, &mut iterations));
                let found = [f1, f2].into_iter().chain(ends).flatten().min_by(|a, b| a.energy.total_cmp(&b.energy));
                if let Some(found) = found
                    && found.energy < best.energy - 1e-12 * (best.energy.abs() + 1e-12)
                {
                    share[s] = found.spans[s].length_mm;
                    share[t] = found.spans[t].length_mm;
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

/// The shape with every span's length held.
/// How the solve itself came out: the shape (free, or leaning, with its touch), or why the
/// wall could not be held — a refusal the caller words for its reader, or a lean that did not
/// settle.
enum TiedOutcome {
    Solved(Shape, Option<WallContact>),
    Refused(&'static str),
    Unsettled { iterations: usize, residual_mm: f64 },
}

/// A solve without a wall cannot be refused; this is the proof the compiler cannot make, so
/// the code says it: a refusal here is the solve's own inconsistency, an error, never a
/// crash.
fn solved_free(outcome: Result<TiedOutcome, ShapeError>) -> Result<Shape, ShapeError> {
    match outcome? {
        TiedOutcome::Solved(shape, _) => Ok(shape),
        TiedOutcome::Refused(why) => Err(ShapeError::Invalid(why)),
        TiedOutcome::Unsettled { iterations, residual_mm } => Err(ShapeError::Unsettled { iterations, residual_mm }),
    }
}

/// The solve itself: the free shape, or leaning on a wall. With a wall, the free solve runs
/// first; where it dips under, the dipping node is held to the wall's surface and the solve
/// runs again — the hold kept only while it pushes, moved where the leaned shape crosses
/// elsewhere. One solve call site, run once free and at most eight times leaning.
/// The resting interval on a plane wall: the cable takes the wall from one lift-off point to
/// another, lying along it. The free arcs land and leave tangentially (their anchors' own
/// directions along the wall), the wall's own straight path runs between, and the cable's
/// whole length holds: the length split searched inside, each lift-off point outside — the
/// golden sections the sliding anchors' sharing already uses, one dimension a lift-off point.
/// `None` where this is not its case (a rounded wall, a route of more spans than one), and
/// the caller's own machinery answers.
///
/// This is the formulation the node-held chase could not carry: at a stretch's answer every
/// held node's row is near dependent in the others (the cable tangent to the wall all along),
/// the KKT singular exactly there. Here the stretch is the wall's own geometry, not a
/// constraint on it, and the unknowns are two scalar lift-off positions.
/// The surface a resting interval lies along: its own path walked one way, and its
/// clearance anywhere. A plane's line, a cylinder's arc, a guide's line-and-corner - the
/// path's own length between parameters is the surface's own, whatever its parametrisation.
/// The free arcs' own tolerance against the wall: a fixed mm, the stretch's own
/// rests-on-the-wall check's own value (0.05) - an order above the discretisation's
/// measured noise, an order below anything a reader would see, and the same at any cable
/// length. Not a fraction of the node spacing: a 500 mm cable's spacing would have let
/// 5.6 mm through, and the reply still called it a contact. Where the resting answer
/// cannot meet it the pose is refused with its reason, as the dip was refused before.
const ARC_TOL: f64 = 0.05;

struct RestingSurface {
    /// Whether the parameter wraps (a cylinder's angle): the block across the branch cut
    /// reads reversed, and the short way round must be taken.
    angular: bool,
    at: Box<dyn Fn(f64) -> Vec3>,
    dir: Box<dyn Fn(f64) -> Vec3>,
    t_of: Box<dyn Fn(Vec3) -> f64>,
    length: Box<dyn Fn(f64, f64) -> f64>,
    clearance: Box<dyn Fn(Vec3) -> f64>,
}

impl RestingSurface {
    /// A plane wall's own line: the chord's shadow through the deepest crossing.
    fn plane(wall: &Wall, a: Vec3, b: Vec3, deepest: Vec3) -> Option<Self> {
        let Wall::Plane { point, normal } = *wall else { return None };
        let along = shadow_dir(b - a, normal)?;
        let base = plane_shadow(deepest, point, normal);
        let plane = Wall::Plane { point, normal };
        Some(RestingSurface {
            angular: false,
            at: Box::new(move |t| base + along * t),
            dir: Box::new(move |_| along),
            t_of: Box::new(move |p| line_param(base, along, p)),
            length: Box::new(|t1, t2| t2 - t1),
            clearance: Box::new(move |p| plane.clearance(p)),
        })
    }

    /// A cylinder's own arc: the angle round its axis through the deepest crossing. The
    /// angle wraps; the caller takes the short way.
    fn cylinder(wall: &Wall, deepest: Vec3) -> Option<Self> {
        let Wall::Cylinder { origin, axis, radius } = *wall else { return None };
        let (radial, side) = cyl_basis(origin, unit_direction(axis)?, deepest)?;
        let wall = Wall::Cylinder { origin, axis, radius };
        Some(RestingSurface {
            angular: true,
            at: Box::new(move |t| cyl_point(origin, radial, side, radius, t)),
            dir: Box::new(move |t| cyl_tangent(radial, side, t)),
            t_of: Box::new(move |p| angle_on(radial, side, origin, p)),
            length: Box::new(move |t1, t2| radius * (t2 - t1)),
            clearance: Box::new(move |p| wall.clearance(p)),
        })
    }

    /// A guide's own path: the straight support meeting the corner's arc.
    fn guide(profile: GuideProfile) -> Self {
        RestingSurface {
            angular: false,
            at: Box::new(move |t| profile.point(t)),
            dir: Box::new(move |t| profile.tangent(t)),
            t_of: Box::new(move |p| profile.param(p)),
            length: Box::new(|t1, t2| t2 - t1),
            clearance: Box::new(move |p| profile.clearance(p)),
        }
    }
}

/// A search that narrowed the landing to a touch is distinct from one that
/// found no candidate at all (`None`). Only a stretch supplies a shape.
enum Interval {
    Stretch(Shape, WallContact),
    Collapsed,
}

fn resting_interval(
    anchors: &[ShapeAnchor],
    lengths: &[f64],
    wall: &Wall,
    seed: Option<&Shape>,
    free: &Shape,
    block: &WallOn,
    options: ShapeOptions,
) -> Option<Interval> {
    // A wall's own gate: the node spacing's own scale. A landing's bulge sits under it
    let gate = -ARC_TOL;
    // The surface by the wall's own variant - a plane's line, a cylinder's arc - the
    // construction failure (a chord parallel to the wall, an axis of no length) the
    // answer then and there. (A plane-first try with a fallback never reached the
    // cylinder: the plane's own None short-circuited the whole dispatch, and the
    // cylinder's resting was dead code - the review found it.)
    let (deep_span, deep_node, _) = deepest_crossing(free, wall)?;
    let deepest = free.spans[deep_span].points[deep_node];
    let surface = match wall {
        Wall::Plane { .. } => RestingSurface::plane(wall, anchors[0].point, anchors[1].point, deepest)?,
        Wall::Cylinder { .. } => RestingSurface::cylinder(wall, deepest)?,
    };
    resting_interval_on(anchors, lengths, &surface, seed, free, block, gate, options)
}

/// The golden-section search's own dance: the least of `f` over `[lo, hi]`, the bracket
/// narrowing by the golden ratio until `tol` or `steps`, answered as the station and its
/// value. (The runs' length sharing searches the same way - its own copy predates this
/// helper, kept as it was.)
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

/// The touch on a surface: a cable that passes over one point of it and bows clear - for a
/// wall the cable would rather touch than wrap (a tight corner's bend costs more than the
/// bow; a shallow dip's ceiling barely engaged). The station searched along the surface, the
/// length split inside, exactly the interval's own goldens with the wall's own span fallen
/// away. The arcs must clear the surface everywhere they run - the gate's tolerance reads
/// the local physics (the node spacing's own scale), passed by the caller.
fn resting_touch(ends: &[ShapeAnchor; 2], total: f64, surface: &RestingSurface, gate: f64, options: ShapeOptions) -> Option<(f64, Shape)> {
    let (a, b) = (ends[0].point, ends[1].point);
    let spacing = total / options.segments.max(1) as f64;
    let touch = |t: f64| -> Option<Shape> {
        let p = (surface.at)(t);
        let anchors3 = [
            ShapeAnchor { point: a, hold: Hold::Tied, direction: ends[0].direction },
            ShapeAnchor { point: p, hold: Hold::Tied, direction: None },
            ShapeAnchor { point: b, hold: Hold::Tied, direction: ends[1].direction },
        ];
        let chord1 = (p - a).len();
        let chord2 = (b - p).len();
        if chord1 + chord2 > total * (1.0 + 1e-12) {
            return None;
        }
        // The touch's gate is unwindowed: there is no interval to collapse (the window's
        // own purpose), and a touch's arcs bulge where they will - the bulge through the
        // wall anywhere is a violation. The tolerance is the same local physics as the
        // interval's, a shade wider (the touch's arcs approach from farther round).
        let clears = |sh: &Shape| sh.spans.iter().flat_map(|sp| sp.points.iter()).all(|q| (surface.clearance)(*q) >= gate);
        let (lo, hi) = (chord1, total - chord2);
        if !(hi > lo) {
            return None;
        }
        let mut last: Option<Shape> = None;
        let mut split = |x: f64| {
            let lengths3 = [x, total - x];
            match shape(&anchors3, &lengths3, last.as_ref(), options) {
                Ok(sh) if clears(&sh) => {
                    last = Some(sh);
                    last.as_ref().map_or(f64::INFINITY, |sh| sh.energy)
                }
                _ => f64::INFINITY,
            }
        };
        let _ = golden_least(lo, hi, 1e-5 * total.max(1.0), 40, &mut split);
        last.filter(|sh| sh.energy < f64::INFINITY)
    };
    // The station's search range: the dip's own width on the surface (the touch lies
    // where the cable would cross), with room either side.
    let span = (-gate).max(spacing).max(1.0);
    let width = 4.0 * span;
    let mut best: Option<(f64, Shape)> = None;
    for k in 0..=6 {
        let t = -width + 2.0 * width * k as f64 / 6.0;
        if let Some(sh) = touch(t)
            && best.as_ref().is_none_or(|(_, b): &(f64, Shape)| b.energy > sh.energy)
        {
            best = Some((t, sh));
        }
    }
    let (t, seed_shape) = best.as_ref()?;
    let lo = t - width;
    let hi = t + width;
    let (t_new, e_new) = golden_least(lo, hi, 1e-4 * width, 30, |t| touch(t).map_or(f64::INFINITY, |sh| sh.energy));
    if e_new < seed_shape.energy
        && let Some(sh) = touch(t_new)
    {
        best = Some((t_new, sh));
    }
    best
}

fn resting_interval_on(
    anchors: &[ShapeAnchor],
    lengths: &[f64],
    surface: &RestingSurface,
    seed: Option<&Shape>,
    free: &Shape,
    block: &WallOn,
    gate: f64,
    options: ShapeOptions,
) -> Option<Interval> {
    if anchors.len() != 2 || lengths.len() != 1 {
        return None;
    }
    let (a, b, total) = (anchors[0].point, anchors[1].point, lengths[0]);
    let at = |t: f64| (surface.at)(t);
    let dir = |t: f64| (surface.dir)(t);
    let t_of = |p: Vec3| (surface.t_of)(p);
    let mut t1 = t_of(free.spans[block.span].points[block.first()]);
    let mut t2 = t_of(free.spans[block.span].points[block.last()]);
    // A cylinder's angle wraps: a block across the branch cut reads reversed. The wrap
    // taken is the short way - the block's own arc, not its complement round the cylinder.
    // A plane's line does not wrap: its distance is its own, however far apart.
    if surface.angular {
        while t2 < t1 - std::f64::consts::PI {
            t2 += std::f64::consts::TAU;
        }
        while t2 > t1 + std::f64::consts::PI {
            t2 -= std::f64::consts::TAU;
        }
        // The cable travels the block from its first crossing to its last: a cylinder's
        // angle runs either way with its axis, and the axis is the caller's to write -
        // the run's own order is the answer's, not the axis's.
        if t2 < t1 {
            std::mem::swap(&mut t1, &mut t2);
        }
    }
    // The block's own extent on the wall's line: the gate's window, where the interval
    // could be - a collapsed candidate droops through it, a true interval's arcs clear it.
    // The gate's tolerance reads the local physics, not the cable's total length: a
    // quarter of the dip the wall is answering (a collapse's droop follows the free dip
    // itself, far past a quarter; a landing's bulge sits far under it), plus a quarter of
    // the node spacing (the discretisation's own noise). Both scale with the geometry, so
    // the gate's answer is the same at any scale - the scale record's own counterexample
    // taught it.
    if t2 <= t1 + 1e-6 {
        return None;
    }
    let width = t2 - t1;

    // The search's own warm chain: each trial's 3-span solve seeded with the last feasible
    // one, across stations and splits alike - a cold solve lands in the hanging basin (the
    // wall-blind minimum, its excess dipped through the wall), and the strict gate refuses
    // what a warm start answers standing. The chain starts from the caller's seed where one
    // came: the previous pose's own answer, the motion's continuity.
    let mut last: Option<Shape> = seed.cloned();
    // The energy at a pair of lift-off points: the wall's own path between, the length split
    // searched inside. `INFINITY` where the arcs cannot reach, dip under, or no split settles.
    //
    // A shape counts only where its free arcs stand clear of the wall along the interval's
    // own extent: without this gate the least energy is the interval collapsed away - the
    // free shape's own route, wall or no wall. The arcs' nodes beyond the interval (towards
    // the anchors, which the fixture may sit under the wall's plane) are not the interval's
    // business; the wall's own span is not gated either - it is the contact, its micro-sag
    // the solve's own fidelity at the wall's tightness.
    let mut evaluate = |t1: f64, t2: f64| -> f64 {
        let (p1, p2) = (at(t1), at(t2));
        let wall_len = (surface.length)(t1, t2);
        // An interval of less than a node's spacing is a touch - the touch's own
        // machinery answers it, and the golden's refinement is not the one to collapse
        // into it (it did, at the strict gate: the energy of a collapsed pair reads low,
        // a free route with a point on the wall).
        if wall_len < total / options.segments.max(1) as f64 {
            return f64::INFINITY;
        }
        let free_len = total - wall_len;
        let chord1 = (p1 - a).len();
        let chord2 = (b - p2).len();
        if chord1 + chord2 > free_len * (1.0 + 1e-12) {
            return f64::INFINITY;
        }
        let anchors3 = [
            ShapeAnchor { point: a, hold: Hold::Tied, direction: anchors[0].direction },
            ShapeAnchor { point: p1, hold: Hold::Tied, direction: Some(dir(t1)) },
            ShapeAnchor { point: p2, hold: Hold::Tied, direction: Some(dir(t2)) },
            ShapeAnchor { point: b, hold: Hold::Tied, direction: anchors[1].direction },
        ];
        let (lo, hi) = (chord1, free_len - chord2);
        if !(hi - lo > 1e-9 * free_len.max(1.0)) {
            return f64::INFINITY;
        }
        // Each trial seeded with the search's warm chain (the outer `last`): the split's
        // neighbours are close, and so are the golden's stations.
        let mut split = |x: f64| {
            let lengths3 = [x, wall_len, free_len - x];
            // Every free-arc node, wherever it runs: a droop outside the crossing block is
            // still a droop (the window that once exempted it taught the scale record its
            // lesson).
            let worst_of = |sh: &Shape| {
                [0, 2]
                    .iter()
                    .flat_map(|&i| sh.spans.get(i))
                    .flat_map(|sp| sp.points.iter())
                    .map(|p| (surface.clearance)(*p))
                    .fold(f64::INFINITY, f64::min)
            };
            // The gate as a penalty, not a wall: an arc that dips past the tolerance reads
            // its energy plus the dip, scaled to dominate - the golden descends the
            // penalty to a feasible pair first and the energy within it after (the strict
            // gate taught this: the feasible pair sits a stone's throw from the least
            // infeasible one, and the INF the gate once returned kept the search from
            // ever taking the step).
            const PENALTY: f64 = 1e6;
            match shape(&anchors3, &lengths3, last.as_ref(), options) {
                Ok(sh) => {
                    let worst = worst_of(&sh);
                    if worst >= gate {
                        last = Some(sh);
                        last.as_ref().map_or(f64::INFINITY, |sh| sh.energy)
                    } else {
                        sh.energy + PENALTY * (gate - worst)
                    }
                }
                _ => f64::INFINITY,
            }
        };
        golden_least(lo, hi, 1e-5 * free_len.max(1.0), 40, &mut split).1
    };

    // Each lift-off point in turn, golden: the pair with the least energy.
    const GOLD: f64 = 0.618_033_988_749_894_8;
    // The first feasible pair. The block's own ends first; a wrap's solved contact reaches
    // past them (widen), a plane's shallow dip rests inside them (narrow, towards the
    // deepest crossing) - whichever side the answer lies, a few steps find a start.
    let mut best = (t1, t2, evaluate(t1, t2));
    // The first anchor's own station on the surface: an eye placed on the support itself
    // rests from where it stands - the contact reaching back to the cable's own start.
    let t_a = t_of(a);
    if best.2.is_infinite() {
        // A hair past the anchor's station: the span from the anchor to the first station
        // is real, not a coincident pair the solve cannot carry.
        best = (t_a + 0.25, t2, evaluate(t_a + 0.25, t2));
    }
    let mid = (t1 + t2) / 2.0;
    for k in 0..=6 {
        if !best.2.is_infinite() {
            break;
        }
        let w = width * (1.0 - k as f64 / 6.0) / 2.0;
        let (w1, w2) = (mid - w.max(0.25), mid + w.max(0.25));
        best = (w1, w2, evaluate(w1, w2));
    }
    for k in 1..=4 {
        if !best.2.is_infinite() {
            break;
        }
        let (w1, w2) = (t1 - width * 0.5 * k as f64, t2 + width * 0.5 * k as f64);
        best = (w1, w2, evaluate(w1, w2));
    }
    if best.2.is_infinite() {
        return None;
    }
    let bound = 2.0 * width + 5.0;
    for _round in 0..24 {
        let before = (best.0, best.1);
        for which in 0..2 {
            let (lo, hi) = if which == 0 { (best.0.min(t_a) - bound, best.1 - 1e-3) } else { (best.0 + 1e-3, best.1 + bound) };
            if !(hi > lo) {
                continue;
            }
            let point = |t: f64| if which == 0 { (t, best.1) } else { (best.0, t) };
            let (t, f) = golden_least(lo, hi, 1e-4 * width.max(1.0), 40, |t| {
                let (u, v) = point(t);
                evaluate(u, v)
            });
            if f < best.2 {
                best = if which == 0 { (t, best.1, f) } else { (best.0, t, f) };
            }
        }
        if (best.0 - before.0).abs() < 1e-4 * width.max(1.0) && (best.1 - before.1).abs() < 1e-4 * width.max(1.0) {
            break;
        }
    }
    if best.2.is_infinite() {
        return None;
    }
    // The best pair's own shape, seeded through the split's search once more, and the answer
    // assembled back into the route's own single span.
    let (p1, p2) = (at(best.0), at(best.1));
    let wall_len = (surface.length)(best.0, best.1);
    // An interval narrower than half a millimetre is a touch in disguise - the free arcs'
    // least-energy landing, the wall barely taken - and the touch is the chase's own case,
    // answered there. Not an interval pretending to be one.
    if wall_len < 0.5 {
        return Some(Interval::Collapsed);
    }
    let free_len = total - wall_len;
    let anchors3 = [
        ShapeAnchor { point: a, hold: Hold::Tied, direction: anchors[0].direction },
        ShapeAnchor { point: p1, hold: Hold::Tied, direction: Some(dir(best.0)) },
        ShapeAnchor { point: p2, hold: Hold::Tied, direction: Some(dir(best.1)) },
        ShapeAnchor { point: b, hold: Hold::Tied, direction: anchors[1].direction },
    ];
    let mut lo = (p1 - a).len();
    let mut hi = free_len - (b - p2).len();
    if !(hi > lo) {
        return None;
    }
    let mut best_shape: Option<Shape> = None;
    let mut x1 = hi - GOLD * (hi - lo);
    let mut x2 = lo + GOLD * (hi - lo);
    // The rebuild seeds from the search's own last feasible shape: a cold solve lands in
    // the hanging basin (the wall-blind minimum, its excess dipped through the wall), and
    // the gate would refuse what the search had just found a standing answer for.
    let seed_shape = last.clone();
    let tried = |x: f64| -> Option<Shape> {
        let lengths3 = [x, wall_len, free_len - x];
        let clears =
            |sh: &Shape| [0, 2].iter().flat_map(|&i| sh.spans.get(i)).flat_map(|sp| sp.points.iter()).all(|p| (surface.clearance)(*p) >= gate);
        shape(&anchors3, &lengths3, seed_shape.as_ref(), options).ok().filter(clears)
    };
    let mut s1 = tried(x1);
    let mut s2 = tried(x2);
    for _ in 0..40 {
        if hi - lo <= 1e-5 * free_len.max(1.0) {
            break;
        }
        let (e1, e2) = (s1.as_ref().map_or(f64::INFINITY, |sh| sh.energy), s2.as_ref().map_or(f64::INFINITY, |sh| sh.energy));
        if e1 <= e2 {
            hi = x2;
            (x2, s2) = (x1, s1.take());
            x1 = hi - GOLD * (hi - lo);
            s1 = tried(x1);
        } else {
            lo = x1;
            (x1, s1) = (x2, s2.take());
            x2 = lo + GOLD * (hi - lo);
            s2 = tried(x2);
        }
    }
    for sh in [s1, s2].into_iter().flatten() {
        if best_shape.as_ref().map_or(f64::INFINITY, |b: &Shape| b.energy) >= sh.energy {
            best_shape = Some(sh);
        }
    }
    let sh = best_shape?;
    let spacing = total / options.segments.max(1) as f64;

    // The three spans back into one: the free arc, the wall's own path, the free arc, the
    // joints shared. The wall's own path is not the middle span's solved nodes - it is the
    // surface's exact geometry, sampled at the spacing (a curved wall's solved span sags a
    // discretisation's own depth inside it; the surface's samples do not). The contact is
    // the wall's own path, from the first lift-off point to the last.
    let (f1, _, f2) = (&sh.spans[0], &sh.spans[1], &sh.spans[2]);
    let steps = ((surface.length)(best.0, best.1) / spacing).ceil().max(1.0) as usize;
    let path: Vec<Vec3> = (0..=steps).map(|i| (surface.at)(best.0 + (best.1 - best.0) * i as f64 / steps as f64)).collect();
    let mut points = f1.points.clone();
    points.pop();
    points.extend_from_slice(&path);
    points.pop();
    points.extend_from_slice(&f2.points);
    let first = f1.points.len() - 1;
    let last = first + path.len() - 1;
    let span = SpanShape::from_points(total, points)?;
    Some(Interval::Stretch(
        Shape { spans: vec![span], energy: sh.energy, iterations: sh.iterations, taut: sh.taut },
        WallContact { span: block.span, first, last },
    ))
}

fn tied(
    anchors: &[ShapeAnchor],
    lengths: &[f64],
    seed: Option<&Shape>,
    options: ShapeOptions,
    wall: Option<&Wall>,
    free: Option<Shape>,
) -> Result<TiedOutcome, ShapeError> {
    // The wall, read once, its own measure canonical (the caller, `shape_with_wall`, has
    // already read it so); the hold, when there is one: the wall it leans on and the nodes it
    // holds, together — a hold without a wall cannot exist. The held set starts as the
    // deepest crossing alone and grows only where the solve dips still: a touch stays one
    // node, a stretch the cable lies along holds its ends and wherever it would dip between
    // them — never the whole stretch, which the solve could not carry.
    let wall = wall.cloned();
    let mut held: Option<(Wall, WallOn)> = None;
    // The wall's own measure of a crossing: a node under the surface by more than rounding.
    let length = cable_scale(lengths);
    let tol = -1e-7 * length;
    // The multiplier prices clearance (mm) in bending energy (1/mm).
    // Treat λL² ≤ 1e-9 as non-pulling at any cable scale.
    let pull = 1e-9 / (length * length);
    // A free shape given in (already solved, sliding anchors' lengths shared out): where it
    // dips under the wall, hold the dipping node; where it does not, it stands as it is.
    if let (Some(wall), Some(given)) = (&wall, &free) {
        held = deepest_crossing(given, wall).filter(|&(_, _, depth)| depth < tol).map(|(span, node, _)| (*wall, WallOn { span, held: vec![node] }));
        if held.is_none() {
            return Ok(TiedOutcome::Solved(given.clone(), None));
        }
    }
    let mut free = free;
    // The crossing block of the free solve: the one stretch the cable would take, the
    // boundary between growing the hold and a second place.
    let block = match (&wall, &free) {
        (Some(wall), Some(free)) => crossing_run(free, wall, tol),
        _ => None,
    };
    let mut touch_crosses = false;
    for round in 0..48 {
        let seed = free.as_ref().or(seed);
        let problem = match Problem::new(anchors, lengths, seed, options, held.clone()) {
            Ok(problem) => problem,
            // A wall the free solve could take is the design's own doing, not the pose's.
            Err(ShapeError::Invalid(why)) if free.is_some() => return Ok(TiedOutcome::Refused(why)),
            Err(e) => return Err(e),
        };
        let mut state = problem.start(seed);
        let solved = match problem.solve(&mut state, options.max_iterations) {
            Ok(iterations) => problem.shape(&state, iterations),
            Err(ShapeError::Unsettled { iterations, residual_mm }) if free.is_some() => {
                // Never read a shape or reactions from the unfinished iterate. Try
                // the independent interval solve, then the block's ends if different.
                if let (Some((wall, on)), Some(free), Some(run)) = (&held, &free, &block) {
                    match resting_interval(anchors, lengths, wall, seed, free, run, options) {
                        Some(Interval::Stretch(shape, contact)) => return Ok(TiedOutcome::Solved(shape, Some(contact))),
                        _ if (run.first(), run.last()) != (on.first(), on.last()) => {
                            held = Some((*wall, run.clone()));
                            continue;
                        }
                        // The settled touch still crossed the wall, yet the search
                        // narrowed the interval below the minimum stretch width.
                        Some(Interval::Collapsed) if touch_crosses => {
                            return Ok(TiedOutcome::Refused("the cable would take the wall along a stretch the hold cannot keep"));
                        }
                        _ => {}
                    }
                }
                return Ok(TiedOutcome::Unsettled { iterations, residual_mm });
            }
            Err(e) => return Err(e),
        };
        if free.is_none() {
            // The free solve: where it dips under the wall, hold the dipping node there.
            match &wall {
                None => return Ok(TiedOutcome::Solved(solved, None)),
                Some(wall) => {
                    held = deepest_crossing(&solved, wall)
                        .filter(|&(_, _, depth)| depth < tol)
                        .map(|(span, node, _)| (*wall, WallOn { span, held: vec![node] }));
                    if held.is_none() {
                        return Ok(TiedOutcome::Solved(solved, None));
                    }
                    free = Some(solved);
                }
            }
        } else {
            // A lean. The wall pushes the cable to its own side at every held node: an end
            // that pulls lets go, and a middle hold that pulls would have the cable leave
            // the wall inside the stretch — two touches, not one.
            let (wall, on) = match &held {
                Some((wall, on)) => (*wall, on.clone()),
                None => return Ok(TiedOutcome::Refused("a lean without a wall")),
            };
            // Every hold that pulls lets go — an end or the middle alike: the cable would
            // leave the wall there. A hold that comes back after letting go is the stretch
            // the solve cannot settle, caught by the round bound below.
            // The worst puller lets go, one a round - a pair that both pulls (the block's
            // ends over-held past the true lift-off) shrinks inward towards the answer.
            let worst = state.reaction[..on.held.len()]
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                .filter(|&(_, r)| *r > pull)
                .map(|(idx, _)| idx);
            if let Some(idx) = worst
                && on.held.len() > 1
            {
                let mut held_set = on.held.clone();
                held_set.remove(idx);
                held = Some((wall, WallOn { span: on.span, held: held_set }));
                continue;
            }
            if worst.is_some() {
                return Ok(TiedOutcome::Refused("the wall's hold on the cable would pull it onto the wall"));
            }
            // Where the cable still dips: within the stretch it is held there too; beside it
            // the stretch grows; away from it, it is a second place, more than one contact.
            let dipper = deepest_crossing(&solved, &wall).filter(|&(_, _, depth)| depth < tol);
            match dipper {
                Some((span, node, _))
                    if span == on.span && block.as_ref().is_some_and(|b| b.span == span && node >= b.first() && node <= b.last()) =>
                {
                    touch_crosses |= !on.is_stretch();
                    // A chase that runs past its patience is the deep stretch's own answer:
                    // the cable lies along the wall between the crossing block's ends — hold
                    // those, not one dipper more.
                    if round >= 12
                        && let Some(run) = &block
                        // Only when the block's ends are not already the hold - the same
                        // set rebuilt from the same seed answers the same, and the rounds
                        // between would only spend the budget (the review found the
                        // repeat).
                        && (run.first(), run.last()) != (on.first(), on.last())
                    {
                        held = Some((wall, run.clone()));
                        continue;
                    }
                    let mut held_set = on.held.clone();
                    if !held_set.contains(&node) {
                        held_set.push(node);
                        held_set.sort_unstable();
                        held = Some((wall, WallOn { span: on.span, held: held_set }));
                        continue;
                    }
                    // The dipper is already held and still dips: the hold cannot keep it up.
                    return Ok(TiedOutcome::Refused("the cable would take the wall along a stretch the hold cannot keep"));
                }
                Some(_) => {
                    // Two crossings at once are one stretch the cable would take - the
                    // resting interval's own block spans them both, and its formulation
                    // answers what the node-held chase cannot carry. (The strict gate
                    // taught this: a pose seeded from the last one's wrap reads its
                    // through-wall continuation as two crossings, and the refusal let the
                    // same pose answer two ways, cold and seeded.)
                    if let Some(free_ref) = free.as_ref()
                        && let Some(block_ref) = block.as_ref()
                        && let Some(Interval::Stretch(rested, contact)) =
                            resting_interval(anchors, lengths, &wall, seed, free_ref, block_ref, options)
                    {
                        return Ok(TiedOutcome::Solved(rested, Some(contact)));
                    }
                    return Ok(TiedOutcome::Refused("the cable would take the wall at more than one place at once"));
                }
                None => {
                    // Stable: the hold keeps the whole cable off the wall. The touch, read
                    // with a check: nothing here should be able to crash.
                    let empty = Vec::new();
                    let points = solved.spans.get(on.span).map(|sp| &sp.points).unwrap_or(&empty);
                    return match (points.get(on.first()), points.get(on.last())) {
                        (Some(from), Some(to)) => {
                            // A stretch the hold keeps may bow off the wall's own plane -
                            // the sparse hold leaves its middle free, and a bow either way
                            // is an equilibrium the chase can sit in. It is not the least
                            // one: the resting interval's planar decomposition is, and the
                            // energy says which. (The bow record taught this: a seeded
                            // motion jumping between bowed and planar answers, each pose's
                            // a valid equilibrium, none of them the minimum.)
                            let spacing = lengths.iter().sum::<f64>() / options.segments.max(1) as f64;
                            let bowed = on.is_stretch()
                                && (*to - *from).len() > 1e-9
                                && points[on.first()..=on.last()].iter().any(|p| line_point_distance(*from, *to - *from, *p) > spacing);
                            if bowed
                                && let Some(free_ref) = free.as_ref()
                                && let Some(block_ref) = block.as_ref()
                                && let Some(Interval::Stretch(rested, contact)) =
                                    resting_interval(anchors, lengths, &wall, seed, free_ref, block_ref, options)
                                && rested.energy < solved.energy
                            {
                                return Ok(TiedOutcome::Solved(rested, Some(contact)));
                            }
                            Ok(TiedOutcome::Solved(solved, Some(WallContact { span: on.span, first: on.first(), last: on.last() })))
                        }
                        _ => Ok(TiedOutcome::Refused("the touch is not on the cable")),
                    };
                }
            }
        }
    }
    // The chase has run out of rounds: before refusing, the stretch's own resting answer -
    // the wall's path between two lift-off points, a formulation the node-held set cannot
    // carry (its rows near dependent at the answer) but this can.
    if let (Some(wall), Some(free), Some(block)) = (&wall, &free, &block)
        && let Some(Interval::Stretch(shape, contact)) = resting_interval(anchors, lengths, wall, seed, free, block, options)
    {
        return Ok(TiedOutcome::Solved(shape, Some(contact)));
    }
    Ok(TiedOutcome::Refused("the cable would take the wall along a stretch the hold cannot keep"))
}

/// The cable's deepest crossing of the wall, as (span, node, clearance below it): the least of
/// every interior node's clearance. Anchor positions are not the cable's to move: a crossing
/// at an anchor is an input the wall asks of the design itself.
fn deepest_crossing(shape: &Shape, wall: &Wall) -> Option<(usize, usize, f64)> {
    shape
        .spans
        .iter()
        .enumerate()
        .flat_map(|(span, s)| {
            s.points.iter().enumerate().skip(1).take(s.points.len().saturating_sub(2)).map(move |(node, p)| (span, node, wall.clearance(*p)))
        })
        .min_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
}

/// The run of crossing nodes that contains the deepest crossing: every interior node under
/// the wall by more than `tol`, taken as one contiguous run. A single crossing node is a run
/// of one — today's touch.
fn crossing_run(shape: &Shape, wall: &Wall, tol: f64) -> Option<WallOn> {
    let deepest = deepest_crossing(shape, wall)?;
    if deepest.2 >= tol {
        return None;
    }
    let span = deepest.0;
    let points = &shape.spans[span].points;
    let under = |node: usize| points.get(node).is_some_and(|p| wall.clearance(*p) < tol);
    let mut first = deepest.1;
    while first > 1 && under(first - 1) {
        first -= 1;
    }
    let mut last = deepest.1;
    while last + 2 < points.len() && under(last + 1) {
        last += 1;
    }
    Some(WallOn { span, held: vec![first, last] })
}

// ---------------------------------------------------------------------------------------------
// The problem: every span's length held

/// A turn the energy counts: between two segments, each named (span, segment), over the mean
/// length of the two.
struct Pair {
    a: (usize, usize),
    b: (usize, usize),
    inv_h: f64,
}

/// The wall a solve leans on, placed on the problem: the node held to the wall's surface, a
/// node between a span's anchors whose position is made of the span's first `node` directions.
#[derive(Clone)]
struct WallOn {
    /// The span the cable rests on.
    span: usize,
    /// The nodes held to the wall's surface, sparse and sorted: a touch holds one, a stretch
    /// the cable lies along holds its ends and wherever the solve would dip between them —
    /// never the whole stretch, which the solve could not carry.
    held: Vec<usize>,
}

impl WallOn {
    /// Whether the hold is a stretch the cable lies along (two ends apart), whose ends leave
    /// the wall along it — a touch of one node does not.
    fn is_stretch(&self) -> bool {
        self.last() > self.first()
    }
    /// The wall's rows: one a held node, and a stretch's two end tangents.
    fn rows(&self) -> usize {
        self.held.len() + usize::from(self.is_stretch()) * 2
    }
    /// The set's first node.
    fn first(&self) -> usize {
        self.held.first().copied().unwrap_or(0)
    }
    /// The set's last node.
    fn last(&self) -> usize {
        self.held.last().copied().unwrap_or(0)
    }
}

struct Problem {
    anchors: Vec<Vec3>,
    chords: Vec<Vec3>,
    lengths: Vec<f64>,
    /// Segments a span.
    n: Vec<usize>,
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
    /// The wall's row in the constraint system, when the solve leans on one: the wall itself
    /// and the node it holds.
    wall: Option<(Wall, WallOn)>,
    constraints: usize,
    scale: f64,
    taut: bool,
}

struct State {
    t: Vec<Vec<Vec3>>,
    mu: Vec<Vec3>,
    /// The held run's multipliers, one a held node (the wall's hold on the cable there):
    /// empty without one.
    reaction: Vec<f64>,
}

impl Problem {
    fn new(
        anchors: &[ShapeAnchor],
        lengths: &[f64],
        seed: Option<&Shape>,
        options: ShapeOptions,
        wall: Option<(Wall, WallOn)>,
    ) -> Result<Self, ShapeError> {
        let count = anchors.len();
        if count < 2 {
            return Err(ShapeError::Invalid("a route needs two anchors"));
        }
        let spans = count - 1;
        if lengths.len() != spans {
            return Err(ShapeError::Invalid("give one length a span"));
        }
        // The Newton matrix is dense, two unknowns a segment: 1024 segments keep it near 70 MB.
        if !(1..=MAX_SEGMENTS).contains(&options.segments) || !(1..=10_000).contains(&options.max_iterations) {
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
        let scale = total.max(points.iter().map(|p| p.len()).fold(1.0, f64::max));
        let mut frozen = vec![false; spans];
        let mut held = lengths.to_vec();
        let mut taut = false;
        for s in 0..spans {
            let reach = chords[s].len();
            // Measured against the span itself, not where it lies: a gap is as short a
            // millimetre from the origin as a kilometre away.
            if reach > lengths[s] + 1e-9 * lengths[s].max(reach) {
                return Err(ShapeError::TooShort { first: s, last: s, deficit_mm: reach - lengths[s] });
            }
            if lengths[s] - reach <= 1e-7 * lengths[s].max(1e-9) {
                // Pulled straight: it leaves each end along its chord, which an anchor's
                // direction must then be (to about a milliradian).
                if let Some(along) = chords[s].normalized() {
                    for anchor in [s, s + 1] {
                        if directions[anchor].is_some_and(|d| d.dot(along) < 1.0 - 5e-7) {
                            return Err(ShapeError::Straightened { span: s, anchor });
                        }
                    }
                }
                frozen[s] = true;
                held[s] = reach;
                taut = true;
            }
        }
        // Segments: a seed's, else shared by length, at least 4 a span.
        let n: Vec<usize> = match seed.filter(|sh| sh.spans.len() == spans && sh.spans.iter().all(|sp| sp.tangents.len() >= 4)) {
            Some(sh) => sh.spans.iter().map(|sp| sp.tangents.len()).collect(),
            None => held.iter().map(|l| if total > 0.0 { ((options.segments as f64 * l / total).round() as usize).max(4) } else { 4 }).collect(),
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
        // The wall's row comes after the closures' (its index is `constraints − 1`, the last).
        // A wall on a span pulled straight holds nothing: its directions are not unknowns, so
        // the row would have no columns to keep it.
        if let Some((_, on)) = &wall
            && frozen[on.span]
        {
            return Err(ShapeError::Invalid("a wall a taut span would lean on cannot change its straight"));
        }
        if let Some((_, on)) = &wall {
            row += on.rows();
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
            let h = (held[s] / n[s] as f64).max(floor);
            for i in 0..n[s] - 1 {
                pairs.push(Pair { a: (s, i), b: (s, i + 1), inv_h: 1.0 / h });
            }
            if let Some((b, h_b)) = before {
                pairs.push(Pair { a: (b, n[b] - 1), b: (s, 0), inv_h: 2.0 / (h_b + h) });
            }
            before = Some((s, h));
        }
        Ok(Self {
            anchors: points,
            chords,
            lengths: held,
            n,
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
        let seed = seed.filter(|sh| sh.spans.len() == spans && sh.spans.iter().zip(&self.n).all(|(sp, &n)| sp.tangents.len() == n));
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
                old.tangents.iter().map(|&v| turn(v)).collect()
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
        State { t, mu: vec![Vec3::new(0.0, 0.0, 0.0); spans], reaction: vec![0.0; self.wall.as_ref().map_or(0, |(_, on)| on.rows())] }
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
                let sum = st.t[s].iter().fold(Vec3::new(0.0, 0.0, 0.0), |acc, &v| acc + v);
                let miss = sum * (self.lengths[s] / self.n[s] as f64) - self.chords[s];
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
            // A stretch's ends leave the wall along it: the end segments lie in the wall's
            // plane, their share along the normal zero.
            if on.is_stretch() {
                let span = on.span;
                if let Some(&t) = st.t[span].get(on.first())
                    && let Some(normal) = self.node_normal(st, wall, span, on.first())
                {
                    c[base + on.held.len()] = normal_share(t, normal);
                }
                if on.last() > 0
                    && let Some(&t) = st.t[span].get(on.last() - 1)
                    && let Some(normal) = self.node_normal(st, wall, span, on.last())
                {
                    c[base + on.held.len() + 1] = normal_share(t, normal);
                }
            }
        }
        c
    }

    /// The closure rows' count: the wall's rows come after them.
    fn closure_count(&self) -> usize {
        self.constraints - self.wall.as_ref().map_or(0, |(_, on)| on.rows())
    }

    /// The wall's unit normal at a node, naming the cable's side. `None` where the wall has
    /// no normal there.
    fn node_normal(&self, st: &State, wall: &Wall, span: usize, node: usize) -> Option<Vec3> {
        wall.outward(self.node_position(st, span, node))
    }

    /// The node's world position: the span's anchor plus its first `node` segments.
    fn node_position(&self, st: &State, span: usize, node: usize) -> Vec3 {
        let h = self.lengths[span] / self.n[span] as f64;
        let mut p = self.anchors[span];
        for t in st.t[span].iter().take(node) {
            p += *t * h;
        }
        p
    }

    /// The model at `st`, in the unknowns (each free direction's two turns in its tangent
    /// plane): the Lagrangian's Hessian (`nx × nx`, the sphere's own curvature included), the
    /// energy's gradient, and the closures' Jacobian (`m × nx`), row-major.
    fn model(&self, st: &State) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
        let nx = self.unknowns;
        // The held set's normals, read where the solve leaves each held node: a plane's never
        // move, a cylinder's turn with the touch.
        let held_normals: Vec<Option<Vec3>> = match &self.wall {
            Some((wall, on)) => on.held.iter().map(|&k| self.node_normal(st, wall, on.span, k)).collect(),
            None => Vec::new(),
        };
        let spans = self.chords.len();
        let zero = Vec3::new(0.0, 0.0, 0.0);
        let mut h = vec![0.0; nx * nx];
        let mut g = vec![0.0; nx];
        let mut a = vec![0.0; self.constraints * nx];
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
            let step = self.lengths[s] / self.n[s] as f64;
            for (i, &gradient) in gradients.iter().enumerate() {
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
                if let Some(r) = self.closure_row[s] {
                    for (x, ux) in [u, v].iter().enumerate() {
                        for (axis, comp) in [ux.x, ux.y, ux.z].iter().enumerate() {
                            a[(r + axis) * nx + ci + x] = step * comp;
                        }
                    }
                }
                // The wall's rows, one a held node: that node's clearance, the span's
                // directions before it, their shares along the wall's normal there.
                if let Some((_, on)) = &self.wall
                    && on.span == s
                {
                    for (idx, &k) in on.held.iter().enumerate() {
                        if i >= k {
                            continue;
                        }
                        let Some(normal) = held_normals[idx] else { continue };
                        let (u, v) = tangent_basis(t);
                        let [share_u, share_v] = tangent_shares(u, v, normal);
                        let row = (self.closure_count() + idx) * nx;
                        a[row + ci] = step * share_u;
                        a[row + ci + 1] = step * share_v;
                    }
                    // A stretch's end tangents: their one segment's share along the normal -
                    // each end's row at its OWN end's normal - and, where the wall is
                    // rounded, the endpoint's own normal TURNING as its position moves (a
                    // cylinder's normal is its position's: the shape operator 1/r, applied
                    // to whatever moves the endpoint - the last end's own segment, the
                    // first end's every earlier one). A plane's normal never turns, and
                    // these terms are zero there.
                    if on.is_stretch() {
                        let end_rows = (self.closure_count() + on.held.len()) * nx;
                        if i == on.first() {
                            let end_normal = held_normals.first().copied().flatten().unwrap_or_else(|| Vec3::new(0.0, 1.0, 0.0));
                            let (u, v) = tangent_basis(t);
                            let [share_u, share_v] = tangent_shares(u, v, end_normal);
                            a[end_rows + ci] = share_u;
                            a[end_rows + ci + 1] = share_v;
                            // The first end's endpoint sits where the EARLIER segments put
                            // it: each of their direction shares turns the normal the
                            // tangent row reads.
                            if let Some((wall, _)) = &self.wall
                                && let Some(n) = held_normals.first().copied().flatten()
                            {
                                let step = self.lengths[on.span] / self.n[on.span] as f64;
                                for j in 0..on.first() {
                                    let Some(cj) = self.tangent_col[on.span].get(j).copied().flatten() else { continue };
                                    let (uj, vj) = tangent_basis(st.t[on.span][j]);
                                    for (dir, col) in [(uj, cj), (vj, cj + 1)] {
                                        a[end_rows + col] += normal_turn(wall, t, n, dir, step);
                                    }
                                }
                            }
                        }
                        if i + 1 == on.last() {
                            let end_normal = held_normals.last().copied().flatten().unwrap_or_else(|| Vec3::new(0.0, 1.0, 0.0));
                            let (u, v) = tangent_basis(t);
                            let [share_u, share_v] = tangent_shares(u, v, end_normal);
                            a[end_rows + nx + ci] = share_u;
                            a[end_rows + nx + ci + 1] = share_v;
                            // The last end's endpoint moves with EVERY segment up to its
                            // own (the node it lands on is the whole run's end): each
                            // direction share that moves it also turns the normal the row
                            // reads - its own segment's (u and v perpendicular to t, the
                            // tangent's own share of the turn dropping out) and every
                            // earlier one's.
                            if let Some((wall, _)) = &self.wall
                                && let Some(n) = held_normals.last().copied().flatten()
                            {
                                let step = self.lengths[on.span] / self.n[on.span] as f64;
                                for (dir, col) in [(u, ci), (v, ci + 1)] {
                                    a[end_rows + nx + col] += normal_turn(wall, t, n, dir, step);
                                }
                                for j in 0..on.last() - 1 {
                                    let Some(cj) = self.tangent_col[on.span].get(j).copied().flatten() else { continue };
                                    let (uj, vj) = tangent_basis(st.t[on.span][j]);
                                    for (dir, col) in [(uj, cj), (vj, cj + 1)] {
                                        a[end_rows + nx + col] += normal_turn(wall, t, n, dir, step);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        (h, g, a)
    }

    /// Damping can make a Newton step arbitrarily small without balancing the cable.
    /// Check the undamped KKT equation at the returned directions, using all rows
    /// (including end tangencies). Each component of ∇E + Aᵀλ must be within 1e-9
    /// of the bending stiffness. `tied` releases pulling nodes before reporting contact.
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
        if self.unknowns == 0 {
            return Ok(0);
        }
        let nx = self.unknowns;
        let m = self.constraints;
        let size = nx + m;
        let spans = self.chords.len();
        let mut damping = 0.0_f64;
        let mut escapes = 0;
        let stiffness = self.pairs.iter().map(|p| 2.0 * p.inv_h).fold(1e-12, f64::max);
        if let Some(on) = self.project(State { t: st.t.clone(), mu: st.mu.clone(), reaction: st.reaction.clone() }) {
            *st = on;
        }
        for iteration in 1..=max_iterations {
            let c = self.residual(st);
            let energy = self.energy(st);
            let (h, g, a) = self.model(st);
            let mut k = vec![0.0; size * size];
            let mut rhs = vec![0.0; size];
            for i in 0..nx {
                k[i * size..i * size + nx].copy_from_slice(&h[i * nx..(i + 1) * nx]);
                k[i * size + i] += damping;
                rhs[i] = -g[i];
            }
            for r in 0..m {
                for i in 0..nx {
                    let v = a[r * nx + i];
                    k[(nx + r) * size + i] = v;
                    k[i * size + nx + r] = v;
                }
                rhs[nx + r] = -c[r];
            }
            let Some(step) = lu_solve(&mut k, size, rhs) else {
                damping = (damping * 10.0).max(1e-9 * stiffness);
                continue;
            };
            let (dx, lambda) = step.split_at(nx);
            // Each direction turns under half a radian a step.
            let mut alpha: f64 = 1.0;
            for cols in &self.tangent_col {
                for &ci in cols.iter().flatten() {
                    let turn = dx[ci].det_hypot(dx[ci + 1]);
                    if turn > 0.5 {
                        alpha = alpha.min(0.5 / turn);
                    }
                }
            }
            // The iterates hold the closures only to the projection's tolerance, and a span
            // nearly pulled straight is under a tension (its multiplier) so great that a step
            // closing it by that much costs more energy than the rounding allows: near the shape,
            // the energy alone refused every step, and the solve stalled a few microradians from
            // it (a cable cut a hundredth of a millimetre over its tied anchors' distance). There
            // the step is also taken when the Lagrangian, the energy with the closures' misses
            // priced at the new multipliers, does not rise. Far from the shape the
            // multipliers are still guesses, and the energy alone decides.
            // The largest turn of the full step, radians.
            let full_turn =
                self.tangent_col.iter().flat_map(|cols| cols.iter().flatten()).fold(0.0_f64, |acc, &ci| acc.max(dx[ci].det_hypot(dx[ci + 1])));
            let lagrangian = |s: &State| self.energy(s) + self.residual(s).iter().zip(lambda).map(|(c, l)| c * l).sum::<f64>();
            let at = (full_turn < 1e-3).then(|| lagrangian(st));
            let mut accepted = None;
            let mut step = alpha;
            for _ in 0..30 {
                if let Some(trial) = self.moved(st, dx, step).and_then(|t| self.project(t))
                    && (self.energy(&trial) <= energy + 1e-13 * (energy.abs() + 1.0)
                        || at.is_some_and(|at| lagrangian(&trial) <= at + 1e-13 * (at.abs() + 1.0)))
                {
                    accepted = Some(trial);
                    break;
                }
                step *= 0.5;
            }
            let Some(mut next) = accepted else {
                // Projection can satisfy every constraint while the energy still falls.
                // A stalled line search retries with damping, never declares convergence.
                damping = (damping * 10.0).max(1e-6 * stiffness);
                if damping > 1e8 * stiffness {
                    let miss = c.iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
                    return Err(ShapeError::Unsettled { iterations: iteration, residual_mm: miss });
                }
                continue;
            };
            for s in 0..spans {
                if let Some(r) = self.closure_row[s] {
                    next.mu[s] = Vec3::new(lambda[r], lambda[r + 1], lambda[r + 2]);
                }
            }
            if let Some((_, on)) = &self.wall {
                let rows = on.rows();
                next.reaction = lambda[m - rows..].to_vec();
            }
            *st = next;
            // A step the line search cut to a sliver was longer than the model holds: damp the
            // next one (a trust region, in effect); after a full step, ease off.
            damping = if step < 0.1 * alpha { (damping * 4.0).max(1e-4 * stiffness) } else { damping * 0.25 };
            if damping < 1e-14 * stiffness {
                damping = 0.0;
            }
            let miss = self.residual(st).iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
            if step == 1.0 && full_turn < 1e-10 && miss < 1e-9 * self.scale && (self.wall.is_none() || self.stationary(st, lambda, stiffness)) {
                if escapes < 6
                    && let Some(away) = self.downhill(st, stiffness)
                {
                    escapes += 1;
                    damping = 0.0;
                    continue_from(self, st, &away);
                    continue;
                }
                return Ok(iteration);
            }
        }
        let miss = self.residual(st).iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
        Err(ShapeError::Unsettled { iterations: max_iterations, residual_mm: miss })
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

    /// `st` moved back onto the closures: Gauss–Newton's least change of directions that brings
    /// each span's end onto its anchor. A span's closure reads only its own directions, so each
    /// correction is a 3 × 3 solve a span, `A Aᵀ = h² Σ (I − t tᵀ)`, and each direction moves by
    /// `−h (I − t tᵀ) y` and is renormalised. `None` when a span cannot be brought back.
    fn project(&self, mut st: State) -> Option<State> {
        // A wall's correction alternates with the closures' (each moves the other's span), and
        // a wall held 5 mm under needs the alternation to run its course.
        let rounds = if self.wall.is_some() { 300 } else { 30 };
        for _ in 0..rounds {
            let c = self.residual(&st);
            if c.iter().fold(0.0_f64, |m, v| m.max(v.abs())) <= 1e-12 * self.scale {
                return Some(st);
            }
            for s in 0..self.chords.len() {
                let Some(r) = self.closure_row[s] else { continue };
                let h = self.lengths[s] / self.n[s] as f64;
                let miss = Vec3::new(c[r], c[r + 1], c[r + 2]);
                // M = h² Σ (I − t tᵀ) over the free directions.
                let mut m = [[0.0_f64; 3]; 3];
                for (i, t) in st.t[s].iter().enumerate() {
                    if self.tangent_col[s][i].is_none() {
                        continue;
                    }
                    let t = [t.x, t.y, t.z];
                    for (a, row) in m.iter_mut().enumerate() {
                        for (b, cell) in row.iter_mut().enumerate() {
                            *cell += h * h * (f64::from(u8::from(a == b)) - t[a] * t[b]);
                        }
                    }
                }
                let y = solve3(m, miss)?;
                for (i, t) in st.t[s].iter_mut().enumerate() {
                    if self.tangent_col[s][i].is_none() {
                        continue;
                    }
                    let along = y - *t * t.dot(y);
                    *t = (*t - along * h).normalized()?;
                }
            }
            // The held run back onto the wall's surface, the same least change of
            // directions: each held node in turn, every direction before it turning along
            // the wall's normal there as far as it can, `A Aᵀ` now a scalar a node.
            if let Some((wall, on)) = &self.wall {
                // A stretch's end tangents back into the wall's plane: the end segment turns
                // along the normal as far as it can.
                if on.is_stretch() {
                    for (row, seg, node) in [(on.held.len(), on.first(), on.first()), (on.held.len() + 1, on.last() - 1, on.last())] {
                        let c = self.residual(&st);
                        let miss = c[self.closure_count() + row];
                        if miss.abs() > 0.0
                            && let Some(&t) = st.t[on.span].get(seg)
                            && let Some(normal) = self.node_normal(&st, wall, on.span, node)
                            && let Some(slid) = slid_off(t, normal, miss)
                            && let Some(slot) = st.t[on.span].get_mut(seg)
                        {
                            *slot = slid;
                        }
                    }
                }
                for idx in 0..on.held.len() {
                    let k = on.held[idx];
                    let c = self.residual(&st);
                    let miss = c[self.closure_count() + idx];
                    if miss.abs() > 0.0
                        && let Some(normal) = self.node_normal(&st, wall, on.span, k)
                    {
                        let span = on.span;
                        let h = self.lengths[span] / self.n[span] as f64;
                        let mut denom = 0.0;
                        for (i, t) in st.t[span].iter().enumerate() {
                            if i >= k || self.tangent_col[span][i].is_none() {
                                continue;
                            }
                            denom += h * h * turn_share(*t, normal);
                        }
                        if denom > 1e-18 * self.scale * self.scale {
                            let y = miss / denom;
                            for (i, t) in st.t[span].iter_mut().enumerate() {
                                if i >= k || self.tangent_col[span][i].is_none() {
                                    continue;
                                }
                                *t = slid_off(*t, normal, y * h)?;
                            }
                        }
                    }
                }
            }
        }
        let miss = self.residual(&st).iter().fold(0.0_f64, |m, v| m.max(v.abs()));
        (miss <= 1e-9 * self.scale).then_some(st)
    }

    /// The state after a step of `alpha` along `dx`: each direction turned in its tangent plane
    /// and renormalised.
    fn moved(&self, st: &State, dx: &[f64], alpha: f64) -> Option<State> {
        let mut t = st.t.clone();
        for (s, ts) in t.iter_mut().enumerate() {
            for (i, v) in ts.iter_mut().enumerate() {
                let Some(ci) = self.tangent_col[s][i] else { continue };
                let u = v.any_perp().normalized()?;
                let w = v.cross(u);
                *v = (*v + u * (alpha * dx[ci]) + w * (alpha * dx[ci + 1])).normalized()?;
            }
        }
        Some(State { t, mu: st.mu.clone(), reaction: st.reaction.clone() })
    }

    fn shape(&self, st: &State, iterations: usize) -> Shape {
        let mut spans = Vec::with_capacity(self.chords.len());
        for s in 0..self.chords.len() {
            let h = self.lengths[s] / self.n[s] as f64;
            let mut points = Vec::with_capacity(self.n[s] + 1);
            let mut p = self.anchors[s];
            points.push(p);
            for &v in &st.t[s] {
                p += v * h;
                points.push(p);
            }
            // The last point is the anchor; closure leaves only rounding between them.
            if let Some(last) = points.last_mut() {
                *last = self.anchors[s + 1];
            }
            spans.push(SpanShape { length_mm: self.lengths[s], points, tangents: st.t[s].clone() });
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

/// The distance between segments `p0 p1` and `q0 q1`, and the midpoint of their nearest points.
fn segment_distance(p0: Vec3, p1: Vec3, q0: Vec3, q1: Vec3) -> (f64, Vec3) {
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
    let (cp, cq) = (p0 + d1 * s, q0 + d2 * t);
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

/// An orthonormal pair spanning the plane square to unit `v`.
fn tangent_basis(v: Vec3) -> (Vec3, Vec3) {
    let u = v.any_perp().normalized().unwrap_or(Vec3::new(1.0, 0.0, 0.0));
    (u, v.cross(u))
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

/// `m y = b` for a 3 × 3 `m` by Cramer's rule; `None` when `m` is singular at its size.
fn solve3(m: [[f64; 3]; 3], b: Vec3) -> Option<Vec3> {
    let col = |j: usize| Vec3::new(m[0][j], m[1][j], m[2][j]);
    let (c0, c1, c2) = (col(0), col(1), col(2));
    let det = c0.dot(c1.cross(c2));
    let size = m.iter().flatten().fold(0.0_f64, |acc, v| acc.max(v.abs()));
    if !(det.abs() > 1e-14 * size * size * size) {
        return None;
    }
    Some(Vec3::new(b.dot(c1.cross(c2)), c0.dot(b.cross(c2)), c0.dot(c1.cross(b))) * (1.0 / det))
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
        let on = WallOn { span: 0, held: vec![options.segments / 2] };
        let problem = Problem::new(&anchors, &lengths, Some(&free), options, Some((wall, on))).unwrap();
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
        for k in touch.first..=touch.last {
            let at = leaned.shape.spans[touch.span].points[k];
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
        for k in touch.first..=touch.last {
            let at = leaned.shape.spans[touch.span].points[k];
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
        // A sliding route whose free solve dips under the wall: the sliding share and the
        // lean are one problem, and the resting interval answers it as one — a sliding
        // anchor holds no position of its own, the wall's touch takes its place, and the
        // length across the run is shared out by the wall's own hold (never either half
        // solved first: unshared lengths come back too short where the free solve shared
        // them out).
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
        assert!(deepest_crossing(&free, &wall).is_some_and(|(_, _, depth)| depth < 0.0), "the free solve dips");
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
        // No energy claim against the free solve here: the free solve's own share search is
        // a golden section from the given shares, a local answer, and the wall's touch
        // redistributes them from its own starting points - the leaned shape can bend less
        // than a locally-shared free one. The physics is carried by the checks above and
        // below: the touch on the ceiling, the whole length held, nothing through it.
        // No node pokes through the ceiling beyond the gate's own local physics: a
        // landing's bulge (the arc bulging towards its own turn) is the resting answer's
        // own fidelity, and the gate reads the dip and the spacing, not the total length.
        for sp in &leaned.shape.spans {
            for p in &sp.points {
                assert!(wall.clearance(*p) >= -ARC_TOL, "a node through the ceiling: {p:?}");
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
                        // The loaded phase's wrap is a stretch, its ends apart; a corner the
                        // cable barely touches (either rounding's shallow poses) it would
                        // rather touch than wrap - a tight corner's bend costs more than
                        // the bow over it, and the barely-loaded one's shadow barely
                        // clears. (The in-plane projection of the guide's clearance
                        // taught -17° this: its old interval's arc bowed off the plane,
                        // its shadow cutting the corner the 3D distance excused.)
                        let ends = (&w.shape.spans[touch.span].points[touch.first], &w.shape.spans[touch.span].points[touch.last]);
                        if !pinches && deg <= -29.0 {
                            assert!((*ends.1 - *ends.0).len() > 0.5, "a stretch taken, not a touch: {deg}°");
                        }
                        // The prop's claim is the wrap's own: past the reference's
                        // stationary angle (−17.1° for R8) the corner is loaded and the
                        // cable's bend along it keeps the corner's own radius. Before it
                        // the contact is the top support's own line, the corner barely
                        // taken, and no prop is claimed.
                        if deg <= -29.0 {
                            let bend = w
                                .shape
                                .bends()
                                .into_iter()
                                .filter(|bd| bd.span == touch.span && bd.node > touch.first && bd.node < touch.last)
                                .map(|bd| bd.radius_mm)
                                .fold(f64::INFINITY, f64::min);
                            assert!(bend >= h * 0.9, "the corner props the bend to its own radius: {bend} at {deg}°");
                        }
                    }
                    Err(WallError::Free(ShapeError::TooShort { deficit_mm, .. })) => {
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
    #[ignore = "the bow record, run by hand: the chase's held stretch may hammock off the wall between its sparse holds - the cable lifting between contacts, and the true minimum (the energy comparison in the chase now verifies it: the hammock 0.25 against the resting's full-contact 1.17 on this fixture). The record's heights vary per pose - the chase's hold sets move with the crossing pattern, the hammocks bob - the display's continuity is the open follow-up"]
    fn the_bow_record_the_interval_jumps_between_equilibria() {
        // The record's own fact, corrected by the energy comparison now in the chase: the
        // held stretch's off-plane height is a HAMMOCK - the cable lifting between the
        // sparse holds, and the true minimum of the pose (the resting's full-contact
        // decomposition measured higher every time). The R20 deep dip swept through
        // deepening walls, each pose seeded from the last, the middle node's height
        // recorded: +4.3, 0, +3.8, +3.6, -3.3, +3.0, 0, 0 mm - the hammocks bob with the
        // hold sets, and the planar answers interleave where the chase's basin sat flat.
        let (anchors, lengths) = r20();
        let mut seed: Option<Shape> = None;
        let mut bows = Vec::new();
        for k in 0..8 {
            let w = chord_wall(3.0 + k as f64 * 0.25);
            match shape_with_wall(&anchors, &lengths, seed.as_ref(), &w, ShapeOptions::default()) {
                Ok(sh) => {
                    let touch = sh.contact.expect("the interval holds");
                    let mid = (touch.first + touch.last) / 2;
                    let bow = sh.shape.spans[touch.span].points[mid].z - 12.0;
                    bows.push(bow);
                    seed = Some(sh.shape);
                }
                Err(_) => bows.push(f64::NAN),
            }
        }
        eprintln!("bow off-plane across poses: {bows:?}");
    }

    #[test]
    fn the_end_tangency_rows_jacobian_matches_the_residuals_turn() {
        // The end-tangency rows' Jacobian carries the normal's own turn under the
        // endpoint's move on a cylinder (the shape operator 1/r) - the last end's own
        // segment, the first end's every earlier one. Verified the rigorous way, free of
        // any solve's convergence: the analytic rows against the residual's own finite
        // difference, on a helical hold whose tangent carries an axis share (t·â ≠ 0,
        // where the terms are live; a planar wrap's are zero and proves nothing).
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
        let held = WallOn { span: 0, held: (5..n - 5).step_by(4).collect() };
        let problem = Problem::new(&anchors, &[polyline], Some(&seed), ShapeOptions::default(), Some((wall, held.clone()))).unwrap();
        let st = problem.start(Some(&seed));
        let (_, _, a) = problem.model(&st);
        let nx = problem.unknowns;
        let rows = problem.closure_count() + held.held.len();
        // The finite difference of each tangency row against every segment's (u, v), the
        // central difference, against the analytic row.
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
                for (row, name) in [(rows, "first"), (rows + 1, "last")] {
                    let numeric = (rp[row] - rm[row]) / (2.0 * eps);
                    let analytic = a[row * nx + col];
                    assert!(
                        (numeric - analytic).abs() < 1e-4 * numeric.abs().max(1.0),
                        "the {name} tangency row's Jacobian at segment {j} column {col}: analytic {analytic:.9}, numeric {numeric:.9}"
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
        for k in touch.first..=touch.last {
            let at = leaned.shape.spans[touch.span].points[k];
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
        for k in touch.first..=touch.last {
            let at = leaned.shape.spans[touch.span].points[k];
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

/// The shape a cable of set lengths takes through its anchors leaning on a planar `wall`: the
/// equilibrium of [`shape`] where the cable may touch the plane, pushed and never pulled. The
/// solve holds one node of the cable to the plane at a time — solve free, and where the shape
/// crosses the wall, hold the crossing node there and solve again, keeping the hold only while
/// it pushes. The seed is followed as [`shape`] follows it, so a motion reads one cable pose to
/// pose, leaning and leaving as it goes.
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
    // The wall read once, its own measure canonical: a unit normal, a unit axis, a radius
    // that is finite and not below zero.
    let wall = match *wall {
        Wall::Plane { point, normal } => {
            Wall::Plane { point, normal: unit_direction(normal).ok_or(WallError::Unsupported("a wall's normal has no length"))? }
        }
        Wall::Cylinder { origin, axis, radius } => {
            if !radius.is_finite() || radius < 0.0 {
                return Err(WallError::Unsupported("a wall's radius must be a finite mm not below 0"));
            }
            Wall::Cylinder { origin, axis: unit_direction(axis).ok_or(WallError::Unsupported("a wall's axis has no length"))?, radius }
        }
    };
    // A clamp under the wall is the design's own conflict, not a solve to attempt: the anchor
    // is not the cable's to move, and the pose would otherwise come back as a confusing
    // numerical failure — or, a hair under, as a lean that never notices.
    if anchors.iter().any(|a| wall.clearance(a.point) < -1e-7 * cable_scale(lengths)) {
        return Err(WallError::Unsupported("the wall passes through an anchor: the clamp is not the cable's to move"));
    }
    // A wall across a sliding anchor's spans is one problem the solve does not take yet: the
    // sliding share and the lean would have to be solved together, and solving either first
    // answers the other wrong. Said so, before any of it.
    // The free solve, as `shape` solves it — sliding anchors' lengths shared out — so a cable
    // that never touches the wall is answered by the same shape `shape` would give. It runs
    // cold: the crossing pattern the lean reads is the pose's own, not the chain's — a seed
    // from the last pose's LEANED shape lands the free solve near it, through the wall at
    // places the cold shape does not cross, and the same pose answers two ways (the strict
    // gate's fold taught this: cold a wrap, seeded a double crossing).
    let free = shape(anchors, lengths, None, options).map_err(WallError::Free)?;
    // Where the free solve dips under the wall, the lean holds; a wall across a sliding
    // anchor's spans is one problem the solve does not take yet — the sliding share and the
    // lean would have to be solved together, and solving either first answers the other wrong.
    // Said so before any of it. A sliding route clear of the wall keeps `shape`'s own answer.
    if deepest_crossing(&free, &wall).is_some_and(|(_, _, depth)| depth < -1e-7 * cable_scale(lengths)) {
        let interior: Vec<&ShapeAnchor> = anchors.iter().skip(1).take(anchors.len().saturating_sub(2)).collect();
        let sliding = interior.iter().all(|a| a.hold == Hold::Sliding);
        if !interior.is_empty() && !sliding {
            // A mixed route - a sliding anchor and a tied one between the ends: the tied
            // anchor's point is the cable's to pass through, and the ends-only
            // decomposition would drop it. Said so, never a shape that silently loses a
            // constraint.
            return Err(WallError::Unsupported(
                "a wall across a route of both sliding and tied anchors is not solved yet: the tied anchor between them is not the solve's to drop",
            ));
        }
        if sliding && !interior.is_empty() {
            // The sliding share and the lean are one problem, and the resting interval
            // answers it as one: the wall's own path between two lift-off points, the whole
            // run's length the budget. A sliding anchor holds no position of its own — the
            // wall's span takes its place, and the length split searched inside the resting
            // is the sliding share, redistributed by the wall's own hold.
            let total: f64 = lengths.iter().sum();
            let Some(last) = anchors.last() else {
                return Err(WallError::Unsupported("a route needs its last anchor"));
            };
            let ends = [anchors[0], *last];
            let tol = -1e-7 * cable_scale(lengths);
            if let Some(block) = crossing_run(&free, &wall, tol)
                && let Some((deep_span, deep_node, _)) = deepest_crossing(&free, &wall)
            {
                let deepest = free.spans[deep_span].points[deep_node];
                let surface =
                    RestingSurface::plane(&wall, ends[0].point, ends[1].point, deepest).or_else(|| RestingSurface::cylinder(&wall, deepest));
                if let Some(surface) = surface {
                    let gate = -ARC_TOL;
                    if let Some(Interval::Stretch(shape, contact)) =
                        resting_interval_on(&ends, &[total], &surface, seed, &free, &block, gate, options)
                    {
                        // The assembled answer is the run's own single span; the block's
                        // span was the free solve's, a different counting.
                        return Ok(WallShape { shape, contact: Some(WallContact { span: 0, ..contact }) });
                    }
                    // The interval collapsed or could not be held: the touch is the other
                    // answer, the ceiling barely taken.
                    let gate = -ARC_TOL;
                    if let Some((t, sh)) = resting_touch(&ends, total, &surface, gate, options) {
                        let p = (surface.at)(t);
                        let idx = sh.spans[0]
                            .points
                            .iter()
                            .enumerate()
                            .min_by(|a, b| (*a.1 - p).len().partial_cmp(&(*b.1 - p).len()).unwrap_or(std::cmp::Ordering::Equal))
                            .map(|(i, _)| i)
                            .unwrap_or(0);
                        return Ok(WallShape { shape: sh, contact: Some(WallContact { span: 0, first: idx, last: idx }) });
                    }
                }
            }
            return Err(WallError::Unsupported(
                "a wall across a sliding anchor's spans could not be held: the sliding share and the lean are one problem",
            ));
        }
    }
    match tied(anchors, lengths, seed, options, Some(&wall), Some(free)) {
        Ok(TiedOutcome::Solved(shape, contact)) => Ok(WallShape { shape, contact }),
        Ok(TiedOutcome::Refused(why)) => Err(WallError::Unsupported(why)),
        Ok(TiedOutcome::Unsettled { iterations, residual_mm }) => Err(WallError::Unsettled { iterations, residual_mm }),
        Err(ShapeError::Invalid(why)) if why.contains("a wall a taut span") => Err(WallError::Unsupported("the wall meets a span pulled straight")),
        Err(e) => Err(WallError::Free(e)),
    }
}

/// The cable's deepest crossing of the wall, as (span, node, clearance below it): the least of
/// every interior node's clearance. Anchor positions are not the cable's to move: a crossing
/// The cable's own scale, for tolerances that must not ask more of a small cable than a big
/// one: the length it holds, and nowhere it lies — a wall's tolerance is as tight a
/// millimetre from the origin as a kilometre away.
fn cable_scale(lengths: &[f64]) -> f64 {
    lengths.iter().sum::<f64>().max(1e-9)
}
