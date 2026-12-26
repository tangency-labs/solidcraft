//! Not upstream: where the line two sheets of a sewn body are joined on runs on past one of them, as
//! a free edge of the other: the foot of a wall that is wider than the floor it stands on.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`overhangs`], [`Overhang`] | none |
//! | [`runs_through`] | none |
//!
//! **What an overhang is.** Two faces `F` and `G` of different members (the sheets sewn) are joined
//! at an edge that ends at a vertex `v`, and
//!
//! - a free edge of `F` leaves `v` in line with the joint, away from it: nearer straight on than
//!   square, as [`super::open_slots`] tells along from across;
//! - `G`'s member has no edge there that goes on beside it, within half of that half right angle:
//!   it ends, or turns away. One that goes on beside it leaves a gap between the two, which is for
//!   `open_slots`;
//! - that free edge, and the free edges that go on from it in line, never come to `G`'s member
//!   again: between two places where they meet lies a hole or a notch, not an end;
//! - its middle lies on no face of `G`'s member, or the two would only be left unsewn there.
//!
//! The joint is one edge both faces use, or two edges along each other where a third face already
//! has the place in the first ([`super::shared_edges`]).
//!
//! The two sheets are alike in this: where a wall and the cut side of a floor meet in an L, the
//! longer one runs on past the shorter, whichever that is. Which of them is the base is for the
//! caller to say. [`runs_through`] tells it a base that the joint was cut across.
//!
//! Tangents at the ends and the middles of edges decide: this finds places to tell a person of, and
//! proves nothing.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::FRAC_1_SQRT_2;

use crate::curve::curve::CurveKind;
use crate::error::query::QueryFailure;
use crate::kernel::Kernel;
use crate::query::api_queries::{faces_closest_distances_within, get_edges, get_faces};
use crate::query::edge::closest_point;
use crate::query::open_slots::{known, point_and_tangent};
use crate::topology::edgeuse::p1::edge_is_lamina;
use crate::topology::{edge, Brep, BrepId, EdgeId, FaceId, VertexId};
use crate::{Point3, Result, SolidError, Vec3};

const OP: &str = "query::overhangs";

/// The cosine of 22.5 degrees: two edges that part from one vertex by less go on beside each other.
const BESIDE: f64 = 0.923_879_532_511_286_7;

/// A free edge that runs on past the end of the joint of two sheets ([`overhangs`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overhang {
    /// The free edge.
    pub edge: EdgeId,
    /// Its face.
    pub face: FaceId,
    /// The face it runs on past: one of those joined to its member at the joint.
    pub past: FaceId,
    /// The middle of the free edge.
    pub at: Point3,
    /// The middle of the joint.
    pub joint: Point3,
    /// How far apart two things at the joint are taken for one.
    pub tolerance: f64,
}

/// An edge at a vertex.
struct Spoke {
    edge: EdgeId,
    /// Whether the vertex is the edge's end, not its start.
    at_end: bool,
    /// The unit direction out of the vertex along the edge.
    out: Vec3,
}

/// An edge of the members' faces.
struct Side {
    /// The faces that use it, each with its member.
    faces: Vec<(FaceId, usize)>,
    /// Whether one face uses it, once.
    free: bool,
    /// Its start and its end.
    ends: [Option<VertexId>; 2],
}

impl Side {
    /// The first of its faces that is `member`'s.
    fn of(&self, member: usize) -> Option<FaceId> {
        self.faces.iter().find(|f| f.1 == member).map(|f| f.0)
    }
}

/// The edges of the members' faces, and those at each vertex, each with whether that is its end.
struct Sides {
    all: BTreeMap<EdgeId, Side>,
    at: BTreeMap<VertexId, Vec<(EdgeId, bool)>>,
}

impl Sides {
    fn of(brep: &Brep, member: &BTreeMap<FaceId, usize>) -> Result<Self> {
        let mut all = BTreeMap::new();
        let mut at: BTreeMap<VertexId, Vec<(EdgeId, bool)>> = BTreeMap::new();
        for id in known(get_edges(brep))?.unwrap_or_default() {
            let used = edge::faces(brep, id, None)?;
            let faces: Vec<(FaceId, usize)> = used
                .iter()
                .filter_map(|f| member.get(f).map(|m| (*f, *m)))
                .collect();
            if faces.is_empty() {
                continue;
            }
            let (start, end) = edge::start_end_vertices(brep, id)?;
            for (v, at_end) in [(start, false), (end, true)] {
                if let Some(v) = v {
                    at.entry(v).or_default().push((id, at_end));
                }
            }
            let free = used.len() == 1 && edge_is_lamina(brep, id)?;
            let ends = [start, end];
            all.insert(id, Side { faces, free, ends });
        }
        Ok(Self { all, at })
    }

