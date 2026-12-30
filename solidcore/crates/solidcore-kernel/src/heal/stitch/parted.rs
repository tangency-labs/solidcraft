//! Sheets that run on into each other across a seam and face opposite ways.
//!
//! Upstream: none (not in SMLib). [`Stitch::do_stitching`](super::p1::Stitch::do_stitching)
//! joins two lamina edges at a time, in the order a vertex lists them, so where more than two
//! sheets end on one curve the input's order decides which two share an edge and which are left
//! beside them. [`orient_trimmed_surfaces`](crate::topology::brep::p3::orient_trimmed_surfaces)
//! then turns faces to agree across the edges they share, and across nothing else: two sheets of
//! one plane that the sewing did not join at their seam, and tied to each other only through the
//! walls standing on them, can come out facing opposite ways (tangency-labs/solidcraft#38412).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`JoinFirst`] | (none) |
//! | [`parted_seams`], [`PartedSeam`] | (none) |
//! | [`joined_smoothly`] | (none) |
//! | [`shared_edges`], [`SharedEdge`] | (none) |
//! | [`Hanging`] | (none) |
//! | [`open_edges_on_each_other`] | (none) |
//!
//! Everything here reads: measuring copies the body when it needs to give edge uses trims they
//! lack, which can widen an edge. What to do with a parted seam is the caller's:
//! it sews its sheets again with the pair in [`Stitch::join_first`](super::p1::Stitch), and keeps
//! the result only if it is better.
//!
//! **What runs on.** At the seam's middle the two faces leave the curve in opposite directions
//! with parallel normals, to the kernel's angle tolerance ([`ANG_TOL_RAD`]): a cheap reading that
//! only says which pairs are worth sewing again. That they do so all along the seam is proved on
//! the edge the new sewing gives them, from their exact surfaces
//! ([`tangent_all_along`]), so curved sheets are covered as flat ones are.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use super::p2::{along_each_other, RadialGlue};
use crate::curve::curve::Curve;
use crate::error::EntityRef;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::ANG_TOL_RAD;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, PI};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::brep::LazyBrep;
use crate::query::tangent_edge::{tangent_all_along, Tangency};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p3::brep_copy_mapped;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{
    evaluate_binormal_in, get_or_create_uv_trim_curve, BinormalOptions,
};
use crate::topology::face::p2::upward_faceuse;
use crate::topology::{edge, Brep, EdgeId, FaceId, VertexId};
use crate::{Result, SolidError};

const OP: &str = "heal::stitch::parted";

/// Two faces the sewing joins before any other pair at one seam
/// ([`Stitch::join_first`](super::p1::Stitch)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JoinFirst {
    /// The two faces ([`face_pair`]).
    pub faces: [FaceId; 2],
    /// A point inside the seam, on both faces' edges there. Two faces can meet along several
    /// seams; it tells them apart.
    pub at: Point3,
}

/// Two faces that run on into each other across a seam of more than two sheets, are not joined
/// there, and face opposite ways.
#[derive(Debug, Clone, PartialEq)]
pub struct PartedSeam {
    /// The two, and where.
    pub join: JoinFirst,
    /// The pairs joined at the seam now that one of the two is in ([`face_pair`]): joining the
    /// two gives these up.
    pub given_up: Vec<[FaceId; 2]>,
}

/// An edge two faces share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedEdge {
    /// The two faces ([`face_pair`]).
    pub faces: [FaceId; 2],
    /// Whether both face the same way across it.
    pub agrees: bool,
}

/// Two faces in id order, so a pair compares equal whichever comes first.
#[must_use]
pub fn face_pair(a: FaceId, b: FaceId) -> [FaceId; 2] {
    if b < a {
        [b, a]
    } else {
        [a, b]
    }
}

/// The two faces of an edge that joins exactly two different ones; `None` for any other edge.
fn joined_faces(b: &Brep, e: EdgeId) -> Result<Option<[FaceId; 2]>> {
    if !edge::is_manifold(b, e)? {
        return Ok(None);
    }
    Ok(match edge::faces(b, e, None)?.as_slice() {
        &[x, y] => Some(face_pair(x, y)),
        _ => None,
    })
}

