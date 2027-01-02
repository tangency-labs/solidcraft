//! The plan of a blend that takes off a narrow flat side whole, where drawn lines cut that side in
//! pieces: the lines come out of the body first.
//!
//! Not upstream (solidcore's; tangency-labs/solidcraft#46755). A line along the side of a step makes
//! two faces of one flat side. A blend of the step's top edge that is wider than the side takes off
//! all of it, the lines too, so they do not matter to the result. They do matter to the way there:
//! a blend wider than the side is planned from the side's far edge (the step's foot,
//! [`super::run_out::plan_past_narrow_side`]), and on the piece beside the edge the far edge is the
//! line. With the lines taken out the side is one face, and the blend is the one of the same part
//! without them.
//!
//! [`plan`] finds those lines. A line is an edge between two pieces of one flat face
//! ([`super::band_room::flat_pieces`]). It applies to a picked convex straight edge between two flat
//! faces, one of them narrower than the blend's band: all its pieces lie nearer the edge than the
//! blend's contact line would, and between the planes square to the ends of the edge
//! and of the picked pieces it runs on into. On such an edge's
//! other face the lines that lie in the band whole come out with them. A line that the blend leaves a
//! part of stays. Whether an edge lies in the band is read from its control points, whose hull holds
//! it.

use std::collections::BTreeSet;

use crate::blend::band_room::{flat_pieces, plane_normal};
use crate::blend::chamfer_side::outward;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::run_out::RunOutKind;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The angle, in radians, under which two faces meet smoothly in a line.
const SMOOTH: f64 = 1e-3;

/// The lines a blend takes off whole with a narrow side ([`plan`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwallowedLines {
    /// The lines.
    pub lines: Vec<EdgeId>,
    /// Their ends, where the edges they end on are one edge once the lines are out.
    pub ends: Vec<VertexId>,
    /// The picks, by place, that are one edge once the lines are out, two by two.
    pub joined: Vec<[usize; 2]>,
}

/// The band of a blend on one side of its edge: the edge's start, its direction, the stretch along it
/// that is blended ([`blended_span`]), the direction into the side square to it, and how far in the
/// blend's contact line lies.
struct Band {
    start: Point3,
    along: Vec3,
    span: [f64; 2],
    into: Vec3,
    reach: f64,
    tol: f64,
}

impl Band {
    /// Whether edge `e` lies in the band whole, its contact line left out.
    fn holds(&self, k: &Kernel, b: &Brep, e: EdgeId) -> Result<bool> {
        let Some(curve) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
            return Ok(false);
        };
        let Ok(curve) = crate::blend::fillet_corner::p1::nurbs_curve(&curve) else {
            return Ok(false);
        };
        let canonical = curve.canonical()?;
        let [from, to] = self.span;
        Ok(!canonical.control_points.is_empty()
            && canonical.control_points.iter().all(|p| {
                let at = Point3::new(p.x, p.y, p.z) - self.start;
                let (s, t) = (at.dot(self.along), at.dot(self.into));
                s >= from - self.tol && s <= to + self.tol && t < self.reach - self.tol
            }))
    }
}

/// The edges of the faces `pieces`: the lines between two of them, and their outline, an open body's
/// free edges included.
fn lines_and_outline(b: &Brep, pieces: &[FaceId]) -> Result<[Vec<EdgeId>; 2]> {
    let (mut lines, mut outline) = (Vec::new(), Vec::new());
    for &f in pieces {
        for e in face_p4::edges(b, f, None, false, None)? {
            let between = match edge::faces(b, e, None)?.as_slice() {
                [one, other] => pieces.contains(one) && pieces.contains(other),
                _ => false,
            };
            let list = if between { &mut lines } else { &mut outline };
            if !list.contains(&e) {
                list.push(e);
            }
        }
    }
    Ok([lines, outline])
}