    /// The edges at `v` with their directions; one the kernel has no direction for is left out.
    fn spokes(&self, k: &Kernel, brep: &Brep, v: VertexId) -> Result<Vec<Spoke>> {
        let mut out = Vec::new();
        for &(edge, at_end) in self.at.get(&v).into_iter().flatten() {
            let Some(curve) = edge::curve(brep, edge)? else {
                continue;
            };
            if matches!(curve.kind(), CurveKind::Composite(_)) {
                continue;
            }
            let interval = edge::interval(brep, edge)?;
            let t = if at_end {
                interval.max()
            } else {
                interval.min()
            };
            if let Some((_, along)) = known(point_and_tangent(k, brep, edge, t))? {
                let out_of = if at_end { -along } else { along };
                out.push(Spoke {
                    edge,
                    at_end,
                    out: out_of,
                });
            }
        }
        Ok(out)
    }

    /// Whether the members at `v` are two or more and one of its edges is free: only there can a
    /// joint end and an edge run on.
    fn may_end_a_joint(&self, at: &[(EdgeId, bool)]) -> bool {
        let sides = || at.iter().filter_map(|(e, _)| self.all.get(e));
        let mut members = sides().flat_map(|s| s.faces.iter().map(|f| f.1));
        let first = members.next();
        members.any(|m| Some(m) != first) && sides().any(|s| s.free)
    }

    /// Whether the free edge `from`, followed away from its vertex and on along the free edges in
    /// line with it, comes to a vertex of `member`.
    fn comes_back(&self, k: &Kernel, brep: &Brep, from: &Spoke, member: usize) -> Result<bool> {
        let mut seen = BTreeSet::from([from.edge]);
        let (mut on, mut entered_at_end) = (from.edge, from.at_end);
        loop {
            k.check_cancelled(OP)?;
            let [start, end] = self.all.get(&on).map_or([None, None], |s| s.ends);
            let Some(v) = (if entered_at_end { start } else { end }) else {
                return Ok(false);
            };
            let mut here = self.at.get(&v).into_iter().flatten();
            if here.any(|(e, _)| self.all.get(e).is_some_and(|s| s.of(member).is_some())) {
                return Ok(true);
            }
            let spokes = self.spokes(k, brep, v)?;
            let arrives = spokes
                .iter()
                .find(|s| s.edge == on && s.at_end != entered_at_end);
            let next = arrives.and_then(|a| {
                spokes.iter().find(|s| {
                    !seen.contains(&s.edge)
                        && self.all.get(&s.edge).is_some_and(|side| side.free)
                        && goes_on(s, a)
                })
            });
            let Some(next) = next else {
                return Ok(false);
            };
            seen.insert(next.edge);
            (on, entered_at_end) = (next.edge, next.at_end);
        }
    }
}

/// Whether `a` leaves the vertex they share in line with `b`, on the other side: nearer straight on
/// than square.
fn goes_on(a: &Spoke, b: &Spoke) -> bool {
    a.edge != b.edge && a.out.dot(b.out) < -FRAC_1_SQRT_2
}

/// The free edges of `brep` that run on past the end of a joint of two members (the module's rule),
/// in the edges' order. `members` names the faces to look at, each with its member. `gaps` are the
/// short edges of the slots the body leaves open ([`super::open_slots`]): a joint that ends at one of
/// their ends ends at that gap, which is told of already. `reach` is the distance the body was sewn at. Missing
/// UV trims may be created on `brep`, as a face classification does.
///
/// A curve or a surface the kernel has no answer for is passed over: the overhang is not told of.
///
/// # Errors
/// [`QueryFailure::InvalidReach`] for a `reach` that is not finite and at least zero; a dangling
/// id; a cancellation.
pub fn overhangs(
    k: &mut Kernel,
    brep: &mut Brep,
    members: &[(FaceId, usize)],
    gaps: &[EdgeId],
    reach: f64,
) -> Result<Vec<Overhang>> {
    if !reach.is_finite() || reach < 0.0 {
        return Err(SolidError::query(OP, QueryFailure::InvalidReach));
    }
    let member: BTreeMap<FaceId, usize> = members.iter().copied().collect();
    let sides = Sides::of(brep, &member)?;
    let mut gap_ends = BTreeSet::new();
    for &e in gaps {
        let (start, end) = edge::start_end_vertices(brep, e)?;
        gap_ends.extend(start.into_iter().chain(end));
    }
    let mut found = Vec::new();
    for (&v, at) in &sides.at {
        k.check_cancelled(OP)?;
        if sides.may_end_a_joint(at) && !gap_ends.contains(&v) {
            found.extend(at_vertex(k, brep, &sides, v, reach)?);
        }
    }
    let mut out = Vec::new();
    for (o, past) in found {
        let theirs: Vec<FaceId> = members
            .iter()
            .filter(|m| m.1 == past)
            .map(|m| m.0)
            .collect();
        let id = BrepId::from_index(0);
        let rows = faces_closest_distances_within(k, brep, id, &theirs, &[o.at], o.tolerance);
        let rows = known(rows)?.unwrap_or_default();
        let mut distances = rows.iter().flatten().flatten();
        if distances.all(|d| *d > o.tolerance) {
            out.push(o);
        }
    }
    out.sort_by(|a, b| a.edge.cmp(&b.edge).then(a.past.cmp(&b.past)));
    Ok(out)
}