/// Every edge of `b` that joins two different faces, in the edge order, and whether the two face
/// the same way across it: each of its edge uses and that one's radial partner bound one side,
/// so the faces agree where the two uses are both on the top or both underneath.
///
/// # Errors
///
/// Those of the topology queries.
pub fn shared_edges(b: &Brep) -> Result<Vec<SharedEdge>> {
    let mut shared = Vec::new();
    for e in bp1::edges(b, None)? {
        if let Some(faces) = joined_faces(b, e)? {
            let agrees = agrees_across(b, e)?;
            shared.push(SharedEdge { faces, agrees });
        }
    }
    Ok(shared)
}

/// Two faces an edge joins, and [`SharedEdge::agrees`] of it.
type Hinge = ([FaceId; 2], bool);

/// Which faces hang together by the edges two of them share, and which way up each is against the
/// others ([`Stitch::keep_two_sided`](super::p1::Stitch)). Sheets joined two and two can come round
/// to the first the other way up (a plate, and a wall on it joined to the one half of the plate
/// along one stretch of their line and to the other half along another): a ring that turns over,
/// whose faces cannot all agree. Kept up as edges are glued, each glue costs a walk to the group's
/// first face.
#[derive(Debug, Default)]
pub(super) struct Hanging {
    /// Each face joined to an earlier one of its group, and whether the two agree. A face not in
    /// it is the first of its group.
    to: BTreeMap<FaceId, (FaceId, bool)>,
}

impl Hanging {
    /// The faces of `b` as its shared edges hold them now.
    pub(super) fn of(b: &Brep) -> Result<Self> {
        let mut hanging = Self::default();
        for edge in shared_edges(b)? {
            hanging.join((edge.faces, edge.agrees));
        }
        Ok(hanging)
    }

    /// The first face of `f`'s group, and whether `f` agrees with it.
    fn first(&self, mut f: FaceId) -> (FaceId, bool) {
        let mut agrees = true;
        while let Some(&(next, same)) = self.to.get(&f) {
            f = next;
            agrees = agrees == same;
        }
        (f, agrees)
    }

    /// Whether joining the two faces of `hinge` closes a ring that turns over.
    pub(super) fn turns_over(&self, ([x, y], agrees): Hinge) -> bool {
        let ((first, with), (other, against)) = (self.first(x), self.first(y));
        first == other && (with == against) != agrees
    }

    /// The two faces of `hinge` joined. Of two that hang together already nothing changes.
    pub(super) fn join(&mut self, ([x, y], agrees): Hinge) {
        let ((first, with), (other, against)) = (self.first(x), self.first(y));
        if first != other {
            self.to.insert(other, (first, (with == against) == agrees));
        }
    }

    /// Joins the faces of `b` that two lamina edges lying on each other and on no third would join,
    /// before any edge is glued: of the joints that cannot all be made the longest are kept, whatever
    /// order the faces and edges come in. A joint is all the edges at which two faces meet the same way
    /// up; of two as long the one that comes first in space goes first.
    ///
    /// Two edges lie on each other where `stitch` would glue them
    /// ([`Stitch::lie_together`](super::p1::Stitch::lie_together), the check it makes itself), so that no
    /// joint is held free for a pair it then passes over.
    pub(super) fn join_longest(
        &mut self,
        k: &mut Kernel,
        b: &Brep,
        stitch: &super::p1::Stitch<'_>,
    ) -> Result<()> {
        struct Joint {
            hinge: Hinge,
            length: f64,
            first: [f64; 3],
        }
        let tolerance = stitch.stitch_tol_3d();
        // in steps of the tolerance, so that rounding does not decide
        let steps = |x: f64| (x / tolerance).round();
        let before = |a: &[f64; 3], b: &[f64; 3]| {
            let order = a.iter().zip(b).map(|(x, y)| x.total_cmp(y));
            order.fold(Ordering::Equal, Ordering::then)
        };
        let mut joints: BTreeMap<([FaceId; 2], bool), Joint> = BTreeMap::new();
        for (e, other, orientation) in lone_pairs(k, b, stitch)? {
            let interval = edge::interval(b, e)?;
            let p = curve_of(b, e)?.evaluate_point(k, interval.mid())?;
            let Some(hinge) = Self::hinge(b, e, other, orientation)? else {
                continue;
            };
            let (length, _) = curve_of(b, e)?.approximate_length(k, &interval, 20, false)?;
            let place = [p.x, p.y, p.z].map(steps);
            let joint = joints
                .entry((face_pair(hinge.0[0], hinge.0[1]), hinge.1))
                .or_insert(Joint {
                    hinge,
                    length: 0.0,
                    first: place,
                });
            joint.length += length;
            if before(&place, &joint.first) == Ordering::Less {
                joint.first = place;
            }
        }
        let mut joints: Vec<Joint> = joints.into_values().collect();
        joints.sort_by(|a, b| {
            let longer = steps(b.length).total_cmp(&steps(a.length));
            longer.then(before(&a.first, &b.first))
        });
        for joint in joints {
            // (one that would turn over changes nothing)
            self.join(joint.hinge);
        }
        Ok(())
    }

