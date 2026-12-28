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
//! - that edge goes on along the line the two surfaces meet on (it lies on `G`'s surface
//!   continued), or, where it turns off that line, no free edge of `G`'s member goes on along the
//!   line at `v`: the rim of a disc turns away from a wall that crosses the disc and reaches past
//!   it, and it is the wall that runs on;
//! - that free edge, and the free edges that go on from it in line, don't come to `G`'s member
//!   again farther on: between two places where they meet lies a hole or a notch, not an end. An
//!   outline that leads round the sheet to the other end of the joint comes back behind `v`, and
//!   is no opening;
//! - its middle is known to lie on no face of `G`'s member, or the two may only be left unsewn there.
//!
//! A joint that ends at a slot ([`super::open_slots`]) is told of there, when the slot is.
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
use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
use crate::query::api_queries::{face_distances_or_beyond, get_edges, get_faces, FaceDistance};
use crate::query::edge::{calculate_bounding_box, closest_point};
use crate::query::open_slots::{heights, known, point_and_tangent};
use crate::topology::edgeuse::p1::edge_is_lamina;
use crate::topology::{edge, vertex, Brep, BrepId, EdgeId, FaceId, VertexId};
use crate::{Point3, Result, SolidError, Vec3};

const OP: &str = "query::overhangs";

/// Where an edge is asked for on a surface, as fractions of its interval.
const ALONG: [f64; 4] = [0.25, 0.5, 0.75, 1.0];

/// A free edge that runs on past the end of the joint of two sheets ([`overhangs`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overhang {
    /// The free edge.
    pub edge: EdgeId,
    /// Its face.
    pub face: FaceId,
    /// The face it runs on past: one of those joined to its member at the joint.
    pub past: FaceId,
    /// The middle of the free edge; the end of the joint where the edge turns off the joint's line,
    /// as an outline does that may lead far round its sheet.
    pub at: Point3,
    /// The middle of the joint.
    pub joint: Point3,
    /// How far apart two things at the joint are taken for one.
    pub tolerance: f64,
}

/// An overhang not yet known to lie on none of the faces it runs on past.
struct Candidate {
    overhang: Overhang,
    /// The member it runs on past.
    past: usize,
    /// The middle of the free edge.
    middle: Point3,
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

