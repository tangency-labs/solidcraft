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
//!
//! Everything here reads: each function that measures works on a copy, as measuring gives edge
//! uses trims they lack, which can widen an edge. What to do with a parted seam is the caller's:
//! it sews its sheets again with the pair in [`Stitch::join_first`](super::p1::Stitch), and keeps
//! the result only if it is better.
//!
//! **What runs on.** At the seam's middle the two faces leave the curve in opposite directions
//! with parallel normals, to the kernel's angle tolerance ([`ANG_TOL_RAD`]): a cheap reading that
//! only says which pairs are worth sewing again. That they do so all along the seam is proved on
//! the edge the new sewing gives them, from their exact surfaces
//! ([`tangent_all_along`]), so curved sheets are covered as flat ones are.

use std::collections::BTreeMap;

use super::p2::RadialGlue;
use crate::curve::curve::Curve;
use crate::error::EntityRef;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::ANG_TOL_RAD;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, PI};
use crate::query::tangent_edge::{tangent_all_along, Tangency};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p3::brep_copy_mapped;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{
    evaluate_binormal, get_or_create_uv_trim_curve, BinormalOptions,
};
use crate::topology::face::p2::upward_faceuse;
use crate::topology::proto_topology::p1::CopyBrepMap;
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

/// A seam of more than two sheets, measured at its middle.
struct Seam {
    /// The sheets that end there.
    sides: Vec<Side>,
    /// The middle.
    at: Point3,
    /// The pairs joined there ([`face_pair`]).
    joined: Vec<[FaceId; 2]>,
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
/// seams' first edges. A seam that cannot be measured ([`measured_seams`]) is left out.
///
/// # Errors
///
/// Those of [`measured_seams`].
pub fn parted_seams(k: &mut Kernel, b: &Brep, tolerance: f64) -> Result<Vec<PartedSeam>> {
    let mut parted = Vec::new();
    for seam in measured_seams(k, b, tolerance)? {
        // (one with a direction of no length says nothing)
        if let Ok(found) = parted_at(&seam) {
            parted.extend(found);
        }
    }
    Ok(parted)
}

/// Two sheets that run straightest on into each other at a seam of more than two.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StraightPair {
    /// The two, and where.
    pub join: JoinFirst,
    /// Whether they are joined there now.
    pub joined: bool,
}

/// At each seam of `b` more than two sheets end on, the pairs that run straightest on into each
/// other: the pair nearest to straight, then the nearest of those left, while two are left. The
/// choice is of directions alone, so it does not depend on the order of the sheets. Pairs equally
/// straight, to [`ANG_TOL_RAD`], as three sheets at 120 degrees, go by the direction halfway
/// between their two: the one pointing least along x, then y, then z. Seams that follow each other
/// on one line choose alike.
///
/// # Errors
///
/// Those of [`measured_seams`].
pub fn straightest_pairs(k: &mut Kernel, b: &Brep, tolerance: f64) -> Result<Vec<StraightPair>> {
    let mut pairs = Vec::new();
    for seam in measured_seams(k, b, tolerance)? {
        if let Ok(found) = straightest_at(&seam) {
            pairs.extend(found);
        }
    }
    Ok(pairs)
}

/// Every seam of `b` that more than two sheets end on, in the order of the seams' first edges.
/// Edges are on one curve where the edge gluing's own test finds them so, at `tolerance` or their
/// own tolerances. A seam a face meets twice is left out (its own sides say nothing of the
/// pairing), and so is one that cannot be measured.
///
/// # Errors
///
/// Those of the copy and of the topology queries; the kernel's cancelled status.
fn measured_seams(k: &mut Kernel, b: &Brep, tolerance: f64) -> Result<Vec<Seam>> {
    let seams = seams_by_vertices(b)?;
    if seams.is_empty() {
        return Ok(Vec::new());
    }
    let (mut c, map) = brep_copy_mapped(k, b)?;
    let mut measured = Vec::new();
    for edges in seams {
        let mut left = Vec::new();
        for e in edges {
            if let Some(EntityRef::Edge(ce)) = map.get_at(Some(EntityRef::Edge(e)))? {
                left.push((e, ce));
            }
        }
        // edges between the same vertices can lie on several curves (two halves of a circle)
        while let Some(&first) = left.first() {
            let (on, off) = match on_one_curve(k, &mut c, first, &left, tolerance) {
                Ok(split) => split,
                Err(err) if err.is_cancelled() => return Err(err),
                Err(_) => {
                    left.retain(|edge| *edge != first);
                    continue;
                }
            };
            left = off;
            match seam_at(k, b, &mut c, &map, &on) {
                Ok(seam) => measured.extend(seam),
                Err(err) if err.is_cancelled() => return Err(err),
                Err(_) => {}
            }
        }
    }
    Ok(measured)
}

/// An edge on a seam: its id in the body asked about, in the copy measured, and the parameter of
/// its curve at the seam's middle.
type OnSeam = (EdgeId, EdgeId, f64);