    /// The hinge the lamina edges `e` and `other` would make glued, `other`'s curve running the
    /// way of `e`'s or against it (`orientation`); `None` where either is not the edge of one face.
    /// Two faces agree across an edge they run along opposite ways.
    pub(super) fn hinge(
        b: &Brep,
        e: EdgeId,
        other: EdgeId,
        orientation: OrientType,
    ) -> Result<Option<Hinge>> {
        let (Some((x, along_x)), Some((y, along_y))) = (top_use(b, e)?, top_use(b, other)?) else {
            return Ok(None);
        };
        let curves_agree = orientation == OrientType::Same;
        Ok(Some(([x, y], (along_x == along_y) != curves_agree)))
    }
}

/// Every two lamina edges of `b` between the same vertices that `stitch` takes for one, whichever of
/// them it comes to first ([`Stitch::lie_together`](super::p1::Stitch::lie_together)), with no third
/// there: the first, the second, and whether the second runs the way of the first.
fn lone_pairs(
    k: &mut Kernel,
    b: &Brep,
    stitch: &super::p1::Stitch<'_>,
) -> Result<Vec<(EdgeId, EdgeId, OrientType)>> {
    let mut between: BTreeMap<[VertexId; 2], Vec<EdgeId>> = BTreeMap::new();
    for e in bp1::edges(b, None)? {
        if !edge::is_lamina(b, e)? {
            continue;
        }
        if let (Some(v), Some(w)) = edge::start_end_vertices(b, e)? {
            let ends = if w < v { [w, v] } else { [v, w] };
            between.entry(ends).or_default().push(e);
        }
    }
    let mut pairs = Vec::new();
    for edges in between.into_values() {
        // The edges lying on each one, by their places in the list.
        let mut on: Vec<Vec<(usize, OrientType)>> = Vec::with_capacity(edges.len());
        for (i, &e) in edges.iter().enumerate() {
            let mut there = Vec::new();
            for (j, &other) in edges.iter().enumerate().filter(|(j, _)| *j != i) {
                if let Some(lying) = stitch.lie_together(k, b, [e, other], &mut None)? {
                    there.push((j, lying.orientation));
                }
            }
            on.push(there);
        }
        for (i, (&e, there)) in edges.iter().zip(&on).enumerate() {
            let &[(j, orientation)] = there.as_slice() else {
                continue;
            };
            let back = on.get(j).map(Vec::as_slice);
            // each pair is met from both its edges
            if let (true, Some(&[(back, _)]), Some(&other)) = (i < j, back, edges.get(j)) {
                if back == i {
                    pairs.push((e, other, orientation));
                }
            }
        }
    }
    Ok(pairs)
}

/// An open edge with the points [`open_edges_on_each_other`] asks about.
struct OpenEdge {
    /// Its place in the list.
    index: usize,
    id: EdgeId,
    ends: [Point3; 2],
    middle: Point3,
}

impl OpenEdge {
    /// The least x of its ends.
    fn from(&self) -> f64 {
        self.ends[0].x.min(self.ends[1].x)
    }

    /// Whether the two edges have the same ends, to `tolerance`, whichever way each runs.
    fn same_ends(&self, other: &Self, tolerance: f64) -> bool {
        let ([a, b], [c, d]) = (self.ends, other.ends);
        let near = |p: Point3, q: Point3| p.distance(q) <= tolerance;
        (near(a, c) && near(b, d)) || (near(a, d) && near(b, c))
    }
}

