//! The plan of a round that swallows a flat strip whole, the strip's own short edge among the
//! rounds asked: the strip is taken out of the body first, so its short edge has not to run out
//! inside the corner.
//!
//! Not upstream (solidcore's; tangency-labs/solidcraft#40562). A round along an edge between a
//! wall and a flat face rolls past the face's far edge onto the face beyond where that edge is
//! smooth and the face is narrower than the round reaches
//! ([`super::fillet_tangent_rollover`]). Alone it builds. Where the edge at an end of that
//! strip is rounded too (the foot of a pocket's back wall, the strip a flat piece of its floor
//! between the end wall and a round beside it), nothing of that short edge is left between the
//! corner and the smooth edge: the corner's trace asks the short edge for a round there is no
//! room for, and the whole blend is refused, at the radius that just reaches the smooth edge as
//! at every larger one.
//!
//! The strip does not matter to the result. A constant round fills (or, on a convex edge,
//! takes off) what no ball of its radius reaches, and that only grows where the ball is given
//! less room. With the strip's surface replaced by the face beyond, carried on to the wall,
//! ```text
//!   the wall |                    the wall |
//!            |        .                    |        .
//!            |_____.-'                     '-.___.-'
//!             strip  the face beyond        carried on
//! ```
//! the wedge between the two is behind the ball that touches the wall and the face beyond, so
//! it is wholly inside the round's fill: the body with the wedge joined on and the body without
//! it have one and the same rounded body. On the first, the short edge and its neighbour across
//! the smooth edge are one arc, and the corner is an ordinary corner of three rounds.
//!
//! [`plan`] decides whether that holds and lays out the wedge's tool. It applies to rounds of
//! one radius (uneven ones meet in a patch whose search can take minutes), to a picked
//! straight edge between two planes, one of them a strip of four edges (that edge, a parallel
//! smooth one and two ends, each vertex of three edges) that the round swallows whole, a
//! circular cylinder along the edge beyond the smooth edge, and a picked edge at one end of the
//! strip at least, its neighbour across the smooth edge picked too. The faces at
//! the strip's ends are planes. Whether the cylinder curves toward the ball or away from it, and
//! whether the edges are concave or convex, only decides if the wedge is joined on or cut off.
//! Anything else gets no plan.

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_executive::session::fit_size::{support_of, Support};
use crate::blend::fillet_tangent_rollover::{prismatic_profile, Profile};
use crate::blend::wall_carried_down::{marks_of, Prism, Stroke};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3};
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// How far past the wedge its tool reaches, as a share of the strip's width.
const MARGIN: f64 = 0.25;

/// The farthest round its circle the face beyond is carried on, in radians: less than a quarter
/// turn, where it would run along the wall.
const TURN: f64 = 1.5;

/// How far a direction may lean off what the plan asks of it, in the sine of the angle.
const LEAN: f64 = 1e-9;

/// The least cosine of the angle between the edge and the normal of a plane at the strip's end.
const END: f64 = 0.5;

/// The distance under which two points of the plan are one, as a share of the strip's width,
/// where the body's tolerance is not finer.
const CLOSE: f64 = 1e-4;

/// How far the changed body's volume may be off the planned one, as a share of the wedge's.
const WEDGE_OFF: f64 = 1e-5;

/// The largest share of the wedge's volume the two measures may be unsure of together: past it a
/// body the wedge changed is not told from one it left as it was.
const UNSURE: f64 = 0.1;

/// How a strip under a round is taken out of the body (see the module's note).
#[derive(Debug, Clone, PartialEq)]
pub struct StripUnderRound {
    /// The tool that holds the wedge between the strip and the face beyond carried on.
    pub tool: Prism,
    /// Whether the tool is joined on (else cut off).
    pub joined: bool,
    /// The ends of the smooth edge at the strip's far side, which leaves the body, and of the
    /// line across the face beyond that the tool starts at, which may be left a split of it.
    pub splits: [[Point3; 2]; 2],
    /// The picked edge that swallows the strip, by its place in the picks.
    pub round: usize,
    /// The ends of the edge that stands for it once the strip is out.
    pub edge: [Point3; 2],
    /// The picked edges at the strip's ends, by their places in the picks: their neighbours
    /// across the smooth edge stand for them.
    pub ends: Vec<usize>,
    /// The distance under which two points of the plan are one.
    pub tol: f64,
    /// The wedge's volume, below zero where it is cut off.
    wedge: f64,
}