/// Whether [`plan`] may have a plan for `picks`, read without changing `b`: a flat face beside one of
/// them meets another flat face along the same plane. A caller asks this before it copies the body.
///
/// # Errors
/// The kernel's errors from the topology walks; a cancellation.
pub fn may_apply(k: &Kernel, b: &Brep, picks: &[EdgeId]) -> Result<bool> {
    for &pick in picks {
        k.check_cancelled("blend::swallowed_lines")?;
        for f in edge::faces(b, pick, None)? {
            let Some(normal) = plane_normal(k, b, f)? else {
                continue;
            };
            for e in face_p4::edges(b, f, None, false, None)? {
                for g in edge::faces(b, e, None)? {
                    if g != f
                        && plane_normal(k, b, g)?.is_some_and(|n| n.cross(normal).length() < SMOOTH)
                    {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

/// The lines that the blends of `picks`, sized `each`, take off whole with a flat side narrower than
/// their bands (the module's note); `None` where there are none. Also `None` where a line ends
/// between a picked and an unpicked piece of one edge, or between pieces picked at two sizes: those
/// are not one pick once the line is out. `keeps_far_edge` where a round wider than the side keeps
/// the side's far edge, and so reaches less far on the other face.
///
/// # Errors
/// The kernel's errors from the topology walks and the evaluations; a cancellation.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    picks: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
    keeps_far_edge: bool,
) -> Result<Option<SwallowedLines>> {
    let mut lines: BTreeSet<EdgeId> = BTreeSet::new();
    for (&e, &size) in picks.iter().zip(each) {
        k.check_cancelled("blend::swallowed_lines")?;
        let same: Vec<EdgeId> = picks
            .iter()
            .zip(each)
            .filter(|&(_, &other)| other == size)
            .map(|(&other, _)| other)
            .collect();
        lines.extend(beside(k, b, e, &same, (kind, size, keeps_far_edge))?);
    }
    if lines.is_empty() || picks.iter().any(|e| lines.contains(e)) {
        return Ok(None);
    }
    let mut ends: BTreeSet<VertexId> = BTreeSet::new();
    for &e in &lines {
        let (start, end) = edge::start_end_vertices(b, e)?;
        ends.extend(start.into_iter().chain(end));
    }
    let mut joined = Vec::new();
    for &v in &ends {
        let left: Vec<EdgeId> = vertex::edges(b, v, None)?
            .into_iter()
            .filter(|e| !lines.contains(e))
            .collect();
        // two edges left there are one edge without the lines; where more meet, the vertex stays
        let &[one, other] = left.as_slice() else {
            continue;
        };
        let place = |e: EdgeId| picks.iter().position(|&p| p == e);
        match [place(one), place(other)] {
            [None, None] => {}
            [Some(i), Some(j)] if each.get(i) == each.get(j) => joined.push([i, j]),
            _ => return Ok(None),
        }
    }
    Ok(Some(SwallowedLines {
        lines: lines.into_iter().collect(),
        ends: ends.into_iter().collect(),
        joined,
    }))
}

/// The stretch of the line through `start` along `along` that the straight edges `picks` cover without
/// a gap, from the edge of length `length` that starts there: a line across an edge cuts it in
/// pieces, and the blend runs on over all of them that are picked. Only pieces between the planes
/// of `normals` count: past a piece whose other face leans differently the blend reaches another
/// depth.
fn blended_span(
    k: &Kernel,
    b: &Brep,
    picks: &[EdgeId],
    (start, along, length): (Point3, Vec3, f64),
    normals: [Vec3; 2],
    tol: f64,
) -> Result<[f64; 2]> {
    let mut stretches = Vec::new();
    for &e in picks {
        let mut planes = Vec::new();
        for f in edge::faces(b, e, None)? {
            planes.extend(plane_normal(k, b, f)?);
        }
        let parallel = |a: Vec3, b: Vec3| a.cross(b).length() < SMOOTH;
        let same = match (planes.as_slice(), normals) {
            (&[p, q], [n, m]) => {
                (parallel(p, n) && parallel(q, m)) || (parallel(p, m) && parallel(q, n))
            }
            _ => false,
        };
        if !same {
            continue;
        }
        let straight = match edge::curve(b, e)? {
            Some(curve) => curve.is_line(k, 3, tol)?.is_some(),
            None => false,
        };
        let (Some(from), Some(to)) = edge::start_end_vertices(b, e)? else {
            continue;
        };
        let ends = [
            vertex::point(b, from)? - start,
            vertex::point(b, to)? - start,
        ];
        if straight && ends.iter().all(|v| v.cross(along).length() <= tol) {
            let [s, t] = ends.map(|v| v.dot(along));
            stretches.push([s.min(t), s.max(t)]);
        }
    }
    let [mut from, mut to] = [0.0, length];
    // each round takes one more stretch in, or nothing is left to take in
    for _ in 0..stretches.len() {
        for &[s, t] in &stretches {
            if s <= to + tol && t >= from - tol {
                from = from.min(s);
                to = to.max(t);
            }
        }
    }
    Ok([from, to])
}

/// The lines that the blend of `e` takes off whole with a narrow side, `same` the edges picked at its
/// size.
fn beside(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    same: &[EdgeId],
    (kind, size, keeps_far_edge): (RunOutKind, f64, bool),
) -> Result<Vec<EdgeId>> {
    let faces = edge::faces(b, e, None)?;
    let &[one, other] = faces.as_slice() else {
        return Ok(Vec::new());
    };
    let tol = b.tolerance();
    let mut pieces = [Vec::new(), Vec::new()];
    for (pieces, &f) in pieces.iter_mut().zip(&faces) {
        if plane_normal(k, b, f)?.is_none() {
            return Ok(Vec::new());
        }
        *pieces = flat_pieces(k, b, f, tol, SMOOTH)?;
    }
    if pieces.iter().all(|p| p.len() < 2) {
        return Ok(Vec::new());
    }
    let (Some(start), Some(end)) = edge::start_end_vertices(b, e)? else {
        return Ok(Vec::new());
    };
    let straight = match edge::curve(b, e)? {
        Some(curve) => curve.is_line(k, 3, tol)?.is_some(),
        None => false,
    };
    if !straight || is_concave_edge(k, b, e)? {
        return Ok(Vec::new());
    }
    let (Some(u0), Some(u1)) = (
        edge::edgeuse_of_face(b, e, Some(one))?,
        edge::edgeuse_of_face(b, e, Some(other))?,
    ) else {
        return Ok(Vec::new());
    };
    let t = b.edge(e)?.interval.evaluate(0.5);
    let normals = [outward(k, b, u0, t)?.1, outward(k, b, u1, t)?.1];
    let (start, end) = (vertex::point(b, start)?, vertex::point(b, end)?);
    let length = (end - start).length();
    let (sine, cosine) = (
        normals[0].cross(normals[1]).length(),
        normals[0].dot(normals[1]),
    );
    // the contact line: a chamfer's at its distance; a ball's where its centre's foot lies, by the
    // half of the angle the faces turn through
    let reach = match kind {
        RunOutKind::Chamfer => size,
        RunOutKind::Round => size * sine / (1.0 + cosine),
    };
    if !(length > tol && sine > SMOOTH && reach > tol && reach.is_finite()) {
        return Ok(Vec::new());
    }
    let along = (end - start) / length;
    let span = blended_span(k, b, same, (start, along, length), normals, tol)?;
    let mut sides = Vec::new();
    for (i, pieces) in pieces.iter().enumerate() {
        let [Some(normal), Some(opposite)] = [normals.get(i), normals.get(1 - i)] else {
            continue;
        };
        // into this face: away from the other face's outward side, square to the edge
        let back = *normal * cosine - *opposite;
        let band = Band {
            start,
            along,
            span,
            into: back / back.length(),
            reach,
            tol,
        };
        let [lines, outline] = lines_and_outline(b, pieces)?;
        let mut whole = true;
        for &side in lines.iter().chain(&outline) {
            whole = whole && band.holds(k, b, side)?;
        }
        sides.push((band, lines, outline, whole));
    }
    let [one, other] = sides.as_mut_slice() else {
        return Ok(Vec::new());
    };
    if !one.3 && !other.3 {
        return Ok(Vec::new());
    }
    // a ball kept on the far edge of the narrow side touches the other face nearer the edge
    if keeps_far_edge && matches!(kind, RunOutKind::Round) && one.3 != other.3 {
        let (side, wide, out) = if one.3 {
            (&*one, &mut *other, normals[1])
        } else {
            (&*other, &mut *one, normals[0])
        };
        let (band, far) = (&side.0, far_edges(b, &side.0, &side.2)?);
        for t in far {
            let foot = band.into * t;
            let depth = -foot.dot(out);
            let under = size * size - (size - depth) * (size - depth);
            if under > 0.0 {
                wide.0.reach = wide.0.reach.min(foot.dot(wide.0.into) + under.sqrt());
            }
        }
    }
    let mut swallowed = Vec::new();
    for (band, lines, _, _) in sides {
        for line in lines {
            if band.holds(k, b, line)? {
                swallowed.push(line);
            }
        }
    }
    Ok(swallowed)
}

/// How far in from the blended edge the ends of a side's far edges lie: those edges of its `outline`
/// that run along the blended edge rather than away from it, and not on it.
fn far_edges(b: &Brep, band: &Band, outline: &[EdgeId]) -> Result<Vec<f64>> {
    let mut far = Vec::new();
    for &e in outline {
        let (Some(from), Some(to)) = edge::start_end_vertices(b, e)? else {
            continue;
        };
        let at = [from, to].map(|v| vertex::point(b, v));
        let [from, to] = at;
        let (from, to) = (from? - band.start, to? - band.start);
        let run = to - from;
        let ins = [from.dot(band.into), to.dot(band.into)];
        if run.dot(band.along).abs() > run.dot(band.into).abs() && ins.iter().any(|t| *t > band.tol)
        {
            far.extend(ins);
        }
    }
    Ok(far)
}