/// Every two of `edges` that bound one face each and lie on each other: where two faces of `b` meet
/// and are not sewn. In each pair the one earlier in the list comes first; the pairs are in order.
///
/// It is the measure the sewing itself pairs edges by where it keeps sheets two-sided: the same ends, and
/// the middle of each on the other, and no more than `tolerance` (or their own tolerances) apart along
/// their length. Unlike there the ends need not be shared vertices, and every pair is listed where more
/// than two edges lie on each other. An edge without a curve, or whose curve has no point at its ends or
/// middle, is in no pair.
///
/// # Errors
/// A dangling id, a cancellation, or a curve the kernel can't drop a point on yet.
pub fn open_edges_on_each_other(
    k: &mut Kernel,
    b: &Brep,
    edges: &[EdgeId],
    tolerance: f64,
) -> Result<Vec<[usize; 2]>> {
    let mut open = Vec::new();
    for (index, &id) in edges.iter().enumerate() {
        if !edge::is_lamina(b, id)? {
            continue;
        }
        let Some(curve) = edge::curve(b, id)? else {
            continue;
        };
        let interval = edge::interval(b, id)?;
        let at = |t: f64| match curve.evaluate_point(k, t) {
            Ok(p) => Ok(Some(p)),
            Err(err) if err.is_cancelled() => Err(err),
            Err(_) => Ok(None),
        };
        let points = (
            at(interval.min())?,
            at(interval.mid())?,
            at(interval.max())?,
        );
        if let (Some(start), Some(middle), Some(end)) = points {
            open.push(OpenEdge {
                index,
                id,
                ends: [start, end],
                middle,
            });
        }
    }
    // Swept along x, so that only edges that start beside each other there are compared.
    open.sort_by(|e, o| e.from().total_cmp(&o.from()));
    let mut pairs = Vec::new();
    for (i, e) in open.iter().enumerate() {
        k.check_cancelled(OP)?;
        let beside = open.iter().skip(i + 1);
        for o in beside.take_while(|o| o.from() - e.from() <= tolerance) {
            if !e.same_ends(o, tolerance)
                || parameter_at(k, b, e.id, o.middle, tolerance)?.is_none()
            {
                continue;
            }
            let Some(at) = parameter_at(k, b, o.id, e.middle, tolerance)? else {
                continue;
            };
            let own = edge::tolerance(b, e.id)? + edge::tolerance(b, o.id)?;
            let within = if own > tolerance { own } else { tolerance };
            let along = along_each_other(
                k,
                (curve_of(b, e.id)?, &edge::interval(b, e.id)?),
                (curve_of(b, o.id)?, &edge::interval(b, o.id)?),
                at,
                within,
                false,
            )?;
            if along.distance <= within {
                pairs.push([e.index.min(o.index), e.index.max(o.index)]);
            }
        }
    }
    pairs.sort_unstable();
    Ok(pairs)
}

/// The one face a lamina edge bounds, and whether its top runs along the edge the curve's way;
/// `None` for an edge that is not lamina.
fn top_use(b: &Brep, e: EdgeId) -> Result<Option<(FaceId, bool)>> {
    if !edge::is_lamina(b, e)? {
        return Ok(None);
    }
    for eu in edge::edgeuses(b, e, None, None)? {
        let fu = eu1::faceuse(b, eu)?
            .ok_or_else(|| SolidError::invalid_input(OP, "edge use without face use"))?;
        if eu1::faceuse_orientation(b, fu)? == OrientType::Same {
            let along = eu1::orientation(b, eu)? == OrientType::Same;
            return Ok(eu1::faceuse_face(b, fu)?.map(|f| (f, along)));
        }
    }
    Ok(None)
}

/// [`SharedEdge::agrees`] of an edge between two faces.
fn agrees_across(b: &Brep, e: EdgeId) -> Result<bool> {
    let side = |eu| -> Result<_> {
        let fu = eu1::faceuse(b, eu)?
            .ok_or_else(|| SolidError::invalid_input(OP, "edge use without face use"))?;
        eu1::faceuse_orientation(b, fu)
    };
    let eu = edge::edgeuses(b, e, None, None)?
        .first()
        .copied()
        .ok_or_else(|| SolidError::invalid_input(OP, "edge without edge use"))?;
    let partner = eu1::radial(b, eu)?
        .ok_or_else(|| SolidError::invalid_input(OP, "edge use without radial partner"))?;
    Ok(side(eu)? == side(partner)?)
}

/// The parameter of `e`'s curve at the point of it nearest `p`, where that is within the larger
/// of `tolerance` and the edge's own.
pub(super) fn parameter_at(
    k: &mut Kernel,
    b: &Brep,
    e: EdgeId,
    p: Point3,
    tolerance: f64,
) -> Result<Option<f64>> {
    let own = edge::tolerance(b, e)?;
    let within = if own > tolerance { own } else { tolerance };
    let interval = edge::interval(b, e)?;
    match curve_of(b, e)?.drop_point(
        k,
        &interval,
        p,
        None,
        within,
        Some(interval.mid()),
        SolverOperation::Minimize,
    ) {
        Ok(d) if d.success && d.distance <= within => Ok(Some(d.parameter)),
        Err(err) if err.is_unported_or_cancelled() => Err(err),
        // no foot within the tolerance
        Ok(_) | Err(_) => Ok(None),
    }
}