/// The overhangs that start at `v`, each with the member it runs on past; not yet known to lie on
/// none of that member's faces.
fn at_vertex(
    k: &Kernel,
    brep: &Brep,
    sides: &Sides,
    v: VertexId,
    reach: f64,
) -> Result<Vec<(Overhang, usize)>> {
    let mut out = Vec::new();
    let spokes = sides.spokes(k, brep, v)?;
    for h in &spokes {
        let Some(side) = sides.all.get(&h.edge).filter(|s| s.free) else {
            continue;
        };
        let Some(&(face, own)) = side.faces.first() else {
            continue;
        };
        // The members joined to its own where it comes from, each with its face and the two edges.
        let mut joined: BTreeMap<usize, (FaceId, &Spoke, &Spoke)> = BTreeMap::new();
        for a in spokes.iter().filter(|a| goes_on(h, a)) {
            if sides.all.get(&a.edge).is_none_or(|s| s.of(own).is_none()) {
                continue;
            }
            for b in spokes.iter().filter(|b| goes_on(h, b)) {
                for &(f, m) in sides.all.get(&b.edge).into_iter().flat_map(|s| &s.faces) {
                    if m != own {
                        joined.entry(m).or_insert((f, a, b));
                    }
                }
            }
        }
        for (m, (past, a, b)) in joined {
            let goes_beside = spokes.iter().any(|c| {
                sides.all.get(&c.edge).is_some_and(|s| s.of(m).is_some())
                    && c.out.dot(h.out) > BESIDE
            });
            if goes_beside {
                continue;
            }
            let tolerance =
                reach.max(edge::tolerance(brep, a.edge)? + edge::tolerance(brep, b.edge)?);
            let (Some(at), Some(joint)) = (middle(k, brep, h.edge)?, middle(k, brep, a.edge)?)
            else {
                continue;
            };
            if a.edge != b.edge && !along_each_other(k, brep, [a.edge, b.edge], joint, tolerance)? {
                continue;
            }
            if sides.comes_back(k, brep, h, m)? {
                continue;
            }
            let overhang = Overhang {
                edge: h.edge,
                face,
                past,
                at,
                joint,
                tolerance,
            };
            out.push((overhang, m));
        }
    }
    Ok(out)
}

/// The point of edge `id` at the middle of its interval; `None` where the kernel has none.
fn middle(k: &Kernel, brep: &Brep, id: EdgeId) -> Result<Option<Point3>> {
    let t = edge::interval(brep, id)?.evaluate(0.5);
    Ok(known(point_and_tangent(k, brep, id, t))?.map(|(at, _)| at))
}

/// Whether two edges that leave one vertex the same way run along each other: the middle of one
/// lies on the other. `at` is the first's.
fn along_each_other(
    k: &Kernel,
    brep: &Brep,
    [a, b]: [EdgeId; 2],
    at: Point3,
    tolerance: f64,
) -> Result<bool> {
    if near(k, brep, b, at, tolerance)? {
        return Ok(true);
    }
    middle(k, brep, b)?.map_or(Ok(false), |at| near(k, brep, a, at, tolerance))
}

/// Whether `p` is within `tolerance` of edge `id`; not where the kernel can't say.
fn near(k: &Kernel, brep: &Brep, id: EdgeId, p: Point3, tolerance: f64) -> Result<bool> {
    let nearest = known(closest_point(k, brep, id, p))?.flatten();
    Ok(nearest.is_some_and(|c| c.distance <= tolerance))
}

/// Whether the sheet `brep` goes on all round the point `p`: `p` lies on it within `tolerance`, and
/// on none of its free edges. A sheet that two others were joined on, before it was cut there, is
/// one that their joint runs through; one that only reached the joint, or was carried on to it, is
/// not. Not where the kernel can't say. Missing UV trims may be created on `brep`.
///
/// # Errors
/// [`QueryFailure::InvalidReach`] for a `tolerance` that is not finite and at least zero; a
/// dangling id; a cancellation.
pub fn runs_through(k: &mut Kernel, brep: &mut Brep, p: Point3, tolerance: f64) -> Result<bool> {
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err(SolidError::query(OP, QueryFailure::InvalidReach));
    }
    let faces = known(get_faces(brep))?.unwrap_or_default();
    let id = BrepId::from_index(0);
    let rows = known(faces_closest_distances_within(
        k,
        brep,
        id,
        &faces,
        &[p],
        tolerance,
    ))?;
    let rows = rows.unwrap_or_default();
    if !rows.iter().flatten().flatten().any(|d| *d <= tolerance) {
        return Ok(false);
    }
    for e in known(get_edges(brep))?.unwrap_or_default() {
        if edge_is_lamina(brep, e)? && near(k, brep, e, p, tolerance)? {
            return Ok(false);
        }
    }
    Ok(true)
}