/// The edges of `left` on the curve of `first` (itself the first of them), and the others.
#[allow(clippy::type_complexity)]
fn on_one_curve(
    k: &mut Kernel,
    c: &mut Brep,
    first: (EdgeId, EdgeId),
    left: &[(EdgeId, EdgeId)],
    tolerance: f64,
) -> Result<(Vec<OnSeam>, Vec<(EdgeId, EdgeId)>)> {
    let middle = edge::interval(c, first.1)?.mid();
    let glue = RadialGlue::at(k, c, first.1, middle, tolerance)?;
    let mut on = vec![(first.0, first.1, middle)];
    let mut off = Vec::new();
    for &(e, ce) in left {
        if e == first.0 {
            continue;
        }
        match glue.coincident(k, c, (first.1, middle), ce)? {
            Some(t) => on.push((e, ce, t)),
            None => off.push((e, ce)),
        }
    }
    Ok((on, off))
}

/// The seam of the edges `on`; `None` for one a face meets twice, or of fewer than three sheets.
fn seam_at(
    k: &mut Kernel,
    b: &Brep,
    c: &mut Brep,
    map: &CopyBrepMap<EntityRef>,
    on: &[OnSeam],
) -> Result<Option<Seam>> {
    let mut sides: Vec<Side> = Vec::new();
    for (i, &(e, ce, t)) in on.iter().enumerate() {
        let faces = edge::faces(b, e, None)?;
        // a face that meets the curve twice: a periodic face closed there, or a sliver
        if edge::is_manifold(b, e)? && faces.len() != 2 {
            return Ok(None);
        }
        for face in faces {
            if sides.iter().any(|s| s.face == face) {
                return Ok(None);
            }
            let Some(EntityRef::Face(copy)) = map.get_at(Some(EntityRef::Face(face)))? else {
                return Err(SolidError::invalid_input(OP, "a face without a copy"));
            };
            let (into, normal) = leaving(k, c, ce, copy, t)?;
            sides.push(Side {
                face,
                edge: i,
                into,
                normal,
            });
        }
    }
    if sides.len() < 3 {
        return Ok(None);
    }
    let Some(&(_, first, t)) = on.first() else {
        return Ok(None);
    };
    let at = curve_of(c, first)?.evaluate_point(k, t)?;
    let mut joined = Vec::new();
    for &(e, _, _) in on {
        joined.extend(joined_faces(b, e)?);
    }
    Ok(Some(Seam { sides, at, joined }))
}

/// The parted pairs at `seam`.
fn parted_at(seam: &Seam) -> Result<Vec<PartedSeam>> {
    let Seam { sides, at, joined } = seam;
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
                    at: *at,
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

/// [`straightest_pairs`] at `seam`.
fn straightest_at(seam: &Seam) -> Result<Vec<StraightPair>> {
    /// Two of the sides left.
    struct Two<'a> {
        sides: [&'a Side; 2],
        /// The angle one turns by to run on into the other.
        bend: f64,
        /// The direction halfway between them; no length for two in line.
        halfway: Vec3,
    }
    let mut left: Vec<&Side> = seam.sides.iter().collect();
    let mut pairs = Vec::new();
    while left.len() > 1 {
        let mut twos = Vec::new();
        for (i, &x) in left.iter().enumerate() {
            for &y in left.iter().skip(i + 1) {
                twos.push(Two {
                    sides: [x, y],
                    bend: PI - x.into.angle_between(y.into)?,
                    halfway: x.into + y.into,
                });
            }
        }
        // each reading keeps all within the tolerance of the least, so that rounding, and with it
        // the order of the sides, does not choose between equals
        let readings: [fn(&Two) -> f64; 4] = [
            |two| two.bend,
            |two| two.halfway.x,
            |two| two.halfway.y,
            |two| two.halfway.z,
        ];
        for reading in readings {
            let least = twos.iter().map(reading).fold(f64::INFINITY, f64::min);
            twos.retain(|two| reading(two) - least <= ANG_TOL_RAD);
        }
        let Some(&Two { sides: [x, y], .. }) = twos.first() else {
            break;
        };
        left.retain(|side| !std::ptr::eq(*side, x) && !std::ptr::eq(*side, y));
        let faces = face_pair(x.face, y.face);
        pairs.push(StraightPair {
            join: JoinFirst { faces, at: seam.at },
            joined: seam.joined.contains(&faces),
        });
    }
    Ok(pairs)
}

/// The direction `face` leaves edge `e` in at parameter `t`, and its normal on its upper side.
fn leaving(k: &Kernel, b: &mut Brep, e: EdgeId, face: FaceId, t: f64) -> Result<(Vec3, Vec3)> {
    let up = upward_faceuse(b, face)?;
    for eu in edge::edgeuses(b, e, None, None)? {
        if up.is_some() && eu1::faceuse(b, eu)? == up {
            let at = evaluate_binormal(k, b, eu, t, true, &BinormalOptions::default())?;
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