fn curve_of(b: &Brep, e: EdgeId) -> Result<&Curve> {
    edge::curve(b, e)?.ok_or_else(|| SolidError::invalid_input(OP, "edge without curve"))
}

/// The edges of `b` that end at the same two vertices as another one does, one list per pair of
/// vertices, in the edge order; only edges of one or two sheets, and only lists of more than two
/// sheets. A sewing glues the vertices of a seam before its edges, so the edges it leaves beside
/// each other on one curve are in one list.
fn seams_by_vertices(b: &Brep) -> Result<Vec<Vec<EdgeId>>> {
    let mut lists: Vec<(Vec<EdgeId>, usize)> = Vec::new();
    let mut list_of: BTreeMap<[VertexId; 2], usize> = BTreeMap::new();
    for e in bp1::edges(b, None)? {
        if !(edge::is_lamina(b, e)? || edge::is_manifold(b, e)?) {
            continue;
        }
        let (Some(v), Some(w)) = edge::start_end_vertices(b, e)? else {
            continue;
        };
        let sheets = edge::faces(b, e, None)?.len();
        let ends = if w < v { [w, v] } else { [v, w] };
        let next = lists.len();
        let i = *list_of.entry(ends).or_insert(next);
        if i == next {
            lists.push((Vec::new(), 0));
        }
        if let Some((edges, count)) = lists.get_mut(i) {
            edges.push(e);
            *count += sheets;
        }
    }
    Ok(lists
        .into_iter()
        .filter(|(edges, sheets)| edges.len() > 1 && *sheets > 2)
        .map(|(edges, _)| edges)
        .collect())
}

/// One sheet at a seam's middle.
struct Side {
    /// The face, by its id in the body asked about.
    face: FaceId,
    /// Its place among the seam's edges.
    edge: usize,
    /// The direction it leaves the seam in.
    into: Vec3,
    /// Its normal on its upper side.
    normal: Vec3,
}

/// Every pair of faces of `b` that run on into each other across a seam of more than two sheets
/// and face opposite ways there, not joined to each other (module docs), in the order of the
/// seams' first edges. Edges are on one curve where the edge gluing's own test finds them so, at
/// `tolerance` or their own tolerances. A seam a face meets twice is left out (its own sides say
/// nothing of the pairing), and so is one that cannot be measured.
///
/// # Errors
///
/// Those of the copy and of the topology queries; the kernel's cancelled status.
pub fn parted_seams(k: &mut Kernel, b: &Brep, tolerance: f64) -> Result<Vec<PartedSeam>> {
    let seams = seams_by_vertices(b)?;
    if seams.is_empty() {
        return Ok(Vec::new());
    }
    // Sewn sheets normally have trims already. Read those without copying a solid picked
    // beside them; a missing trim or cache copies only at the first edit.
    let mut measured = LazyBrep::from(b);
    let mut parted = Vec::new();
    for edges in seams {
        let mut left = edges;
        // edges between the same vertices can lie on several curves (two halves of a circle)
        while let Some(&first) = left.first() {
            let (on, off) = match on_one_curve(k, measured.get(), first, &left, tolerance) {
                Ok(split) => split,
                Err(err) if err.is_cancelled() => return Err(err),
                Err(_) => {
                    left.retain(|edge| *edge != first);
                    continue;
                }
            };
            left = off;
            match parted_at(k, b, &mut measured, &on) {
                Ok(found) => parted.extend(found),
                Err(err) if err.is_cancelled() => return Err(err),
                Err(_) => {}
            }
        }
    }
    Ok(parted)
}

/// An edge on a seam: its id (kept by the lazy copy) and its curve's parameter at the middle.
type OnSeam = (EdgeId, f64);

/// The edges of `left` on the curve of `first` (itself the first of them), and the others.
fn on_one_curve(
    k: &mut Kernel,
    b: &Brep,
    first: EdgeId,
    left: &[EdgeId],
    tolerance: f64,
) -> Result<(Vec<OnSeam>, Vec<EdgeId>)> {
    let middle = edge::interval(b, first)?.mid();
    let glue = RadialGlue::at(k, b, first, middle, tolerance)?;
    let mut on = vec![(first, middle)];
    let mut off = Vec::new();
    for &e in left {
        if e == first {
            continue;
        }
        if let Some(t) = glue.coincident(k, b, (first, middle), e)? {
            on.push((e, t));
        } else {
            off.push(e);
        }
    }
    Ok((on, off))
}