    /// Where the free edge `from`, followed away from its vertex and on along the free edges in
    /// line with it, first comes to a vertex of `member`.
    fn meets_again(
        &self,
        k: &Kernel,
        brep: &Brep,
        from: &Spoke,
        member: usize,
    ) -> Result<Option<VertexId>> {
        let mut seen = BTreeSet::from([from.edge]);
        let (mut on, mut entered_at_end) = (from.edge, from.at_end);
        loop {
            k.check_cancelled(OP)?;
            let [start, end] = self.all.get(&on).map_or([None, None], |s| s.ends);
            let Some(v) = (if entered_at_end { start } else { end }) else {
                return Ok(None);
            };
            let mut here = self.at.get(&v).into_iter().flatten();
            if here.any(|(e, _)| self.all.get(e).is_some_and(|s| s.of(member).is_some())) {
                return Ok(Some(v));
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
                return Ok(None);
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
/// their ends ends at that gap, which is told of already. `reach` is the distance the body was sewn
/// at. Missing UV trims may be created on `brep`, as a face classification does.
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
    let mut by_member: BTreeMap<usize, Vec<Candidate>> = BTreeMap::new();
    for c in found {
        // An edge that leaves both ends of a joint is one edge.
        let all = by_member.entry(c.past).or_default();
        if all.iter().all(|o| o.overhang.edge != c.overhang.edge) {
            all.push(c);
        }
    }
    let mut out = Vec::new();
    for (past, all) in by_member {
        k.check_cancelled(OP)?;
        let theirs: Vec<FaceId> = members
            .iter()
            .filter(|m| m.1 == past)
            .map(|m| m.0)
            .collect();
        let points: Vec<(Point3, f64)> = all
            .iter()
            .map(|c| (c.middle, c.overhang.tolerance))
            .collect();
        let clear = clear_of(k, brep, &theirs, &points)?;
        let told = all.iter().zip(clear).filter(|(_, clear)| *clear);
        out.extend(told.map(|(c, _)| c.overhang));
    }
    out.sort_by(|a, b| a.edge.cmp(&b.edge).then(a.past.cmp(&b.past)));
    Ok(out)
}

/// Whether each of `points` is known to be farther than its distance from every one of `faces`. A
/// face that could not be measured may be anywhere, on the point too.
fn clear_of(
    k: &mut Kernel,
    brep: &mut Brep,
    faces: &[FaceId],
    points: &[(Point3, f64)],
) -> Result<Vec<bool>> {
    let at: Vec<Point3> = points.iter().map(|p| p.0).collect();
    let widest = points.iter().fold(0.0, |w: f64, p| w.max(p.1));
    let id = BrepId::from_index(0);
    let rows = known(face_distances_or_beyond(k, brep, id, faces, &at, widest))?;
    let Some(rows) = rows else {
        return Ok(vec![false; points.len()]);
    };
    let clear = points.iter().enumerate().map(|(j, (_, within))| {
        rows.iter().all(|row| match row.get(j) {
            Some(FaceDistance::Measured(d)) => d > within,
            Some(FaceDistance::Beyond) => true,
            Some(FaceDistance::NotMeasured) | None => false,
        })
    });
    Ok(clear.collect())
}

/// The overhangs that start at `v`.
fn at_vertex(
    k: &Kernel,
    brep: &Brep,
    sides: &Sides,
    v: VertexId,
    reach: f64,
) -> Result<Vec<Candidate>> {
    let mut out = Vec::new();
    let spokes = sides.spokes(k, brep, v)?;
    for h in &spokes {
        let Some(side) = sides.all.get(&h.edge).filter(|s| s.free) else {
            continue;
        };
        let Some(&(face, own)) = side.faces.first() else {
            continue;
        };
        // The members joined to its own where it comes from, each with its face, its edge there, the
        // middle of the joint and how far apart the two may be. A pair that only leaves the same way
        // is no joint, and doesn't stand in for one that is.
        let mut joined: BTreeMap<usize, (FaceId, &Spoke, Point3, f64)> = BTreeMap::new();
        for a in spokes.iter().filter(|a| goes_on(h, a)) {
            if sides.all.get(&a.edge).is_none_or(|s| s.of(own).is_none()) {
                continue;
            }
            let Some(joint) = middle(k, brep, a.edge)? else {
                continue;
            };
            for b in spokes.iter().filter(|b| goes_on(h, b)) {
                let faces = sides.all.get(&b.edge).map_or(&[][..], |s| &s.faces);
                if faces
                    .iter()
                    .all(|(_, m)| *m == own || joined.contains_key(m))
                {
                    continue;
                }
                let tolerance =
                    reach.max(edge::tolerance(brep, a.edge)? + edge::tolerance(brep, b.edge)?);
                if a.edge != b.edge
                    && !along_each_other(k, brep, [a.edge, b.edge], joint, tolerance)?
                {
                    continue;
                }
                for &(f, m) in faces.iter().filter(|(_, m)| *m != own) {
                    joined.entry(m).or_insert((f, b, joint, tolerance));
                }
            }
        }
        let Some(there) = middle(k, brep, h.edge)? else {
            continue;
        };
        for (m, (past, b, joint, tolerance)) in joined {
            let end = vertex::point(brep, v)?;
            let Some(on) = lies_on(k, brep, h.edge, past, tolerance)? else {
                continue;
            };
            let turns_off = !on;
            if turns_off {
                // One of theirs that may go on is passed over with as one that does.
                let mut theirs_goes_on = false;
                for c in spokes.iter().filter(|c| goes_on(c, b)) {
                    let side = sides.all.get(&c.edge);
                    theirs_goes_on = theirs_goes_on
                        || (side.is_some_and(|s| s.free && s.of(m).is_some())
                            && lies_on(k, brep, c.edge, face, tolerance)? != Some(false));
                }
                if theirs_goes_on {
                    continue;
                }
            }
            if let Some(again) = sides.meets_again(k, brep, h, m)? {
                if (vertex::point(brep, again)? - end).dot(h.out) > 0.0 {
                    continue;
                }
            }
            let overhang = Overhang {
                edge: h.edge,
                face,
                past,
                at: if turns_off { end } else { there },
                joint,
                tolerance,
            };
            out.push(Candidate {
                overhang,
                past: m,
                middle: there,
            });
        }
    }
    Ok(out)
}

/// Whether edge `id` goes on along face `f`'s surface continued: its points at [`ALONG`] lie on it
/// within `tolerance`. One point measured off it is enough for no; `None` where none is and the
/// kernel can't say it of them all.
fn lies_on(k: &Kernel, brep: &Brep, id: EdgeId, f: FaceId, tolerance: f64) -> Result<Option<bool>> {
    let interval = edge::interval(brep, id)?;
    let mut points = Vec::new();
    for s in ALONG {
        if let Some((at, _)) = known(point_and_tangent(k, brep, id, interval.evaluate(s)))? {
            points.push(at);
        }
    }
    let over = heights(k, brep, f, &points)?;
    let measured: Vec<f64> = over.iter().flatten().map(|h| h.height).collect();
    Ok(all_within(&measured, tolerance))
}

/// Whether the points at [`ALONG`] are all within `tolerance` of a surface, by the heights that
/// were `measured`; `None` where those are, and not every point has one.
fn all_within(measured: &[f64], tolerance: f64) -> Option<bool> {
    if measured.iter().any(|h| *h > tolerance) {
        return Some(false);
    }
    (measured.len() == ALONG.len()).then_some(true)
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
    if near(k, brep, b, at, tolerance)? == Some(true) {
        return Ok(true);
    }
    let Some(at) = middle(k, brep, b)? else {
        return Ok(false);
    };
    Ok(near(k, brep, a, at, tolerance)? == Some(true))
}

/// Whether `p` is within `tolerance` of edge `id`; `None` where the kernel can't say.
fn near(k: &Kernel, brep: &Brep, id: EdgeId, p: Point3, tolerance: f64) -> Result<Option<bool>> {
    let nearest = known(closest_point(k, brep, id, p))?.flatten();
    Ok(nearest.map(|c| c.distance <= tolerance))
}

/// Whether `p` is farther than `tolerance` from every one of `edges` that one face uses; `None`
/// where it is near none and one that may be near could not be measured.
fn off_free_edges(
    k: &Kernel,
    brep: &Brep,
    edges: &[EdgeId],
    p: Point3,
    tolerance: f64,
) -> Result<Option<bool>> {
    let mut off = Some(true);
    for &e in edges {
        k.check_cancelled(OP)?;
        if edge_is_lamina(brep, e)? && may_be_near(k, brep, e, p, tolerance)? {
            match near(k, brep, e, p, tolerance)? {
                Some(true) => return Ok(Some(false)),
                Some(false) => {}
                None => off = None,
            }
        }
    }
    Ok(off)
}

/// Whether `p` can be within `tolerance` of edge `id`: its box holds it, or the kernel has none.
fn may_be_near(k: &Kernel, brep: &Brep, id: EdgeId, p: Point3, tolerance: f64) -> Result<bool> {
    let request = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let bounds = known(calculate_bounding_box(k, brep, id, request, false))?;
    // An edge without a curve has the empty box: it may be anywhere.
    let holds = bounds.and_then(|b| b.normal).filter(|b| !b.is_init());
    Ok(holds.is_none_or(|b| b.contains_point(p, tolerance)))
}

/// Whether the sheet `brep` goes on all round the point `p`: `p` lies on it within `tolerance`, and
/// on none of its free edges. A sheet that two others were joined on, before it was cut there, is
/// one that their joint runs through; one that only reached the joint, or was carried on to it, is
/// not. `None` where the kernel can't say: no face is known to hold `p`, and one could not be
/// measured, or no free edge is known to, and one could not be. Missing UV trims may be created on `brep`.
///
/// # Errors
/// [`QueryFailure::InvalidReach`] for a `tolerance` that is not finite and at least zero; a
/// dangling id; a cancellation.
pub fn runs_through(
    k: &mut Kernel,
    brep: &mut Brep,
    p: Point3,
    tolerance: f64,
) -> Result<Option<bool>> {
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err(SolidError::query(OP, QueryFailure::InvalidReach));
    }
    let Some(faces) = known(get_faces(brep))? else {
        return Ok(None);
    };
    let id = BrepId::from_index(0);
    let rows = face_distances_or_beyond(k, brep, id, &faces, &[p], tolerance);
    let Some(rows) = known(rows)? else {
        return Ok(None);
    };
    let holds = |d: &FaceDistance| matches!(d, FaceDistance::Measured(d) if *d <= tolerance);
    if !rows.iter().flatten().any(holds) {
        let measured = |d: &FaceDistance| *d != FaceDistance::NotMeasured;
        return Ok(rows.iter().flatten().all(measured).then_some(false));
    }
    let edges = known(get_edges(brep))?.unwrap_or_default();
    off_free_edges(k, brep, &edges, p, tolerance)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::create_plane;
    use crate::query::api_queries::forced;
    use crate::topology::face;

    /// A square 10 x 10 in the plane z = 0. A point 1 over its middle is clear of it at 0.1 and not
    /// at 2, one 50 over it is clear unasked, and where the square could not be measured a point its
    /// box holds is not known to be clear and the one out of reach still is. The sheet goes on
    /// round its middle, not round a point of its side or one 1 over it; not measured, that is not
    /// known, and a point out of reach is still off it.
    #[test]
    fn a_face_that_was_not_measured_is_not_taken_for_absent() {
        let mut k = Kernel::default();
        let k = &mut k;
        let mut b = create_plane(k, Point3::ZERO, 10.0, 10.0).unwrap();
        let faces = get_faces(&b).unwrap();
        let (on, over, far) = (
            Point3::new(5.0, 5.0, 0.0),
            Point3::new(5.0, 5.0, 1.0),
            Point3::new(5.0, 5.0, 50.0),
        );
        let points = [(over, 0.1), (over, 2.0), (far, 2.0)];
        let side = Point3::new(5.0, 0.0, 0.0);
        assert_eq!(
            clear_of(k, &mut b, &faces, &points).unwrap(),
            [true, false, true]
        );
        for (p, through) in [(on, true), (side, false), (over, false), (far, false)] {
            assert_eq!(
                runs_through(k, &mut b, p, 0.1).unwrap(),
                Some(through),
                "{p:?}"
            );
        }
        let _clear = forced::shape(0, SolidError::sm_err("forced"));
        assert_eq!(
            clear_of(k, &mut b, &faces, &points).unwrap(),
            [false, false, true]
        );
        assert_eq!(runs_through(k, &mut b, on, 0.1).unwrap(), None);
        assert_eq!(runs_through(k, &mut b, far, 0.1).unwrap(), Some(false));
    }

    /// The middle of a square is off its sides and a point of one side is not. Where another side has
    /// no curve to measure on, the middle is not known to be off, and the point still is on its side.
    #[test]
    fn an_edge_that_was_not_measured_is_not_taken_for_clear() {
        let mut k = Kernel::default();
        let k = &mut k;
        let mut b = create_plane(k, Point3::ZERO, 10.0, 10.0).unwrap();
        let k = &*k;
        let edges = get_edges(&b).unwrap();
        let (on, side) = (Point3::new(5.0, 5.0, 0.0), Point3::new(5.0, 0.0, 0.0));
        let off = |b: &Brep, p| off_free_edges(k, b, &edges, p, 0.1).unwrap();
        assert_eq!([off(&b, on), off(&b, side)], [Some(true), Some(false)]);
        let holds = |e: &&EdgeId| near(k, &b, **e, side, 0.1).unwrap() == Some(true);
        let other = *edges.iter().find(|e| !holds(e)).unwrap();
        b.edge_mut(other).unwrap().curve = None;
        assert_eq!([off(&b, on), off(&b, side)], [None, Some(false)]);
    }

    /// The sides of a square in z = 0 go on along its plane; one moved 1 up is off that by more than
    /// 0.1 and within 2. Where the face has no surface to measure on, that is not known, and is not
    /// taken for off. One height over the tolerance is enough for no, and one missing only for a yes.
    #[test]
    fn a_surface_that_was_not_measured_is_not_one_left() {
        let mut k = Kernel::default();
        let k = &mut k;
        let mut b = create_plane(k, Point3::ZERO, 10.0, 10.0).unwrap();
        let face = get_faces(&b).unwrap()[0];
        let sides = get_edges(&b).unwrap();
        assert_eq!(sides.len(), 4);
        let of = |k: &Kernel, b: &Brep, tolerance: f64| -> Vec<Option<bool>> {
            let on = sides.iter().map(|e| lies_on(k, b, *e, face, tolerance));
            on.map(Result::unwrap).collect()
        };
        assert_eq!(of(k, &b, 0.1), [Some(true); 4]);
        let up = create_plane(k, Point3::new(0.0, 0.0, 1.0), 10.0, 10.0).unwrap();
        let plane = |b: &Brep| {
            let id = get_faces(b).unwrap()[0];
            face::surface(b, id)
                .unwrap()
                .unwrap()
                .clone_for_evaluation()
        };
        b.face_mut(face).unwrap().surface = Some(plane(&up).unwrap());
        assert_eq!(of(k, &b, 0.1), [Some(false); 4]);
        assert_eq!(of(k, &b, 2.0), [Some(true); 4]);
        b.face_mut(face).unwrap().surface = None;
        assert_eq!(of(k, &b, 0.1), [None; 4]);

        assert_eq!(all_within(&[0.0, 0.0, 0.0, 0.05], 0.1), Some(true));
        assert_eq!(all_within(&[0.0, 0.0, 0.05], 0.1), None);
        assert_eq!(all_within(&[0.0, 0.2], 0.1), Some(false));
        assert_eq!(all_within(&[], 0.1), None);
    }
}