impl StripUnderRound {
    /// Whether one of [`Self::splits`] ends at `p`.
    #[must_use]
    pub fn ends_a_split(&self, p: Point3) -> bool {
        self.splits
            .iter()
            .flatten()
            .any(|&end| (end - p).length() <= self.tol)
    }

    /// Whether `after` is the volume of a body of volume `before` with the wedge joined on or
    /// cut off, both measured to `accuracy`, a share of the volume. Never where the body is so
    /// large beside the wedge that the measures could not tell it from no change at all.
    #[must_use]
    pub fn changes(&self, before: f64, after: f64, accuracy: f64) -> bool {
        let unsure = accuracy * (before.abs() + after.abs());
        let off = (after - before - self.wedge).abs();
        unsure <= UNSURE * self.wedge.abs() && off <= WEDGE_OFF * self.wedge.abs() + unsure
    }
}

/// Whether [`plan`] may have a plan for `picks`, read from the topology alone without changing
/// `b`: one of them lies beside a strip of four edges, and one of the strip's ends is picked too.
/// A caller asks this before it copies the body.
///
/// # Errors
/// The kernel's errors from the topology walks; a cancellation.
pub fn may_apply(k: &Kernel, b: &Brep, picks: &[EdgeId]) -> Result<bool> {
    for (i, &e) in picks.iter().enumerate() {
        k.check_cancelled("strip_under_round")?;
        for face in edge::faces(b, e, None)? {
            if strip_beside(b, picks, i, face)?.is_some() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The plan for the first of `picks`, rounded at the radius `size`, that swallows a strip as the
/// module's note asks; `None` where there is none.
///
/// # Errors
/// The kernel's errors from the topology walks and the evaluations; a cancellation.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    picks: &[EdgeId],
    size: f64,
) -> Result<Option<StripUnderRound>> {
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    for (i, &e) in picks.iter().enumerate() {
        k.check_cancelled("strip_under_round")?;
        let Some(sides) = sides_of(k, b, e)? else {
            continue;
        };
        let [one, other] = sides;
        for (strip, wall) in [(one, other), (other, one)] {
            if let Some(made) = strip_plan(k, b, (picks, size), i, strip, wall)? {
                return Ok(Some(made));
            }
        }
    }
    Ok(None)
}

/// The two faces of `e`, each with its unit normal out of the material at the middle of the
/// edge; `None` for an edge not between two faces.
fn sides_of(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<Option<[(FaceId, Vec3); 2]>> {
    let faces = edge::faces(b, e, None)?;
    let &[one, other] = faces.as_slice() else {
        return Ok(None);
    };
    let (Some(u0), Some(u1)) = (
        edge::edgeuse_of_face(b, e, Some(one))?,
        edge::edgeuse_of_face(b, e, Some(other))?,
    ) else {
        return Ok(None);
    };
    let t = b.edge(e)?.interval.evaluate(0.5);
    Ok(Some([outward(k, b, u0, t)?, outward(k, b, u1, t)?]))
}

/// Whether edge `e` of `b` is a straight line.
fn straight(k: &Kernel, b: &Brep, e: EdgeId) -> Result<bool> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(false);
    };
    Ok(curve.is_line(k, 3, b.tolerance())?.is_some())
}

/// The edges of a strip of four edges beside the picked one: at each end of the picked edge,
/// the strip's edge there and its far vertex, and the edge between those.
struct Strip {
    ends: [(EdgeId, VertexId); 2],
    seam: EdgeId,
}

/// The strip `face` beside `e` whose ends are `at`; `None` where it is not one of four edges
/// whose vertices have three edges each.
fn strip_of(b: &Brep, face: FaceId, e: EdgeId, at: [VertexId; 2]) -> Result<Option<Strip>> {
    let edges = face_p4::edges(b, face, None, false, None)?;
    if edges.len() != 4 || !edges.contains(&e) {
        return Ok(None);
    }
    let end = |v: VertexId| -> Result<Option<(EdgeId, VertexId)>> {
        for &g in edges.iter().filter(|&&g| g != e) {
            match edge::start_end_vertices(b, g)? {
                (Some(s), Some(t)) if s == v && !at.contains(&t) => return Ok(Some((g, t))),
                (Some(s), Some(t)) if t == v && !at.contains(&s) => return Ok(Some((g, s))),
                _ => {}
            }
        }
        Ok(None)
    };
    let [v0, v1] = at;
    let (Some(e0), Some(e1)) = (end(v0)?, end(v1)?) else {
        return Ok(None);
    };
    let Some(&seam) = edges.iter().find(|&&g| g != e && g != e0.0 && g != e1.0) else {
        return Ok(None);
    };
    let joins = match edge::start_end_vertices(b, seam)? {
        (Some(s), Some(t)) => s != t && [e0.1, e1.1].contains(&s) && [e0.1, e1.1].contains(&t),
        _ => false,
    };
    for v in [v0, v1, e0.1, e1.1] {
        if vertex::edges(b, v, None)?.len() != 3 {
            return Ok(None);
        }
    }
    Ok(joins.then_some(Strip {
        ends: [e0, e1],
        seam,
    }))
}

/// The strip `face` beside pick `index`, and the picks at its ends by their places; `None` where
/// it is no strip, its far edge or none of its ends is picked, or a picked end does not go on
/// across the far edge in a picked edge.
fn strip_beside(
    b: &Brep,
    picks: &[EdgeId],
    index: usize,
    face: FaceId,
) -> Result<Option<(Strip, Vec<usize>)>> {
    let Some(&e) = picks.get(index) else {
        return Ok(None);
    };
    let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    let Some(strip) = strip_of(b, face, e, [v0, v1])? else {
        return Ok(None);
    };
    let place_of = |e: EdgeId| picks.iter().position(|&p| p == e);
    let mut ends = Vec::new();
    for (g, v) in strip.ends {
        let next = vertex::edges(b, v, None)?
            .into_iter()
            .find(|&n| n != g && n != strip.seam);
        match (place_of(g), next.and_then(place_of)) {
            (None, None) => {}
            (Some(i), Some(_)) => ends.push(i),
            _ => return Ok(None),
        }
    }
    let applies = !ends.is_empty() && place_of(strip.seam).is_none();
    Ok(applies.then_some((strip, ends)))
}

/// The section across the picked edge: `u` along the strip away from the wall, `up` square to
/// it on the ball's side, the edge at the origin.
struct Section {
    /// The strip's width.
    width: f64,
    /// The radius of the face beyond.
    radius: f64,
    /// `1` where that face curves up, toward the ball, `-1` where it curves down.
    curl: f64,
    /// How far along the wall's trace, on the ball's side, the face carried on meets it (below
    /// zero: behind the edge).
    meets: f64,
    /// The wall's trace, a unit vector on the ball's side.
    wall: (f64, f64),
    /// The angle the face is carried on through.
    turn: f64,
}

impl Section {
    /// The section where the face beyond of centre `c` and radius `radius`, touching the strip
    /// at `width`, is carried on to the wall; `None` where it does not touch there within `tol`
    /// or does not come to the wall within [`TURN`].
    fn of(width: f64, wall: (f64, f64), c: (f64, f64), radius: f64, tol: f64) -> Option<Self> {
        let curl = c.1.signum();
        if (c.0 - width).abs() > tol || (c.1.abs() - radius).abs() > tol {
            return None;
        }
        // the trace `s wall` on the circle: s^2 - 2 s h + width^2 = 0, the root nearer the edge
        let h = width * wall.0 + curl * radius * wall.1;
        let disc = h * h - width * width;
        // the wall's trace is met on the ball's side by a face that curves up, behind the edge
        // by one that curves down
        if !(disc > 0.0 && h * curl > 0.0) {
            return None;
        }
        let meets = width * width / (h + curl * disc.sqrt());
        let q = (meets * wall.0, meets * wall.1);
        let turn = det::atan2(width - q.0, radius - curl * q.1);
        (turn > 0.0 && turn < TURN).then_some(Self {
            width,
            radius,
            curl,
            meets,
            wall,
            turn,
        })
    }

    /// The point `angle` round the face beyond from the strip's far edge toward the wall.
    fn on(&self, angle: f64) -> (f64, f64) {
        let (s, c) = det::sin_cos(angle);
        (
            self.width - self.radius * s,
            self.curl * self.radius * (1.0 - c),
        )
    }

    /// Where the face carried on meets the wall.
    fn corner(&self) -> (f64, f64) {
        (self.meets * self.wall.0, self.meets * self.wall.1)
    }

    /// The wedge's area and centroid: the triangle of the edge, the strip's far edge and
    /// [`Self::corner`], less the segment of the circle between those two.
    fn wedge(&self) -> (f64, (f64, f64)) {
        let q = self.corner();
        let triangle = 0.5 * self.width * q.1.abs();
        let middle = ((self.width + q.0) / 3.0, q.1 / 3.0);
        let bulge = self.turn - det::sin(self.turn);
        let segment = 0.5 * self.radius * self.radius * bulge;
        let (s, c) = det::sin_cos(0.5 * self.turn);
        // the segment's centroid, from the circle's centre
        let out = 4.0 * self.radius * s * s * s / (3.0 * bulge);
        let of_segment = (self.width - out * s, self.curl * (self.radius - out * c));
        let area = triangle - segment;
        let mean = |t: f64, g: f64| (t * triangle - g * segment) / area;
        (
            area,
            (mean(middle.0, of_segment.0), mean(middle.1, of_segment.1)),
        )
    }
}

/// The section's frame in space.
#[derive(Clone, Copy)]
struct Frame {
    m: Point3,
    d: Vec3,
    u: Vec3,
    up: Vec3,
}

impl Frame {
    fn at(&self, p: (f64, f64)) -> Point3 {
        self.m + self.u * p.0 + self.up * p.1
    }
}

/// A plane at an end of the strip: a point of it, its normal, and whether the tool stops flush
/// with it (else it runs on past it).
struct End {
    point: Point3,
    normal: Vec3,
    flush: bool,
}

impl End {
    /// How far along `d` from `p` the plane is.
    fn along(&self, d: Vec3, p: Point3) -> f64 {
        (self.point - p).dot(self.normal) / d.dot(self.normal)
    }
}

/// The plan for pick `index` where it swallows the strip `strip` beside the wall `wall` (each a
/// face with its normal out of the material); `None` where the module's note does not hold.
fn strip_plan(
    k: &Kernel,
    b: &mut Brep,
    (picks, size): (&[EdgeId], f64),
    index: usize,
    (face, out): (FaceId, Vec3),
    (wall, wall_out): (FaceId, Vec3),
) -> Result<Option<StripUnderRound>> {
    let Some(&e) = picks.get(index) else {
        return Ok(None);
    };
    let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    let Some((strip, ends)) = strip_beside(b, picks, index, face)? else {
        return Ok(None);
    };
    let (Some(Support::Plane(..)), Some(Support::Plane(..))) =
        (support_of(b, face)?, support_of(b, wall)?)
    else {
        return Ok(None);
    };
    if !straight(k, b, e)? || !straight(k, b, strip.seam)? {
        return Ok(None);
    }
    let (p0, p1) = (vertex::point(b, v0)?, vertex::point(b, v1)?);
    let Ok(d) = (p1 - p0).unitize() else {
        return Ok(None);
    };
    let m = p0 + (p1 - p0) * 0.5;
    let [(_, s0), (_, s1)] = strip.ends;
    let seam = [vertex::point(b, s0)?, vertex::point(b, s1)?];
    let [q0, _] = seam;
    // the section's frame, the ball's side up: out of the material from a concave edge, into it
    // from a convex one
    let across = q0 - p0;
    let across = across - d * across.dot(d);
    let width = across.length();
    let Ok(u) = across.unitize() else {
        return Ok(None);
    };
    let zone = b.tolerance();
    if width.is_nan() || width <= 10.0 * zone {
        return Ok(None);
    }
    let tol = (10.0 * zone).min(CLOSE * width);
    let concave = wall_out.dot(u) > 0.0;
    let side = if concave { 1.0 } else { -1.0 };
    let frame = Frame {
        m,
        d,
        u,
        up: out * side,
    };
    // the wall's trace on the ball's side
    let Ok(t) = d.cross(wall_out).unitize() else {
        return Ok(None);
    };
    let t = if t.dot(frame.up) < 0.0 { -t } else { t };
    let trace = (t.dot(u), t.dot(frame.up));
    if trace.1 <= END {
        return Ok(None);
    }
    // the ball touches the strip's plane at the far edge or past it, to the body's own tolerance
    // and no more: a round a little smaller leaves some of the strip, and is built as it is
    if size * (1.0 + trace.0) < (width - zone) * trace.1 {
        return Ok(None);
    }
    // the face beyond, a cylinder along the edge smooth to the strip
    let Some([a, z]) = sides_of(k, b, strip.seam)? else {
        return Ok(None);
    };
    let (beyond, beyond_out) = if a.0 == face { z } else { a };
    if beyond == face || beyond == wall || beyond_out.dot(out) <= END {
        return Ok(None);
    }
    let at = frame.at((width, 0.0));
    let axes = [d, frame.u, frame.up];
    let Some(Profile::Circle { c, radius, .. }) =
        prismatic_profile(k, b, beyond, at, m, axes, zone)?
    else {
        return Ok(None);
    };
    let Some(section) = Section::of(width, trace, c, radius, tol) else {
        return Ok(None);
    };
    let joins = section.curl > 0.0;
    // the planes at the strip's ends. Where the ball rolls along one too, a wedge joined on runs
    // into it and one cut off stops at it; at any other it is the other way round
    let mut planes = Vec::new();
    for ((g, _), inward) in strip.ends.into_iter().zip([d, -d]) {
        let Some([a, z]) = sides_of(k, b, g)? else {
            return Ok(None);
        };
        let (end, end_out) = if a.0 == face { z } else { a };
        let Some(Support::Plane(point, normal)) = support_of(b, end)? else {
            return Ok(None);
        };
        let Ok(normal) = normal.unitize() else {
            return Ok(None);
        };
        if normal.dot(d).abs() < END {
            return Ok(None);
        }
        let rolls = end_out.dot(inward) * side > 0.0;
        // a picked end is of the round's own kind, concave or convex
        if !rolls && picks.contains(&g) {
            return Ok(None);
        }
        let flush = rolls != joins;
        if flush && normal.cross(d).length() > LEAN {
            return Ok(None);
        }
        planes.push(End {
            point,
            normal,
            flush,
        });
    }
    let [low, high] = planes.as_slice() else {
        return Ok(None);
    };
    let margin = MARGIN * width;
    let Some((tool, starts)) = tool(k, b, &section, &frame, beyond, [low, high], margin)? else {
        return Ok(None);
    };
    let (area, middle) = section.wedge();
    let middle = frame.at(middle);
    let volume = area * (high.along(d, middle) - low.along(d, middle));
    if !(area > 0.0 && volume > 0.0 && volume.is_finite()) {
        return Ok(None);
    }
    let across = |p: Point3| [low, high].map(|end| p + d * end.along(d, p));
    let corner = frame.at(section.corner());
    let joined = joins == concave;
    Ok(Some(StripUnderRound {
        tool,
        joined,
        splits: [seam, across(starts)],
        round: index,
        edge: across(corner),
        ends,
        tol,
        wedge: if joined { volume } else { -volume },
    }))
}

/// The tool that holds the wedge of `section`, `margin` past it wherever it runs into the
/// material it joins or the space it clears, so that no face of it touches the body along an
/// edge: along the face `beyond` past the strip's far edge, and behind the wall and the strip
/// (a wedge joined on) or in front of them, flush with the wall (one cut off). With it, a point
/// of the line it starts at on the face `beyond`.
fn tool(
    k: &Kernel,
    b: &Brep,
    section: &Section,
    frame: &Frame,
    beyond: FaceId,
    ends: [&End; 2],
    margin: f64,
) -> Result<Option<(Prism, Point3)>> {
    let Frame { m, d, u, up } = *frame;
    let Section {
        width,
        radius,
        curl,
        ..
    } = *section;
    // back along the face beyond, no more than halfway to its nearest vertex past the strip
    let mut back = (margin / radius).min(TURN);
    for e in face_p4::edges(b, beyond, None, false, None)? {
        for p in marks_of(k, b, e)?.into_iter().flatten() {
            let (x, y) = ((p - m).dot(u), (p - m).dot(up));
            let round = det::atan2(x - width, radius - curl * y);
            if round * radius > margin * 1e-3 {
                back = back.min(0.5 * round);
            }
        }
    }
    let joins = curl > 0.0;
    let last = if joins {
        section.turn + (margin / radius).min(0.5 * (TURN - section.turn))
    } else {
        section.turn
    };
    let (first, end) = (section.on(-back), section.on(last));
    let wall = section.wall;
    // the two corners beside the wall and beside the face beyond
    let (behind, beside) = if joins {
        (
            (-margin * (1.0 + wall.0), -margin * wall.1),
            (first.0, -margin),
        )
    } else {
        (
            (margin * wall.0, margin * wall.1),
            (first.0, margin * wall.1),
        )
    };
    let (s, c) = det::sin_cos(-back);
    let reference = u * -s - up * (curl * c);
    let axis = up.cross(u) * curl;
    // how far along the edge the profile runs, its arc inside its two tangents
    let half = 0.5 * (last + back);
    let reach = radius / det::cos(half);
    let (s, c) = det::sin_cos(half - back);
    let tangents = (width - reach * s, curl * (radius - reach * c));
    let [low, high] = ends
        .map(|plane| [first, end, behind, beside, tangents].map(|p| plane.along(d, frame.at(p))));
    let [low_end, high_end] = ends;
    let from =
        low.into_iter().fold(f64::INFINITY, f64::min) - if low_end.flush { 0.0 } else { margin };
    let to = high.into_iter().fold(f64::NEG_INFINITY, f64::max)
        + if high_end.flush { 0.0 } else { margin };
    let distance = to - from;
    if !(distance > 0.0 && distance.is_finite()) {
        return Ok(None);
    }
    let place = |p: (f64, f64)| frame.at(p) + d * from;
    let line = |a: (f64, f64), z: (f64, f64)| Stroke::Line {
        start: place(a),
        end: place(z),
    };
    let prism = Prism {
        profile: vec![
            Stroke::Arc {
                centre: place((width, curl * radius)),
                axis,
                reference,
                radius,
                angle: back + last,
            },
            line(end, behind),
            line(behind, beside),
            line(beside, first),
        ],
        direction: d,
        distance,
    };
    Ok(Some((prism, frame.at(first))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wedge_of(wedge: f64) -> StripUnderRound {
        let o = Point3::new(0.0, 0.0, 0.0);
        StripUnderRound {
            tool: Prism {
                profile: Vec::new(),
                direction: Vec3::new(0.0, 0.0, 1.0),
                distance: 1.0,
            },
            joined: wedge > 0.0,
            splits: [[o; 2]; 2],
            round: 0,
            edge: [o; 2],
            ends: Vec::new(),
            tol: 1e-6,
            wedge,
        }
    }

    /// Only the wedge's own volume, joined on or cut off, is the change, and no change at all
    /// never is, however large the body: one too large to tell the two apart changes nothing.
    #[test]
    fn a_body_the_wedge_left_as_it_was_is_never_taken_for_changed() {
        for wedge in [0.05, -0.05] {
            let plan = wedge_of(wedge);
            for before in [10.0, 1e3, 1e6, 1e8, 1e9, 1e10, 1e12] {
                assert!(!plan.changes(before, before, 1e-11), "{wedge} of {before}");
                assert!(!plan.changes(before, before - wedge, 1e-11));
                assert_eq!(
                    plan.changes(before, before + wedge, 1e-11),
                    before < 5e8 * 0.5,
                    "{wedge} of {before}"
                );
            }
            assert!(!plan.changes(f64::NAN, 1.0, 1e-11));
            assert!(!plan.changes(1.0, f64::INFINITY, 1e-11));
        }
    }
}