/// The parted pairs at the seam of the edges `on`.
fn parted_at(
    k: &mut Kernel,
    b: &Brep,
    measured: &mut LazyBrep<'_>,
    on: &[OnSeam],
) -> Result<Vec<PartedSeam>> {
    let mut sides: Vec<Side> = Vec::new();
    for (i, &(e, t)) in on.iter().enumerate() {
        let faces = edge::faces(b, e, None)?;
        // a face that meets the curve twice: a periodic face closed there, or a sliver
        if edge::is_manifold(b, e)? && faces.len() != 2 {
            return Ok(Vec::new());
        }
        for face in faces {
            if sides.iter().any(|s| s.face == face) {
                return Ok(Vec::new());
            }
            let (into, normal) = leaving(k, measured, e, face, t)?;
            sides.push(Side {
                face,
                edge: i,
                into,
                normal,
            });
        }
    }
    if sides.len() < 3 {
        return Ok(Vec::new());
    }
    let Some(&(first, t)) = on.first() else {
        return Ok(Vec::new());
    };
    let at = curve_of(measured.get(), first)?.evaluate_point(k, t)?;
    let mut joined = Vec::new();
    for &(e, _) in on {
        joined.extend(joined_faces(b, e)?);
    }
    let opposed =
        |u: Vec3, v: Vec3| Ok::<bool, SolidError>(PI - u.angle_between(v)? <= ANG_TOL_RAD);
    let mut parted = Vec::new();
    for (i, x) in sides.iter().enumerate() {
        for y in sides.iter().skip(i + 1) {
            if x.edge == y.edge || !opposed(x.into, y.into)? || !opposed(x.normal, y.normal)? {
                continue;
            }
            parted.push(PartedSeam {
                join: JoinFirst {
                    faces: face_pair(x.face, y.face),
                    at,
                },
                given_up: joined
                    .iter()
                    .copied()
                    .filter(|pair| pair.contains(&x.face) || pair.contains(&y.face))
                    .collect(),
            });
        }
    }
    Ok(parted)
}

/// The direction `face` leaves edge `e` in at parameter `t`, and its normal on its upper side.
fn leaving(
    k: &Kernel,
    measured: &mut LazyBrep<'_>,
    e: EdgeId,
    face: FaceId,
    t: f64,
) -> Result<(Vec3, Vec3)> {
    let up = upward_faceuse(measured.get(), face)?;
    for eu in edge::edgeuses(measured.get(), e, None, None)? {
        if up.is_some() && eu1::faceuse(measured.get(), eu)? == up {
            let at =
                evaluate_binormal_in(k, measured, eu, t, true, BinormalOptions::default())?.eval;
            return Ok((at.binormal, at.face_normal));
        }
    }
    Err(SolidError::invalid_input(
        OP,
        "a face without a use of its edge",
    ))
}

/// Whether `b` joins the two faces of `join` along an edge through its point, the two facing one
/// way and in one tangent plane all along it, proved from their exact surfaces
/// ([`tangent_all_along`], to [`ANG_TOL_RAD`]). A pair the proof leaves undecided is not.
///
/// # Errors
///
/// Those of the copy, the queries and the proof.
pub fn joined_smoothly(k: &mut Kernel, b: &Brep, join: &JoinFirst, tolerance: f64) -> Result<bool> {
    let [x, y] = join.faces;
    for e in bp1::edges(b, None)? {
        if joined_faces(b, e)? != Some(face_pair(x, y))
            || parameter_at(k, b, e, join.at, tolerance)?.is_none()
        {
            continue;
        }
        if !agrees_across(b, e)? {
            return Ok(false);
        }
        let (mut c, map) = brep_copy_mapped(k, b)?;
        let Some(EntityRef::Edge(ce)) = map.get_at(Some(EntityRef::Edge(e)))? else {
            return Ok(false);
        };
        for eu in edge::edgeuses(&c, ce, None, None)? {
            get_or_create_uv_trim_curve(k, &mut c, eu, false, false, true)?.status?;
        }
        let met = tangent_all_along(k, &mut c, ce, ANG_TOL_RAD)?;
        return Ok(met == Some(Tangency::Tangent));
    }
    Ok(false)
}
