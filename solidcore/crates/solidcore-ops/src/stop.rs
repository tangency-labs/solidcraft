//! Walls stopped where they first run into bodies (a surface extrude To Next): the bodies in
//! the walls' way imprinted on them one by one, the pieces joined to the walls' start kept, and
//! each kept piece checked to lie on the start side of every edge a body cut.
//!
//! Each face and edge of the walls, and each edge of a body, is tagged before the imprints
//! ([`crate::provenance`]), and the kernel's edits carry the tags through: so after the imprints
//! each face says which face of the walls it is a piece of, and each edge whether a body cut it
//! (an edge new where the faces met, or a body's own edge). Ops sequences the kernel's calls (the
//! imprint, the record, the side of each cut edge a kept face lies on, proved by the kernel along
//! the whole edge, the faces taken out) and compares what they
//! return; it computes nothing itself.
//!
//! An extension of a surface up to a whole body ([`stop_extension`]) stops the same way: its start
//! is the surface it extends, and on past a cut edge is away from that surface.
//!
//! Upstream: none (a SolidCraft workflow over `SmApiBooleanWithOptions(SM_BO_IMPRINT)`,
//! `SmEdgeuse::EvaluateBinormal` and `SmBrep::RemoveFaces`).
//!
//! Deviations: none.

use std::collections::BTreeSet;

use cad_geom::disjoint::{join_least, root};
use cad_geom::support_plane::{even_points, WallFloor};
use cad_geom::vec_geom::Vec3Geom;
use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
use solidcore::query::api_queries::{
    edgeuse_binormal_away_from, unit_direction, vertex_match_tolerance,
};
use solidcore::query::tangent_edge::{side_along, SideAlong};
use solidcore::topology::edgeuse::p1 as eu1;
use solidcore::topology::{edge, face, EdgeId};
use solidcore::{EntityRef, Point3, Vec3};
use solidcore_record::brep::{Brep as Record, Surface};
use solidcore_record::Vec3 as RecordVec3;

use crate::body::Body;
use crate::boolean::{boolean, imprint, imprint_edges, intersect_copies, union_all, BooleanOp};
use crate::eval_curve::ExactCurve;
use crate::measure::{box_max_distance_to_point, points_meet};
use crate::order::{self, Order};
use crate::pick::{self, Miss};
use crate::provenance::{self, Carrier, Provenance, FIRST_ID};
use crate::session::with_body;
use crate::sweep::{extrude, Curve, DraftCorner};
use crate::trim::remove_faces;
use crate::{Error, Result};

/// The most bodies one [`stop_at_bodies`] cuts with.
pub const MAX_BODIES: usize = 10_000;

/// The most start points one [`stop_at_bodies`] takes.
pub const MAX_STARTS: usize = 100_000;

/// Where along each cut edge an extension's check ([`stop_extension`]) looks at the side a
/// kept piece lies on, as fractions of the edge's interval. To Next's check ([`stop_at_bodies`])
/// proves it over the whole edge instead.
const SIDE_SAMPLES: [f64; 7] = [0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875];

/// How far a kept piece may run on along the walls' direction across a cut edge: the cosine of
/// the binormal into it with that direction.
const ON_PAST: f64 = 1e-6;

/// [`ON_PAST`] the other way: a piece leads back toward the original surface across a cut edge
/// where the binormal into it has a part toward the surface below this ([`facing_back`]).
const BACK_PAST: f64 = -1e-6;

/// What a face or edge stands for through the imprints: for a face, the record faces of the
/// walls it is a piece of; for an edge, whether it is a body's own edge. An edge carrying none
/// is new: where a body's face met the walls. `far`: the edge is (a piece of) the far end of an
/// extension ([`far_and_starts`]).
#[derive(Clone, Debug, Default, PartialEq)]
struct Piece {
    faces: BTreeSet<usize>,
    body: bool,
    far: bool,
}

impl Piece {
    fn joined(&self, other: &Piece) -> Piece {
        Piece {
            faces: self.faces.union(&other.faces).copied().collect(),
            body: self.body || other.body,
            far: self.far || other.far,
        }
    }

    fn join(&self, with: Option<&Piece>) -> Piece {
        with.map_or_else(|| self.clone(), |w| self.joined(w))
    }
}

/// A split child, a merge's result and the entity a coincidence lands on each take the origins
/// of both: so an edge of the walls that a body's edge lies on is cut, as the body's edge is.
impl Provenance for Piece {
    const ID: u64 = FIRST_ID + 20;
    fn split(&self, child: Option<&Self>) -> Option<Self> {
        Some(self.join(child))
    }
    fn merge(&self, result: Option<&Self>) -> Option<Self> {
        Some(self.join(result))
    }
    fn coincident(&self, onto: Option<&Self>) -> Option<Self> {
        Some(self.join(onto))
    }
}

/// The walls [`stop_at_bodies`] kept: their record, and for each of its faces (in record order)
/// the record face of the walls it is a piece of.
#[derive(Clone, Debug)]
pub struct Stopped {
    /// The kept walls.
    pub record: Record,
    /// For each face of `record`, the face of the walls it is a piece of.
    pub from: Vec<usize>,
}

/// The walls of a surface extrude (`walls`, its record order `order`, swept along the
/// direction `along`, of any length) cut where they first run into `bodies`: each body's faces
/// exactly as they are, bounded where they end and never extended (the kernel's imprint of each body in turn).
/// The pieces kept are those joined to the walls' start without crossing an edge a body cut:
/// `starts` are corners of the walls at their start, one on each chain, matched to the vertices
/// within ten times the largest tolerance (the record's, an edge's, or 1e-9 of the walls' size).
///
/// Each kept piece must lie on the start side of every cut edge bounding it: the kernel's
/// binormal of the edge use, into the piece, never runs on with `along`, proved over the whole
/// edge (the kernel's `side_along`, never at sample points). A piece that runs on past a body beside it (a body covering only part of a wall, the
/// wall running past its side) is refused: keeping it would keep wall above that body.
///
/// `None` when no body cut the walls. The bodies and the walls are unchanged.
///
/// # Errors
/// - [`Error::Argument`]: no start, more than [`MAX_STARTS`] starts or [`MAX_BODIES`] bodies, a
///   coordinate that is not finite, or an `along` of no length;
/// - [`Error::Unsupported`]: a kept piece that runs on past the side of a body in its way, or one
///   whose side of a cut edge is not proved;
/// - [`Error::Internal`]: a piece that comes from no face of the walls, or no piece holding a
///   start;
/// - the kernel's errors (those of [`imprint`] and [`remove_faces`] too).
pub fn stop_at_bodies(
    walls: &Body,
    order: &Order,
    bodies: &[&Body],
    starts: &[[f64; 3]],
    along: [f64; 3],
) -> Result<Option<Stopped>> {
    let finite = |p: &[f64; 3]| p.iter().all(|x| x.is_finite());
    if starts.is_empty()
        || starts.len() > MAX_STARTS
        || bodies.len() > MAX_BODIES
        || !starts.iter().all(finite)
        || !finite(&along)
    {
        return Err(Error::Argument);
    }
    let along =
        unit_direction(Vec3::new(along[0], along[1], along[2])).map_err(|_| Error::Argument)?;
    provenance::take::<Piece>()?;
    let (cur, mapped) = walls.copy_with_order(order)?;
    tag(&cur, &mapped, &[])?;
    let Some(cur) = imprinted(cur, bodies)? else {
        return Ok(None);
    };
    let (record, rorder) = cur.to_record()?;
    let Edges { cut, .. } = Edges::of(&cur, &rorder);
    // The kernel edges a body cut.
    let cut_edges: Vec<EdgeId> = rorder
        .edges
        .iter()
        .zip(&cut)
        .filter(|(_, c)| **c)
        .map(|(e, _)| *e)
        .collect();
    let kept = kept_regions(&cur, &record, &cut, starts)?;
    runs_on_past(&cur, &rorder, &listed(&kept, true), &cut_edges, along)?;
    taken(cur, &rorder, &kept).map(Some)
}

/// A surface's extension `long` (its record order `order`), which runs on past the edges it was
/// extended across, cut where it first runs into `body`: the body's faces exactly as they are,
/// bounded where they end and never extended (the kernel's imprint). `original` is the surface
/// before it was extended, and `inside` points inside its faces: the pieces kept are those
/// joined to them without crossing an edge the body cut. `moved` are the edges of `long` (by its
/// record order) the caller knows to be edges of `original` moved out, none where it can't tell.
///
/// `None` when part of the extension never meets the body: its far end (a boundary edge of
/// `long` that continues none of `original`'s, or one of `moved`) is joined to the surface, or the
/// body cuts nothing.
///
/// Each kept piece must lie on the surface's side of every cut edge bounding it: the kernel's
/// binormal of the edge use, into the piece, never leads away from the original surface's point
/// nearest the edge there (sampled along the edge). A piece that runs on past a side of the body
/// is refused, as [`stop_at_bodies`] refuses it, and so is a body that cuts the original surface
/// itself. The bodies are unchanged.
/// With one extended start edge and a far boundary, every discarded component must reach that
/// boundary without crossing the kept surface: the surface must not go around a bounded
/// contact and continue behind it, even where a fold turns its binormal toward the start.
///
/// # Errors
/// - [`Error::Argument`]: no point inside, more than [`MAX_STARTS`] of them, or a coordinate that
///   is not finite;
/// - [`Error::Unsupported`]: a kept piece that runs on past the side of the body, a body that
///   cuts the original surface, or a point equally near two pieces;
/// - [`Error::Internal`]: a piece that comes from no face of the extension, or a point inside
///   that is on no piece;
/// - the kernel's errors (those of [`imprint`] and [`remove_faces`] too).
pub fn stop_extension(
    long: &Body,
    order: &Order,
    moved: &BTreeSet<usize>,
    original: &Body,
    inside: &[[f64; 3]],
    body: &Body,
) -> Result<Option<Stopped>> {
    if inside.is_empty()
        || inside.len() > MAX_STARTS
        || !inside.iter().flatten().all(|x| x.is_finite())
    {
        return Err(Error::Argument);
    }
    let (before, border) = original.to_record()?;
    let (lo, hi) = original.bounds()?;
    let accept = vertex_match_tolerance(
        largest_tolerance(&before),
        box_max_distance_to_point(lo, hi, lo)?,
    );
    provenance::take::<Piece>()?;
    let (cur, mapped) = long.copy_with_order(order)?;
    let moved = moved
        .iter()
        .map(|&e| order::edge(&mapped, e))
        .collect::<Result<Vec<_>>>()?;
    let (far, starts) = far_and_starts(&cur, &mapped, &moved, original, &before, &border, accept)?;
    tag(&cur, &mapped, &far)?;
    let Some(cur) = imprinted(cur, &[body])? else {
        return Ok(None);
    };
    let (record, rorder) = cur.to_record()?;
    let Edges { cut, far } = Edges::of(&cur, &rorder);
    let cuts = cut_samples(&cur, &record, &rorder, &cut, original, &border, accept)?;
    let kept = regions_at(&cur, &record, &rorder, &cut, inside, accept)?;
    let reached = record.edges.iter().zip(&far).any(|(edge, far)| {
        *far && edge
            .uses
            .iter()
            .any(|u| kept.get(u.face as usize).copied().unwrap_or(false))
    });
    if reached {
        return Ok(None);
    }
    // A single growth front has one discarded tail. With opposing growth fronts a
    // discarded band between them can instead be a valid stop for both fronts.
    if starts.all.len() == 1 && far.iter().any(|f| *f) {
        runs_around(&record, &kept, &cut, &far)?;
    }
    let feet = face_cut_feet(
        &cur,
        &record,
        &rorder,
        &listed(&kept, true),
        &cuts,
        &starts,
        original,
        &border,
    )?;
    runs_away(&cur, &feet)?;
    taken(cur, &rorder, &kept).map(Some)
}

/// The most faces of a body [`faces_met_first`] reports.
pub const MAX_MET_FACES: usize = 1_000;

/// How many points along each edge met first [`faces_met_first`] gives.
const MET_POINTS: usize = SIDE_SAMPLES.len();

/// A face of a body that an extension meets first ([`faces_met_first`]).
#[derive(Clone, Debug, PartialEq)]
pub struct MetFirst {
    /// The face, in the body's record order.
    pub face: usize,
    /// Points along the edges where the extension meets it first ([`MET_POINTS`] on each, inside
    /// the edge): where a cut that stops the extension on this face must end.
    pub points: Vec<[f64; 3]>,
}

/// The record faces of `body` (in its record order `body_order`) that the extension `long` (its
/// record order `order`) of the surface `original` first meets: the body imprinted on the
/// extension (the kernel's imprint, every edge it places counted, so a sheet that ends inside the
/// extension and cuts it only along a slit is met too: [`imprint_edges`]), the pieces joined to
/// `inside` kept, and of the edges the body placed that bound a kept piece, those the piece lies
/// before somewhere: the kernel's binormal of an edge use on the piece, into it, leads back toward
/// the original surface's point nearest the edge by more than [`ON_PAST`] at a sample
/// ([`facing_back`]). Each such edge lies on a face of the body (the kernel's classification of
/// its middle, [`Body::face_at`]): those faces, least first, each with points along its edges.
///
/// A side of the body the extension runs along (the binormal square to the way back) and its far
/// side (the piece runs on past it) are not met first; a closed edge round a post is, by its near
/// half. Where the body is smaller than the extension, so that [`stop_extension`] finds part of
/// it that never meets the body, these are the faces whose surfaces, extended, may stop the rest;
/// the caller cuts with them and checks that the cut ends on the points given.
///
/// Empty where the body places nothing on the extension, or nothing it meets from in front.
///
/// # Errors
/// - [`Error::Argument`]: no point inside, more than [`MAX_STARTS`] of them, or a coordinate that
///   is not finite;
/// - [`Error::Unsupported`]: a body that cuts the original surface itself, a point inside equally
///   near two pieces, or more than [`MAX_MET_FACES`] faces met first;
/// - [`Error::Internal`]: a point inside that is on no piece;
/// - the kernel's errors (those of [`imprint_edges`] too).
pub fn faces_met_first(
    long: &Body,
    order: &Order,
    original: &Body,
    inside: &[[f64; 3]],
    body: &Body,
    body_order: &Order,
) -> Result<Vec<MetFirst>> {
    if inside.is_empty()
        || inside.len() > MAX_STARTS
        || !inside.iter().flatten().all(|x| x.is_finite())
    {
        return Err(Error::Argument);
    }
    let (before, border) = original.to_record()?;
    let (lo, hi) = original.bounds()?;
    let accept = vertex_match_tolerance(
        largest_tolerance(&before),
        box_max_distance_to_point(lo, hi, lo)?,
    );
    provenance::take::<Piece>()?;
    let (cur, mapped) = long.copy_with_order(order)?;
    let (far, starts) = far_and_starts(&cur, &mapped, &[], original, &before, &border, accept)?;
    tag(&cur, &mapped, &far)?;
    let Some(cur) = imprinted_by(cur, &[body], imprint_edges)? else {
        return Ok(Vec::new());
    };
    let (record, rorder) = cur.to_record()?;
    let Edges { cut, .. } = Edges::of(&cur, &rorder);
    let cuts = cut_samples(&cur, &record, &rorder, &cut, original, &border, accept)?;
    let kept = regions_at(&cur, &record, &rorder, &cut, inside, accept)?;
    let feet = face_cut_feet(
        &cur,
        &record,
        &rorder,
        &listed(&kept, true),
        &cuts,
        &starts,
        original,
        &border,
    )?;
    let front = facing_back(&cur, &feet)?;
    // An imprinted edge lies on the body's face within its own tolerance.
    let (clo, chi) = cur.bounds()?;
    let reach = vertex_match_tolerance(
        largest_tolerance(&record),
        box_max_distance_to_point(clo, chi, clo)?,
    );
    let mut met: Vec<MetFirst> = Vec::new();
    for e in front {
        let Some(i) = rorder.edges.iter().position(|x| *x == e) else {
            continue;
        };
        let middle = cur.edge_middle(&rorder, i)?;
        let Some(face) = body.face_at(body_order, middle, reach)? else {
            continue;
        };
        let points = cur.edge_points(&rorder, i, MET_POINTS)?;
        if let Some(m) = met.iter_mut().find(|m| m.face == face) {
            m.points.extend(points);
        } else if met.len() >= MAX_MET_FACES {
            return Err(Error::Unsupported(
                "the extension meets too many faces of the body first",
            ));
        } else {
            met.push(MetFirst { face, points });
        }
    }
    met.sort_by_key(|m| m.face);
    Ok(met)
}

/// Whether `body` cuts strictly into the interior of a face of `surface` (in its record order
/// `order`): `body` is imprinted on a copy of `surface` ([`imprint_edges`]), and any edge placed
/// by `body` whose midpoint lies off every existing edge of `surface` (within tolerance) means
/// `surface` runs through `body` rather than ending on it. Both bodies are unchanged.
///
/// # Errors
/// Those of [`imprint_edges`] and the kernel's edge queries.
pub fn crosses_body_interior(surface: &Body, order: &Order, body: &Body) -> Result<bool> {
    provenance::take::<Piece>()?;
    let (cur, mapped) = surface.copy_with_order(order)?;
    tag(&cur, &mapped, &[])?;
    let Some(cur) = imprinted_by(cur, &[body], imprint_edges)? else {
        return Ok(false);
    };
    let (record, rorder) = cur.to_record()?;
    let Edges { cut, .. } = Edges::of(&cur, &rorder);
    let (lo, hi) = cur.bounds()?;
    let accept = vertex_match_tolerance(
        largest_tolerance(&record),
        box_max_distance_to_point(lo, hi, lo)?,
    );
    let existing: Vec<usize> = (0..order.edges.len()).collect();
    for (i, &is_cut) in cut.iter().enumerate() {
        if !is_cut {
            continue;
        }
        let mid = cur.edge_middle(&rorder, i)?;
        let on_existing = !existing.is_empty()
            && surface
                .closest_to_point(order, &[], &existing, mid)?
                .is_some_and(|n| n.distance <= accept);
        if !on_existing {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The edges the body cut (`feet`, each kept face's cut edges with the original surface's start
/// points nearest them) that bound a kept face from in front somewhere: the kernel's binormal of
/// an edge use on the face, pointing into it, leads back toward the start edge's point nearest the
/// cut by more than [`ON_PAST`] at a sample ([`faces_met_first`]). Each use on the face is looked
/// at (a slit has one on either side), the same-oriented ones where the face has any, else every
/// one.
///
/// # Errors
/// The kernel's, for a sample it cannot evaluate.
fn facing_back(cur: &Body, feet: &[FaceFeet]) -> Result<Vec<EdgeId>> {
    with_body("faces_met_first", cur, |k, b| {
        let mut out: Vec<EdgeId> = Vec::new();
        for &(f, e, ref at) in feet {
            if out.contains(&e) {
                continue;
            }
            let mut on_face = Vec::new();
            for eu in edge::edgeuses(b, e, None, None)? {
                if eu1::face(b, eu)? == Some(f) {
                    on_face.push((eu, eu1::orientation(b, eu)? == OrientType::Same));
                }
            }
            let any_same = on_face.iter().any(|(_, same)| *same);
            let mut back = false;
            for (eu, same) in on_face {
                if any_same && !same {
                    continue;
                }
                for (s, foot) in SIDE_SAMPLES.into_iter().zip(at) {
                    let Some([x, y, z]) = *foot else {
                        continue;
                    };
                    let Some(part) = edgeuse_binormal_away_from(k, b, eu, s, Point3::new(x, y, z))?
                    else {
                        continue;
                    };
                    back |= part < BACK_PAST;
                }
            }
            if back {
                out.push(e);
            }
        }
        Ok(Ok(out))
    })?
}

/// The largest tolerance in `record`: its own or an edge's.
fn largest_tolerance(record: &Record) -> f64 {
    record
        .edges
        .iter()
        .map(|e| e.tolerance)
        .fold(record.tolerance, f64::max)
}

/// The positions in `flags` that hold `want`.
fn listed(flags: &[bool], want: bool) -> Vec<usize> {
    flags
        .iter()
        .enumerate()
        .filter(|(_, f)| **f == want)
        .map(|(i, _)| i)
        .collect()
}

/// The open boundary edges of `original` that an extension `long` left from: those no longer
/// lying on any open boundary edge of `long` (in natural mode they moved out; in law mode they
/// became sewn interior edges), both overall and per face of `long` (indexed by `mapped`).
struct Starts {
    all: Vec<usize>,
    by_long_face: Vec<Vec<usize>>,
}

/// The far end of an extension `long` (in order `mapped`) of `original` (record `before`, order
/// `border`) and the boundary edges of `original` that were extended ([`Starts`]).
///
/// The far end is the boundary edges of `long` that the middle of no boundary edge of `original`
/// lies on (within `accept`), less the sides. An edge `original` keeps, lengthened or not, holds
/// that middle.
///
/// A side runs out from a corner of `original`'s boundary to the far end: a law strip's end
/// ruling, or a natural extension's side run square to its edge, neither holding a middle. So an
/// edge through a corner is a side when one of its ends is a vertex of an edge that is plainly
/// far, through no middle and no corner. Elsewhere it stays far: the far meridian of a sphere's
/// lune runs from pole to pole, and a cone patch's far ruling leaves its apex for the continued
/// rim, which holds a middle.
///
/// An edge the caller knows was moved out (`moved`) is plainly far whatever it runs through: a side
/// that ends on the side beside it can end on that side's middle, or at its other corner.
fn far_and_starts(
    long: &Body,
    mapped: &Order,
    moved: &[EdgeId],
    original: &Body,
    before: &Record,
    border: &Order,
    accept: f64,
) -> Result<(Vec<EdgeId>, Starts)> {
    let mut orig_open: Vec<(usize, [f64; 3])> = Vec::new();
    let mut corners: Vec<[f64; 3]> = Vec::new();
    for (i, e) in before.edges.iter().enumerate() {
        if e.uses.len() == 1 {
            orig_open.push((i, original.edge_middle(border, i)?));
            for v in e.vertices {
                if let Some(p) = before.vertices.get(v as usize).map(|x| x.point) {
                    if !corners.contains(&p) {
                        corners.push(p);
                    }
                }
            }
        }
    }
    let (record, order) = long.to_record()?;
    let long_open: Vec<usize> = record
        .edges
        .iter()
        .enumerate()
        .filter_map(|(i, e)| (e.uses.len() == 1).then_some(i))
        .collect();
    let on_long_edge = |i: usize, p: [f64; 3]| -> Result<bool> {
        let nearest = long.edge_closest_point(&order, i, p)?;
        Ok(nearest.is_some_and(|n| n.distance <= accept))
    };
    let on = |i: usize, points: &[[f64; 3]]| -> Result<bool> {
        for &m in points {
            if on_long_edge(i, m)? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let mut orig_kept = vec![false; orig_open.len()];
    // The boundary edges moved or holding no middle, each with whether it may be a side for passing
    // through a corner.
    let mut open = Vec::new();
    for &i in &long_open {
        // An edge moved out keeps none of the original's, also where it ends on a middle.
        if moved.contains(&order::edge(&order, i)?) {
            let vertices = record.edges.get(i).map_or([0, 0], |e| e.vertices);
            open.push((i, vertices, false));
            continue;
        }
        let mut holds_middle = false;
        for (slot, &(_, m)) in orig_kept.iter_mut().zip(&orig_open) {
            if on_long_edge(i, m)? {
                *slot = true;
                holds_middle = true;
            }
        }
        if !holds_middle {
            let vertices = record.edges.get(i).map_or([0, 0], |e| e.vertices);
            open.push((i, vertices, on(i, &corners)?));
        }
    }
    let plainly: Vec<u32> = open
        .iter()
        .filter(|(_, _, corner)| !corner)
        .flat_map(|(_, v, _)| *v)
        .collect();
    let mut far = Vec::new();
    for (i, vertices, corner) in open {
        let side = corner && vertices.iter().any(|v| plainly.contains(v));
        if !side {
            far.push(order::edge(&order, i)?);
        }
    }
    // Original boundary edges whose midpoint is no longer on any open boundary edge of `long` are
    // the edges that were extended; map each face of `long` (in `mapped` order) to the extended
    // edges lying on it so unrelated parts of `original` (such as a hooked arm) never pull the
    // reference foot away from the extended edge.
    let extended: Vec<(usize, [f64; 3])> = orig_open
        .into_iter()
        .zip(orig_kept)
        .filter_map(|(item, kept)| (!kept).then_some(item))
        .collect();
    let mut by_long_face = vec![Vec::new(); mapped.faces.len()];
    for (g, slot) in by_long_face.iter_mut().enumerate() {
        for &(ei, mid) in &extended {
            if long
                .closest_to_point(mapped, &[g], &[], mid)?
                .is_some_and(|n| n.distance <= accept)
            {
                slot.push(ei);
            }
        }
    }
    let starts = Starts {
        all: extended.into_iter().map(|(ei, _)| ei).collect(),
        by_long_face,
    };
    Ok((far, starts))
}

/// Tags the faces and edges of `cur` (in the record order `mapped`) before the imprints, the
/// edges `far` as the far end.
fn tag(cur: &Body, mapped: &Order, far: &[EdgeId]) -> Result<()> {
    let mut b = cur.lock();
    for (i, &f) in mapped.faces.iter().enumerate() {
        let piece = Piece {
            faces: BTreeSet::from([i]),
            ..Piece::default()
        };
        provenance::attach(&mut b, EntityRef::Face(f), piece)?;
    }
    for &e in &mapped.edges {
        let piece = Piece {
            far: far.contains(&e),
            ..Piece::default()
        };
        provenance::attach(&mut b, EntityRef::Edge(e), piece)?;
    }
    Ok(())
}

/// `cur` with each of `bodies` imprinted on it in turn, or `None` when none cut it.
fn imprinted(cur: Body, bodies: &[&Body]) -> Result<Option<Body>> {
    imprinted_by(cur, bodies, imprint)
}

/// [`imprinted`] by `how` (an imprint and whether it changed `cur`), or `None` when it changed
/// nothing.
fn imprinted_by(
    mut cur: Body,
    bodies: &[&Body],
    how: fn(Body, Body) -> Result<(Body, bool)>,
) -> Result<Option<Body>> {
    let mut met = false;
    for body in bodies {
        let tool = body.copy()?;
        {
            let mut t = tool.lock();
            for e in t.edge_list().to_vec() {
                let piece = Piece {
                    body: true,
                    ..Piece::default()
                };
                provenance::attach(&mut t, EntityRef::Edge(e), piece)?;
            }
        }
        let (next, changed) = how(cur, tool)?;
        cur = next;
        met |= changed;
    }
    Ok(met.then_some(cur))
}

/// What the record edges of the imprinted walls are, by their tags.
struct Edges {
    /// A body cut it.
    cut: Vec<bool>,
    /// It is (a piece of) the far end.
    far: Vec<bool>,
}

impl Edges {
    fn of(cur: &Body, rorder: &Order) -> Edges {
        let b = cur.lock();
        let (cut, far) = rorder
            .edges
            .iter()
            .map(
                |&e| match provenance::read::<Piece>(&b, EntityRef::Edge(e)) {
                    Some(p) => (p.body, p.far),
                    None => (true, false),
                },
            )
            .unzip();
        Edges { cut, far }
    }
}

/// The pieces `kept` of the imprinted walls `cur` (order `rorder`) alone, each with the face of
/// the walls it is a piece of.
fn taken(cur: Body, rorder: &Order, kept: &[bool]) -> Result<Stopped> {
    let dropped = listed(kept, false);
    let left = if dropped.is_empty() {
        cur
    } else {
        remove_faces(&cur, rorder, &dropped)?
    };
    let (record, lorder) = left.to_record()?;
    let from = {
        let b = left.lock();
        lorder
            .faces
            .iter()
            .map(|&f| {
                provenance::read::<Piece>(&b, EntityRef::Face(f))
                    .and_then(|p| p.faces.first().copied())
            })
            .collect::<Option<Vec<usize>>>()
    };
    let from = from.ok_or_else(|| {
        Error::Internal("stop_at_bodies: a piece comes from no face of the walls".into())
    })?;
    Ok(Stopped { record, from })
}

/// Which record faces of the imprinted walls `cur` (record `record`, the edges a body cut
/// `cut`) are kept: the regions, faces joined across edges no body cut, that hold a vertex at
/// one of `starts`.
fn kept_regions(
    cur: &Body,
    record: &Record,
    cut: &[bool],
    starts: &[[f64; 3]],
) -> Result<Vec<bool>> {
    let mut parent = joined(record, cut);
    let (lo, hi) = cur.bounds()?;
    let size = box_max_distance_to_point(lo, hi, lo)?;
    let accept = vertex_match_tolerance(largest_tolerance(record), size);
    let mut at_start = Vec::new();
    for v in &record.vertices {
        let mut at = false;
        for s in starts {
            if points_meet(v.point, *s, accept)? {
                at = true;
                break;
            }
        }
        at_start.push(at);
    }
    let mut wanted = BTreeSet::new();
    for edge in &record.edges {
        if edge
            .vertices
            .iter()
            .any(|v| at_start.get(*v as usize).copied().unwrap_or(false))
        {
            wanted.extend(edge.uses.iter().map(|u| root(&mut parent, u.face as usize)));
        }
    }
    if wanted.is_empty() {
        return Err(Error::Internal(
            "stop_at_bodies: no piece of the walls holds their start".into(),
        ));
    }
    Ok((0..parent.len())
        .map(|f| wanted.contains(&root(&mut parent, f)))
        .collect())
}

/// The regions of a record's faces, joined across the edges no body cut (`cut`), as chains for
/// [`root`].
fn joined(record: &Record, cut: &[bool]) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..record.faces.len()).collect();
    for (e, edge) in record.edges.iter().enumerate() {
        if cut.get(e).copied().unwrap_or(true) {
            continue;
        }
        let faces: Vec<usize> = edge.uses.iter().map(|u| u.face as usize).collect();
        for pair in faces.windows(2) {
            let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
                continue;
            };
            join_least(&mut parent, a, b);
        }
    }
    parent
}

/// Which record faces of the imprinted extension `cur` (record `record`, order `rorder`, the edges
/// the body cut `cut`) are kept: the regions that hold a face one of the points `inside` lies on,
/// within `accept`.
fn regions_at(
    cur: &Body,
    record: &Record,
    rorder: &Order,
    cut: &[bool],
    inside: &[[f64; 3]],
    accept: f64,
) -> Result<Vec<bool>> {
    let picked = pick::faces(cur, inside, accept)?.map_err(|m| match m {
        Miss::None(_) => Error::Internal(
            "stop_extension: a point inside the surface is on no piece of its extension".into(),
        ),
        Miss::Ambiguous(_) => Error::Unsupported(
            "a point inside the surface is as near one piece of its extension as another",
        ),
    })?;
    let native = cur.lock().face_list().to_vec();
    let mut parent = joined(record, cut);
    let mut wanted = BTreeSet::new();
    for i in picked {
        let at = native
            .get(i)
            .and_then(|f| rorder.faces.iter().position(|r| r == f))
            .ok_or_else(|| {
                Error::Internal("stop_extension: a picked piece is not in the record".into())
            })?;
        wanted.insert(root(&mut parent, at));
    }
    Ok((0..parent.len())
        .map(|f| wanted.contains(&root(&mut parent, f)))
        .collect())
}

/// For one growth front with a far boundary, a discarded region must lead to that boundary
/// without passing through the kept surface.
/// Otherwise the surface goes around a bounded contact with the body and continues behind it.
/// Join discarded faces across cut edges too: several contacts beyond a complete stop may
/// divide the discarded tail, and all of those pieces still lead to the far end.
///
/// This is a topological check. A chord back to the start cannot identify the far side of a
/// contact when the surface folds back toward its start.
fn runs_around(record: &Record, kept: &[bool], cut: &[bool], far: &[bool]) -> Result<()> {
    let touches_kept: Vec<bool> = record
        .edges
        .iter()
        .map(|e| {
            e.uses
                .iter()
                .any(|u| kept.get(u.face as usize).copied().unwrap_or(false))
        })
        .collect();
    let mut parent = joined(record, &touches_kept);
    let mut tails = BTreeSet::new();
    for (edge, far) in record.edges.iter().zip(far) {
        if *far {
            for u in &edge.uses {
                tails.insert(root(&mut parent, u.face as usize));
            }
        }
    }
    for (i, edge) in record.edges.iter().enumerate() {
        if !(cut.get(i).copied().unwrap_or(false) && touches_kept.get(i).copied().unwrap_or(false))
        {
            continue;
        }
        for u in &edge.uses {
            let f = u.face as usize;
            if !kept.get(f).copied().unwrap_or(false) && !tails.contains(&root(&mut parent, f)) {
                return Err(Error::Unsupported(
                    "part of the extension runs on past the side of the body it would stop at",
                ));
            }
        }
    }
    Ok(())
}

/// Samples along one cut edge: its record index, kernel edge id, and at each of [`SIDE_SAMPLES`]
/// `Some((sample_point, nearest_on_original))` when the sample is off `original`, or `None` when
/// the sample lies on `original`'s boundary.
struct CutEdge {
    index: usize,
    edge: EdgeId,
    samples: Vec<Option<([f64; 3], [f64; 3])>>,
}

/// Foot points on `original` for each sample of a cut edge (`None` for samples on `original`).
type SampleFeet = Vec<Option<[f64; 3]>>;

/// One `(kept_face, cut_edge)` pair with the start-edge foot nearest each sample ([`face_cut_feet`]).
type FaceFeet = (solidcore::topology::FaceId, EdgeId, SampleFeet);

/// For each kernel edge the body cut (`cut`, of the imprinted extension `cur`), samples
/// [`SIDE_SAMPLES`] along it and verifies none cuts through `original` itself (a cut through
/// `original` is refused: the surface already meets the body there).
fn cut_samples(
    cur: &Body,
    record: &Record,
    rorder: &Order,
    cut: &[bool],
    original: &Body,
    border: &Order,
    accept: f64,
) -> Result<Vec<CutEdge>> {
    let faces: Vec<usize> = (0..border.faces.len()).collect();
    let mut out = Vec::new();
    for (i, edge) in record.edges.iter().enumerate() {
        if !cut.get(i).copied().unwrap_or(true) {
            continue;
        }
        let mut samples = Vec::with_capacity(SIDE_SAMPLES.len());
        for p in cur.edge_points(rorder, i, SIDE_SAMPLES.len())? {
            let nearest = original.closest_to_point(border, &faces, &[], p)?;
            let Some(nearest) = nearest else {
                return Err(Error::Internal(
                    "stop_extension: no point of the surface is nearest its extension's cut".into(),
                ));
            };
            let on = nearest.distance <= accept;
            if on && edge.uses.len() > 1 {
                return Err(Error::Unsupported(
                    "the surface already meets the body it would extend up to",
                ));
            }
            samples.push((!on).then_some((p, nearest.to)));
        }
        out.push(CutEdge {
            index: i,
            edge: order::edge(rorder, i)?,
            samples,
        });
    }
    Ok(out)
}

/// For every `(kept_face, cut_edge)` pair on `cur`, computes the point nearest each cut sample on
/// the extended start edge(s) of `original` that `kept_face` grew from (falling back to all
/// extended edges of `original`, and then to all faces of `original` if none were found).
#[allow(clippy::too_many_arguments)]
fn face_cut_feet(
    cur: &Body,
    record: &Record,
    order: &Order,
    kept: &[usize],
    cuts: &[CutEdge],
    starts: &Starts,
    original: &Body,
    border: &Order,
) -> Result<Vec<FaceFeet>> {
    // Map each kept record face to its kernel FaceId and its start edges on `original`.
    let mut kept_starts: Vec<(usize, solidcore::topology::FaceId, Vec<usize>)> =
        Vec::with_capacity(kept.len());
    {
        let b = cur.lock();
        for &fi in kept {
            let fid = order::face(order, fi)?;
            let mut edges = BTreeSet::new();
            if let Some(piece) = provenance::read::<Piece>(&b, EntityRef::Face(fid)) {
                for &g in &piece.faces {
                    if let Some(list) = starts.by_long_face.get(g) {
                        edges.extend(list.iter().copied());
                    }
                }
            }
            let list: Vec<usize> = if edges.is_empty() {
                starts.all.clone()
            } else {
                edges.into_iter().collect()
            };
            kept_starts.push((fi, fid, list));
        }
    }
    // Cache `(start_edges, cut_edge_index)` -> feet so shared faces or repeated calls never
    // re-solve the same closest-point query.
    let mut cache: std::collections::BTreeMap<(Vec<usize>, usize), SampleFeet> =
        std::collections::BTreeMap::new();
    let mut out = Vec::new();
    for (fi, fid, start_edges) in kept_starts {
        for c in cuts {
            let on_face = record
                .edges
                .get(c.index)
                .is_some_and(|e| e.uses.iter().any(|u| u.face as usize == fi));
            if !on_face {
                continue;
            }
            let key = (start_edges.clone(), c.index);
            let feet = if let Some(hit) = cache.get(&key) {
                hit.clone()
            } else {
                let mut computed = Vec::with_capacity(c.samples.len());
                for sample in &c.samples {
                    let Some((p, fallback)) = *sample else {
                        computed.push(None);
                        continue;
                    };
                    if start_edges.is_empty() {
                        computed.push(Some(fallback));
                    } else {
                        let nearest = original.closest_to_point(border, &[], &start_edges, p)?;
                        computed.push(Some(nearest.map_or(fallback, |n| n.to)));
                    }
                }
                cache.insert(key, computed.clone());
                computed
            };
            out.push((fid, c.edge, feet));
        }
    }
    Ok(out)
}

/// Refuses a kept face of `cur` that runs on away from its extended start edge across one of the
/// edges the body cut (`feet`): there the kernel's binormal of an edge use on the face, pointing
/// into the face, leads away from the start edge's nearest point. Every edge use of the edge on the
/// face is checked (a slit imprinted by a fin ending inside the face has one on either side). A
/// sample on the original surface decides nothing.
///
/// # Errors
/// The kernel's, for a sample it cannot evaluate: the side there is not known.
fn runs_away(cur: &Body, feet: &[FaceFeet]) -> Result<()> {
    with_body("stop_extension", cur, |k, b| {
        for &(f, e, ref at) in feet {
            for eu in edge::edgeuses(b, e, None, None)? {
                if eu1::face(b, eu)? != Some(f) {
                    continue;
                }
                for (s, foot) in SIDE_SAMPLES.into_iter().zip(at) {
                    let Some([x, y, z]) = *foot else {
                        continue;
                    };
                    let foot = Point3::new(x, y, z);
                    let Some(part) = edgeuse_binormal_away_from(k, b, eu, s, foot)? else {
                        continue;
                    };
                    if part > ON_PAST {
                        return Ok(Err(Error::Unsupported(
                            "part of the extension runs on past the side of the body it would stop at",
                        )));
                    }
                }
            }
        }
        Ok(Ok(()))
    })?
}

/// Refuses a kept face (record faces `kept` of `cur`, order `order`) that runs on with `along`
/// across one of the edges a body cut (`cut`): the kernel's binormal of an edge use on the face,
/// pointing into the face, has a part along `along` over [`ON_PAST`] somewhere on the edge. Every
/// edge use of the edge on the face is checked (a slit imprinted by a fin ending inside the face
/// has one on either side). That is proved over the whole edge, never sampled (the kernel's
/// `side_along`): an edge it cannot place on either side is refused too, as not proved.
fn runs_on_past(
    cur: &Body,
    order: &Order,
    kept: &[usize],
    cut: &[EdgeId],
    along: Vec3,
) -> Result<()> {
    let faces = kept
        .iter()
        .map(|&f| order::face(order, f))
        .collect::<Result<Vec<_>>>()?;
    with_body("stop_at_bodies", cur, |k, b| {
        for &f in &faces {
            for e in face::edges(b, f, None, false, None)? {
                if !cut.contains(&e) {
                    continue;
                }
                for eu in edge::edgeuses(b, e, None, None)? {
                    if eu1::face(b, eu)? != Some(f) {
                        continue;
                    }
                    match side_along(k, b, eu, along, ON_PAST)? {
                        SideAlong::Within => {}
                        SideAlong::RunsOn { .. } => {
                            return Ok(Err(Error::Unsupported(
                                "part of a wall runs on past the side of a body in its way (the body covers only part of the wall)",
                            )));
                        }
                        SideAlong::Undecided { .. } => {
                            return Ok(Err(Error::Unsupported(
                                "which side of a body part of a wall lies on is not proved along the edge where they meet",
                            )));
                        }
                    }
                }
            }
        }
        Ok(Ok(()))
    })?
}

/// How far a face's outward normal may be off the extrude's direction, or square to it, and
/// still count as square or along (radians): a prism's cap is a plane whose normal the kernel
/// gives to rounding.
const CAP_ANGLE: f64 = 1e-7;

/// The least normal angle a face may have and still face back along the extrude (a start cap).
const START_CAP_ANGLE: f64 = std::f64::consts::PI - CAP_ANGLE;

/// The largest normal angle a face may have and still turn the extrude back, not let it past.
const BLOCKING_ANGLE: f64 = std::f64::consts::FRAC_PI_2 + CAP_ANGLE;

/// What a face of a To Next prism ([`extrude_to_next`]) stands for through the booleans: the
/// record faces of the prism it is a piece of, whether one of them is the start or the far cap,
/// and the faces of the bodies in its way (`(body, record face)`) it is a piece of. Of the
/// edges only a prism's [`PrismEnds::tip`] carries one, `far` alone.
#[derive(Clone, Debug, Default, PartialEq)]
struct Origin {
    prism: BTreeSet<usize>,
    start: bool,
    far: bool,
    body: BTreeSet<(usize, usize)>,
}

impl Origin {
    fn joined(&self, other: &Origin) -> Origin {
        Origin {
            prism: self.prism.union(&other.prism).copied().collect(),
            start: self.start || other.start,
            far: self.far || other.far,
            body: self.body.union(&other.body).copied().collect(),
        }
    }

    fn join(&self, with: Option<&Origin>) -> Origin {
        with.map_or_else(|| self.clone(), |w| self.joined(w))
    }
}

/// As [`Piece`]: every piece, result and survivor takes the origins of both.
impl Provenance for Origin {
    const ID: u64 = FIRST_ID + 21;
    fn split(&self, child: Option<&Self>) -> Option<Self> {
        Some(self.join(child))
    }
    fn merge(&self, result: Option<&Self>) -> Option<Self> {
        Some(self.join(result))
    }
    fn coincident(&self, onto: Option<&Self>) -> Option<Self> {
        Some(self.join(onto))
    }
}

/// What a face of an extrude To Next ([`Next`]) is a piece of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextFace {
    /// Record face `.0` of the prism: a wall or the start cap.
    Prism(usize),
    /// Record face `face` of body `body` (its position in the bodies given): where the
    /// extrude ends.
    Body {
        /// The body's position in the bodies given.
        body: usize,
        /// Its record face.
        face: usize,
    },
    /// The flat end of a wall in an opening of the bodies ([`wall_to_next`]): no piece of either.
    Opening,
}

/// The solid an extrude To Next keeps ([`extrude_to_next`]).
#[derive(Clone, Debug)]
pub struct Next {
    /// The kept solid.
    pub record: Record,
    /// For each face of `record`, what it is a piece of.
    pub from: Vec<NextFace>,
    /// The bodies (positions in the bodies given) the ends lie on, least first.
    pub hit: Vec<usize>,
    /// The profile starts inside the bodies' material and runs on to where it leaves it.
    pub inside: bool,
}

/// What [`extrude_to_next`] found.
#[derive(Clone, Debug)]
pub enum ToNext {
    /// Every part of the profile ends at the first face it meets.
    Stopped(Next),
    /// Part of the profile meets no body: `near` is a point of the prism's far cap on that part.
    Missed {
        /// A point on the far cap of the part that meets nothing.
        near: [f64; 3],
    },
    /// Part of the profile runs on past the side of a body in its way: the kept solid would
    /// hold material above (or beyond) record face `face` of body `body`, which faces away
    /// from the start somewhere. Refused, never kept.
    RunsOnPast {
        /// The body's position in the bodies given.
        body: usize,
        /// Its record face.
        face: usize,
    },
    /// Whether record face `face` of body `body` faces the start everywhere is not proved.
    Unproved {
        /// The body's position in the bodies given.
        body: usize,
        /// Its record face.
        face: usize,
    },
    /// Part of the profile starts inside a body and part outside ([`cut_to_next`] never
    /// returns this).
    Mixed,
}

/// Whether `bodies` and `along` are ones an extrude To Next can run with ([`extrude_to_next`]).
fn runs(bodies: &[(&Body, &Order)], along: [f64; 3]) -> Result<()> {
    if bodies.is_empty() || bodies.len() > MAX_BODIES || !along.iter().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    unit_direction(Vec3::new(along[0], along[1], along[2])).map_err(|_| Error::Argument)?;
    Ok(())
}

/// A solid extrude To Next: the straight prism `prism` (record order `order`, run along
/// `along` from its start cap past every body) cut where each part of it first meets the
/// material of `bodies` (solids, each with its record order). Each line of the prism along
/// `along` keeps what lies before the first face of a body it crosses; where the profile starts
/// inside the bodies' material it keeps what lies before the face it leaves by instead.
///
/// The prism's caps are told by the kernel's proved normal angle with `along`: the start cap
/// faces against it, the far cap with it. The bodies are united, the prism less them (the
/// profile in air) and the prism within them (the profile inside) are the kernel's booleans,
/// and of each the lumps holding a piece of the start cap are kept. Every face of a kept lump
/// that is a piece of a body must face away from the start all over (the kernel's proved
/// interval of its outward normal's angle with `along` within a right angle): then the only
/// faces facing back are the start cap's, so each line along `along` runs through the lump in
/// one stretch from the start to the first face it meets. A lump that fails that is refused
/// ([`ToNext::RunsOnPast`], [`ToNext::Unproved`]), never kept; one holding a piece of the far
/// cap met no body ([`ToNext::Missed`]).
///
/// The prism and the bodies are unchanged.
///
/// # Errors
/// - [`Error::Argument`]: no body, more than [`MAX_BODIES`], or an `along` of no length or not
///   finite;
/// - [`Error::Internal`]: a face that comes from neither the prism nor a body, or no piece of
///   the start cap in either boolean;
/// - the kernel's errors (those of [`union_all`], [`boolean`] and [`intersect_copies`] too).
pub fn extrude_to_next(
    prism: &Body,
    order: &Order,
    bodies: &[(&Body, &Order)],
    along: [f64; 3],
) -> Result<ToNext> {
    let ends = ends_by_angle(prism, order, bodies, along)?;
    Ok(to_next(prism, order, &ends, bodies, along, false, None)?.0)
}

/// [`extrude_to_next`] for the tool of a cut: where the profile starts partly inside the bodies'
/// material and partly outside, the part that starts inside runs until it leaves the material
/// and the part in the air, which has nothing at the profile to cut, is left out. A profile that
/// starts wholly outside is told as [`extrude_to_next`] tells it.
///
/// # Errors
/// As [`extrude_to_next`].
pub fn cut_to_next(
    prism: &Body,
    order: &Order,
    bodies: &[(&Body, &Order)],
    along: [f64; 3],
) -> Result<ToNext> {
    let ends = ends_by_angle(prism, order, bodies, along)?;
    Ok(to_next(prism, order, &ends, bodies, along, true, None)?.0)
}

/// The caps of a straight prism run along `along` ([`extrude_to_next`]), told by their angle to it.
fn ends_by_angle(
    prism: &Body,
    order: &Order,
    bodies: &[(&Body, &Order)],
    along: [f64; 3],
) -> Result<PrismEnds> {
    runs(bodies, along)?;
    let mut ends = PrismEnds::default();
    for i in 0..order.faces.len() {
        let Some([lo, hi]) = prism.face_normal_angle_interval(order, i, along)? else {
            continue;
        };
        if lo >= START_CAP_ANGLE {
            ends.start.push(i);
        }
        if hi <= CAP_ANGLE {
            ends.far.push(i);
        }
    }
    Ok(ends)
}

/// Where a To Next prism starts and ends ([`prism_to_next`]), as whoever built it knows: neither
/// an oblique cap nor a side drafted toward or against the travel shows its part by its angle.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrismEnds {
    /// The record faces it starts from.
    pub start: Vec<usize>,
    /// The record faces it ends in where no body stops it.
    pub far: Vec<usize>,
    /// The record edges it ends in instead, where its drafted sides meet before the far cap.
    pub tip: Vec<usize>,
}

/// [`extrude_to_next`] of a prism whose ends are given (`ends`) instead of told by their angle, so
/// its caps may be oblique to `along` and its sides drafted. A drafted side bounds the prism as a
/// straight one does, whichever way it leans: a kept lump still holds nothing behind a body, whose
/// back faces are refused in it. A part that runs on to the far cap or the tip met no body
/// ([`ToNext::Missed`]).
///
/// # Errors
/// Those of [`extrude_to_next`], and [`Error::Argument`] for a face or an edge of `ends` the prism
/// does not have.
pub fn prism_to_next(
    prism: &Body,
    order: &Order,
    ends: &PrismEnds,
    bodies: &[(&Body, &Order)],
    along: [f64; 3],
) -> Result<ToNext> {
    Ok(to_next(prism, order, ends, bodies, along, false, None)?.0)
}

/// A straight wall run To Next ([`wall_to_next`]), as whoever built it knows it.
#[derive(Clone, Copy, Debug)]
pub struct Wall<'a> {
    /// The wall, run on past every body, with its record order.
    pub prism: (&'a Body, &'a Order),
    /// Where it starts and ends.
    pub ends: &'a PrismEnds,
    /// The record faces of the prism at the two ends of the line it starts from.
    pub sides: &'a [usize],
    /// The same wall, undrafted, over a line drawn out both ways past every body.
    pub longer: (&'a Body, &'a Order),
    /// The record faces of the longer wall at the two ends of its line.
    pub longer_sides: &'a [usize],
    /// The line it starts from.
    pub line: [[f64; 3]; 2],
    /// How far it runs on into an opening, along its travel.
    pub overlap: f64,
}

/// The largest normal angle a face a wall stands on may have at its least: it faces the travel
/// somewhere, and is no side of the wall's or of a hole's.
const FACING_ANGLE: f64 = std::f64::consts::FRAC_PI_2 - CAP_ANGLE;

/// The most faces a wall may stand on that [`wall_to_next`] tries to end it past.
const MAX_FLOORS: usize = 16;

/// How many equal steps along a wall's line are looked at for the material behind its floor.
const FLOOR_STEPS: u32 = 32;

/// [`prism_to_next`] of a wall over bodies that have openings in its way: a hole in a plate, a
/// slot, the gap between two posts. Where part of the wall runs through such an opening
/// ([`ToNext::Missed`]), or the opening has a side that looks back ([`ToNext::RunsOnPast`]), the
/// wall ends flat in it, [`Wall::overlap`] past the face it stands on beside it.
///
/// That face is one the wall meets from in front: its own plane, or for a curved one the plane of
/// the wall's start moved on to the farthest the wall meets of it. They are tried from the
/// farthest on, and the first that closes every opening is taken: all that lies the overlap past
/// it stops the wall as a body does ([`prism_to_next`]), and what is kept holds nothing behind a
/// body but the sides of openings past that face. The overlap is at most half the material behind
/// the face, so the wall does not come out of a thin plate.
///
/// An opening has the bodies all round it or on both sides of it along the wall. Where one reaches
/// an end of the wall, the same wall over the longer line has to meet the bodies again beyond it;
/// otherwise that end stands on nothing and the wall is refused, as [`prism_to_next`] refuses it.
///
/// # Errors
/// Those of [`prism_to_next`]; [`Error::Argument`] for a line or an overlap that is not finite, an
/// overlap that is not positive, or a face of the sides the walls do not have.
pub fn wall_to_next(
    wall: &Wall<'_>,
    bodies: &[(&Body, &Order)],
    along: [f64; 3],
) -> Result<ToNext> {
    let (prism, order) = wall.prism;
    let past = |of: &[usize], order: &Order| of.iter().any(|&i| i >= order.faces.len());
    if past(wall.sides, order)
        || past(wall.longer_sides, wall.longer.1)
        || !wall.line.iter().flatten().all(|x| x.is_finite())
        || !(wall.overlap.is_finite() && wall.overlap > 0.0)
    {
        return Err(Error::Argument);
    }
    let (found, met) = to_next(prism, order, wall.ends, bodies, along, false, None)?;
    let Some(met) = met else {
        return Ok(found);
    };
    let travel = RecordVec3::from(along)
        .normalized()
        .ok_or(Error::Argument)?;
    for floor in floors(wall, &met, travel)? {
        if let Some(next) = ending_past(wall, bodies, travel, &floor)? {
            return Ok(ToNext::Stopped(next));
        }
    }
    Ok(found)
}

/// Whether every edge of face `face` of `record` lies past `floor` or on it.
fn lies_past(floor: &WallFloor, record: &Record, face: usize) -> Result<bool> {
    let reach = face_reach(record, face, floor.normal(), |p| floor.before(p))?;
    Ok(reach.is_some_and(|[_, before]| before <= largest_tolerance(record)))
}

/// The least and the greatest of what `height` gives over edge `edge` of `record`, a measure along
/// the direction `up`: at its ends and where it turns ([`ExactCurve::turns_along`]). `None` where
/// its turns are not known.
fn edge_reach(
    record: &Record,
    edge: usize,
    up: RecordVec3,
    height: impl Fn(RecordVec3) -> f64,
) -> Result<Option<[f64; 2]>> {
    let Some(edge) = record.edges.get(edge) else {
        return Err(Error::Argument);
    };
    let curve = ExactCurve::new(edge.parameters())?;
    let Some(turns) = curve.turns_along(edge.interval, up) else {
        return Ok(None);
    };
    let mut reach = [f64::INFINITY, f64::NEG_INFINITY];
    for t in edge.interval.into_iter().chain(turns) {
        let Some(p) = curve.point(t) else {
            return Ok(None);
        };
        reach = [reach[0].min(height(p)), reach[1].max(height(p))];
    }
    Ok(Some(reach))
}

/// The least and the greatest of `height` over the edges of face `face` of `record`
/// ([`edge_reach`]). `None` for a face with no edges, or an edge whose turns are not known.
fn face_reach(
    record: &Record,
    face: usize,
    up: RecordVec3,
    height: impl Fn(RecordVec3) -> f64,
) -> Result<Option<[f64; 2]>> {
    let mut reach: Option<[f64; 2]> = None;
    for (e, edge) in record.edges.iter().enumerate() {
        if !edge.uses.iter().any(|u| u.face as usize == face) {
            continue;
        }
        let Some([lo, hi]) = edge_reach(record, e, up, &height)? else {
            return Ok(None);
        };
        reach = Some(match reach {
            Some([a, b]) => [a.min(lo), b.max(hi)],
            None => [lo, hi],
        });
    }
    Ok(reach)
}

/// The point on the edges of face `face` of `record` farthest along `travel`, measured square to a
/// plane with the normal `normal`. `None` as for [`face_reach`].
fn farthest_on(
    record: &Record,
    face: usize,
    normal: RecordVec3,
    travel: RecordVec3,
) -> Result<Option<RecordVec3>> {
    let up = if normal.dot(travel) < 0.0 {
        -normal
    } else {
        normal
    };
    let far = face_reach(record, face, up, |p| p.dot(up))?;
    Ok(far.map(|[_, far]| up * far))
}

/// The planes the wall may end past ([`wall_to_next`]), the farthest along its travel first: those
/// of the faces of the bodies that bound what `met` keeps of it from in front.
fn floors(wall: &Wall<'_>, met: &Met, travel: RecordVec3) -> Result<Vec<WallFloor>> {
    let Met { kept, material } = met;
    let line = wall.line.map(RecordVec3::from);
    let start = wall.ends.start.first().ok_or(Error::Argument)?;
    let start = wall.prism.0.face_plane_normal(wall.prism.1, *start)?;
    let mut floors: Vec<WallFloor> = Vec::new();
    for &f in &kept.faces {
        let origin = kept.origins.get(f);
        if !origin.is_some_and(|o| o.prism.is_empty() && !o.body.is_empty()) {
            continue;
        }
        let angle = kept
            .body
            .face_normal_angle_interval_on_arcs(&kept.rorder, f, travel.into())?;
        if !angle.is_some_and(|[lo, hi]| lo < FACING_ANGLE && hi <= BLOCKING_ANGLE) {
            continue;
        }
        let surface = kept.record.faces.get(f).map(|face| &face.surface);
        let plane = match (surface, &start) {
            (
                Some(Surface::Plane {
                    origin,
                    u_axis,
                    v_axis,
                }),
                _,
            ) => {
                let (u, v) = (RecordVec3::from(*u_axis), RecordVec3::from(*v_axis));
                [RecordVec3::from(*origin), u.cross(v)]
            }
            (Some(_), Some(start)) => {
                let normal = RecordVec3::from(start.value);
                match farthest_on(&kept.record, f, normal, travel)? {
                    Some(on) => [on, normal],
                    None => continue,
                }
            }
            _ => continue,
        };
        let Some(floor) = WallFloor::new(plane, line, travel, wall.overlap, ON_PAST) else {
            continue;
        };
        if !floors.iter().any(|g| g.is_same(&floor, CAP_ANGLE)) {
            floors.push(floor);
        }
    }
    floors.sort_by(|a, b| b.travel().total_cmp(&a.travel()));
    floors.truncate(MAX_FLOORS);
    let border = material.to_record()?.1;
    for floor in &mut floors {
        if let Some(depth) = depth_behind(material, &border, line, travel, floor)? {
            floor.end_within(depth);
        }
    }
    Ok(floors)
}

/// The least material of `material` behind `floor`, straight through it, over the points where the
/// travels from [`FLOOR_STEPS`] equal steps of `line` first meet the material on that plane.
/// `None` where none does.
fn depth_behind(
    material: &Body,
    order: &Order,
    line: [RecordVec3; 2],
    travel: RecordVec3,
    floor: &WallFloor,
) -> Result<Option<f64>> {
    let mut least: Option<f64> = None;
    for from in even_points(line, FLOOR_STEPS) {
        let hits = material.face_hits_by_ray(order, from.into(), travel.into())?;
        let Some(first) = hits.first() else {
            continue;
        };
        if first.enters != Some(true) || !floor.holds(first.point.into(), CAP_ANGLE) {
            continue;
        }
        // (Not along the travel, which may leave the material through the side of a hole.)
        let through = material.face_hits_by_ray(order, first.point, floor.normal().into())?;
        let out = through
            .iter()
            .find(|h| h.enters == Some(false) && !floor.holds(h.point.into(), CAP_ANGLE));
        if let Some(out) = out {
            least = Some(least.map_or(out.distance, |l| l.min(out.distance)));
        }
    }
    Ok(least)
}

/// The wall ended past `floor` wherever no body stops it before ([`wall_to_next`]); `None` where
/// that does not close its openings, or leaves an end of it on nothing.
fn ending_past(
    wall: &Wall<'_>,
    bodies: &[(&Body, &Order)],
    travel: RecordVec3,
    floor: &WallFloor,
) -> Result<Option<Next>> {
    let (prism, order) = wall.prism;
    let (longer, lorder) = wall.longer;
    let (lo, hi) = longer.bounds()?;
    let (square, size) = floor.beyond([lo.into(), hi.into()]);
    let corners = square.map(<[f64; 3]>::from);
    let square: Vec<Curve> = corners
        .into_iter()
        .zip(corners.into_iter().cycle().skip(1))
        .map(|(start, end)| Curve::Line { start, end })
        .collect();
    let beyond = extrude(
        &square,
        floor.normal().into(),
        size,
        0.0,
        DraftCorner::Curvature,
        true,
    )?;
    let (_, border) = beyond.to_record()?;
    let opening = bodies.len();
    let with: Vec<(&Body, &Order)> = bodies.iter().copied().chain([(&beyond, &border)]).collect();
    let along = travel.into();
    let (found, _) = to_next(prism, order, wall.ends, &with, along, false, Some(floor))?;
    let ToNext::Stopped(mut next) = found else {
        return Ok(None);
    };
    let open = |f: &NextFace| matches!(f, NextFace::Body { body, .. } if *body == opening);
    // Where the wall's flat ends in openings reach an end of its line.
    let mut reaching = Vec::new();
    let (made, morder) = Body::from_record(&next.record, true)?;
    for (e, edge) in next.record.edges.iter().enumerate() {
        let of = |f: u32| next.from.get(f as usize);
        let meets = |wanted: &dyn Fn(&NextFace) -> bool| {
            edge.uses.iter().filter_map(|u| of(u.face)).any(wanted)
        };
        if meets(&open) && meets(&|f| matches!(f, NextFace::Prism(p) if wall.sides.contains(p))) {
            reaching.push(made.edge_middle(&morder, e)?);
        }
    }
    if !reaching.is_empty() {
        let (cur, material) = tagged(longer, lorder, &PrismEnds::default(), &with)?;
        let Some(air) = boolean(cur, material, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        let (record, rorder) = air.to_record()?;
        let origins = air.carried::<Origin>(&rorder)?.faces;
        let origin = |f: usize| origins.get(f).and_then(Option::as_ref);
        let reach = vertex_match_tolerance(largest_tolerance(&record), size);
        for p in reaching {
            let end = air.face_at(&rorder, p, reach)?;
            let end =
                end.filter(|&f| origin(f).is_some_and(|o| o.body.iter().any(|b| b.0 == opening)));
            let Some(end) = end else {
                return Ok(None);
            };
            let runs_out = |f: usize| {
                origin(f).is_some_and(|o| wall.longer_sides.iter().any(|s| o.prism.contains(s)))
            };
            if record.edges.iter().any(|e| {
                let faces = || e.uses.iter().map(|u| u.face as usize);
                faces().any(|f| f == end) && faces().any(runs_out)
            }) {
                return Ok(None);
            }
        }
    }
    for from in &mut next.from {
        if open(from) {
            *from = NextFace::Opening;
        }
    }
    next.hit.retain(|&b| b != opening);
    Ok(Some(next))
}

/// What a prism refused To Next keeps of itself before it is refused ([`to_next`]).
struct Met {
    kept: Kept,
    /// The bodies in its way, united.
    material: Body,
}

/// The prism and the bodies in its way united, both tagged with their [`Origin`]s.
fn tagged(
    prism: &Body,
    order: &Order,
    ends: &PrismEnds,
    bodies: &[(&Body, &Order)],
) -> Result<(Body, Body)> {
    provenance::take::<Origin>()?;
    let (cur, mapped) = prism.copy_with_order(order)?;
    let faces = (0..mapped.faces.len()).map(|i| {
        let origin = Origin {
            prism: BTreeSet::from([i]),
            start: ends.start.contains(&i),
            far: ends.far.contains(&i),
            ..Origin::default()
        };
        (Carrier::Face(i), origin)
    });
    let tip = ends.tip.iter().map(|&i| {
        let origin = Origin {
            far: true,
            ..Origin::default()
        };
        (Carrier::Edge(i), origin)
    });
    let tags = faces.chain(tip).collect();
    cur.attach(&mapped, tags)?;
    let mut tools = Vec::with_capacity(bodies.len());
    for (j, (body, border)) in bodies.iter().enumerate() {
        let (tool, tmapped) = body.copy_with_order(border)?;
        let tags = (0..tmapped.faces.len())
            .map(|fi| {
                let origin = Origin {
                    body: BTreeSet::from([(j, fi)]),
                    ..Origin::default()
                };
                (Carrier::Face(fi), origin)
            })
            .collect();
        tool.attach(&tmapped, tags)?;
        tools.push(tool);
    }
    Ok((cur, union_all(tools)?))
}

/// [`prism_to_next`], or with `cut` the same for the tool of a cut ([`cut_to_next`]). With `floor`,
/// a face that lies past that plane may look back: the side of an opening the prism ends in.
///
/// Where a part of the prism in air misses the bodies or runs on past one, also what was kept of it.
fn to_next(
    prism: &Body,
    order: &Order,
    ends: &PrismEnds,
    bodies: &[(&Body, &Order)],
    along: [f64; 3],
    cut: bool,
    floor: Option<&WallFloor>,
) -> Result<(ToNext, Option<Met>)> {
    runs(bodies, along)?;
    let past = |of: &[usize], count: usize| of.iter().any(|&i| i >= count);
    if past(&ends.start, order.faces.len())
        || past(&ends.far, order.faces.len())
        || past(&ends.tip, order.edges.len())
    {
        return Err(Error::Argument);
    }
    let (cur, material) = tagged(prism, order, ends, bodies)?;
    let air = boolean(cur.copy()?, material.copy()?, BooleanOp::Subtract)?;
    let inside = intersect_copies(&cur, &material)?;
    let air = air.map(starting).transpose()?.flatten();
    let inside = inside.map(starting).transpose()?.flatten();
    let (kept, is_inside) =
        match (air, inside) {
            (Some(_), Some(k)) if cut => (k, true),
            (Some(_), Some(_)) => return Ok((ToNext::Mixed, None)),
            (Some(k), None) => (k, false),
            (None, Some(k)) => (k, true),
            (None, None) => return Err(Error::Internal(
                "extrude_to_next: no piece of the prism's start cap is left in air or in material"
                    .into(),
            )),
        };
    let found = kept.judged(is_inside, along, floor)?;
    let refused = !is_inside && !matches!(found, ToNext::Stopped(_));
    Ok((found, refused.then_some(Met { kept, material })))
}

impl Kept {
    /// What the lumps kept of a prism run along `along` are ([`to_next`]).
    fn judged(
        &self,
        is_inside: bool,
        along: [f64; 3],
        floor: Option<&WallFloor>,
    ) -> Result<ToNext> {
        let Kept {
            body,
            record,
            rorder,
            origins,
            regions,
            faces,
            tip,
        } = self;
        // A part that runs on to the far cap or the tip met nothing: told first, as the plainest
        // reason.
        let mut missed = *tip;
        for &f in faces {
            if origins.get(f).is_some_and(|o| o.far && !o.start) {
                let edge = record
                    .edges
                    .iter()
                    .position(|e| e.uses.iter().any(|u| u.face as usize == f))
                    .ok_or_else(|| {
                        Error::Internal("extrude_to_next: a far cap with no edge".into())
                    })?;
                missed = Some(edge);
                break;
            }
        }
        if let Some(edge) = missed {
            return Ok(ToNext::Missed {
                near: body.edge_middle(rorder, edge)?,
            });
        }
        let mut hit = BTreeSet::new();
        for &f in faces {
            let origin = origins.get(f).ok_or_else(|| {
                Error::Internal(
                    "extrude_to_next: a face comes from neither the prism nor a body".into(),
                )
            })?;
            if origin.start || (!origin.prism.is_empty() && origin.body.is_empty()) {
                continue;
            }
            let Some(&(b, bf)) = origin.body.first() else {
                return Err(Error::Internal(
                    "extrude_to_next: a face comes from neither the prism nor a body".into(),
                ));
            };
            // Past a wall's floor a face may look back: a side of the opening the wall ends in.
            let let_past = match floor {
                Some(floor) => lies_past(floor, record, f)?,
                None => false,
            };
            match body.face_normal_angle_interval_on_arcs(rorder, f, along)? {
                _ if let_past => {}
                None => return Ok(ToNext::Unproved { body: b, face: bf }),
                Some([_, hi]) if hi > BLOCKING_ANGLE => {
                    return Ok(ToNext::RunsOnPast { body: b, face: bf });
                }
                Some(_) => {}
            }
            // A body face a prism wall lies on bounds the side, not the end.
            if origin.prism.is_empty() {
                hit.extend(origin.body.iter().map(|(b, _)| *b));
            }
        }
        let part = record
            .part(regions)
            .map_err(|e| Error::Internal(format!("extrude_to_next: the kept lumps: {e}")))?;
        let from = part
            .faces
            .iter()
            .map(|&f| {
                let o = origins.get(f as usize)?;
                match (o.prism.first(), o.body.first()) {
                    (Some(&p), _) => Some(NextFace::Prism(p)),
                    (None, Some(&(body, face))) => Some(NextFace::Body { body, face }),
                    (None, None) => None,
                }
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| {
                Error::Internal(
                    "extrude_to_next: a face comes from neither the prism nor a body".into(),
                )
            })?;
        Ok(ToNext::Stopped(Next {
            record: part.brep,
            from,
            hit: hit.into_iter().collect(),
            inside: is_inside,
        }))
    }
}

/// The lumps of a boolean's result that hold a piece of a To Next prism's start cap
/// ([`starting`]), with what each face of the result stands for.
struct Kept {
    body: Body,
    record: Record,
    rorder: Order,
    /// Per record face of `body`.
    origins: Vec<Origin>,
    /// The material regions of `record` kept.
    regions: Vec<usize>,
    /// The record faces of the kept regions.
    faces: Vec<usize>,
    /// A record edge of the kept regions that is a piece of the prism's tip ([`PrismEnds::tip`]).
    tip: Option<usize>,
}

/// The lumps of `body` (a To Next prism less the bodies, or within them) that hold a piece of
/// the start cap; `None` when none does.
fn starting(body: Body) -> Result<Option<Kept>> {
    let (record, rorder) = body.to_record()?;
    let carried = body.carried::<Origin>(&rorder)?;
    let origins = carried
        .faces
        .into_iter()
        .map(Option::unwrap_or_default)
        .collect::<Vec<_>>();
    let far_edge = |e: &usize| matches!(carried.edges.get(*e), Some(Some(o)) if o.far);
    let mut regions = Vec::new();
    let mut faces = Vec::new();
    let mut tip = None;
    for r in record.material_regions() {
        let part = record
            .part(&[r])
            .map_err(|e| Error::Internal(format!("extrude_to_next: a lump: {e}")))?;
        let starts = part
            .faces
            .iter()
            .any(|&f| origins.get(f as usize).is_some_and(|o| o.start));
        if starts {
            regions.push(r);
            faces.extend(part.faces.iter().map(|&f| f as usize));
            tip = tip.or_else(|| part.edges.iter().map(|&e| e as usize).find(far_edge));
        }
    }
    if regions.is_empty() {
        return Ok(None);
    }
    Ok(Some(Kept {
        body,
        record,
        rorder,
        origins,
        regions,
        faces,
        tip,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sweep::{extrude, Curve, DraftCorner};
    use crate::{make_box, make_cone, make_cylinder, session};

    fn all_fixes() {
        session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
    }

    /// The line from `a` to `b` swept `distance` along `direction`: a sheet of one face.
    fn sheet(a: [f64; 3], b: [f64; 3], direction: [f64; 3], distance: f64) -> Body {
        let line = [Curve::Line { start: a, end: b }];
        extrude(
            &line,
            direction,
            distance,
            0.0,
            DraftCorner::Curvature,
            false,
        )
        .unwrap()
    }

    /// The kept walls' area and their highest level.
    fn area_and_top(s: &Stopped) -> (f64, f64) {
        let (b, _) = Body::from_record(&s.record, true).unwrap();
        (b.area(1e-9).unwrap(), b.bounds().unwrap().1[2])
    }

    /// A wall at y = 0 from x = 0 to 10, swept from z = 0 to 50, stops where it first runs into
    /// a body, each body's faces as they are. The areas are worked out from the shapes: 10 wide,
    /// up to the first body's underside.
    #[test]
    fn walls_stop_at_the_first_body_in_their_way() {
        all_fixes();
        let up = [0.0, 0.0, 1.0];
        let wall = sheet([0.0; 3], [10.0, 0.0, 0.0], up, 50.0);
        let (_, order) = wall.to_record().unwrap();
        let starts = [[0.0; 3]];
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-8 * b.abs().max(1.0);
        // A slab across the wall from z = 20 to 22: 10 x 20 is left, ending at z = 20, each
        // kept face a piece of the wall's one face.
        let slab = make_box([-1.0, -1.0, 20.0], [12.0, 2.0, 2.0]).unwrap();
        let s = stop_at_bodies(&wall, &order, &[&slab], &starts, up)
            .unwrap()
            .unwrap();
        let (area, top) = area_and_top(&s);
        assert!(close(area, 200.0) && close(top, 20.0), "{area} {top}");
        assert!(
            !s.from.is_empty() && s.from.iter().all(|f| *f == 0),
            "{:?}",
            s.from
        );
        // A direction of another length is the same direction.
        let s = stop_at_bodies(&wall, &order, &[&slab], &starts, [0.0, 0.0, 2.0])
            .unwrap()
            .unwrap();
        let (area, top) = area_and_top(&s);
        assert!(close(area, 200.0) && close(top, 20.0), "{area} {top}");
        // A surface body across it at z = 8 is nearer, whichever body comes first: 10 x 8.
        let lid = sheet([-1.0, -1.0, 8.0], [11.0, -1.0, 8.0], [0.0, 1.0, 0.0], 2.0);
        for bodies in [[&slab, &lid], [&lid, &slab]] {
            let s = stop_at_bodies(&wall, &order, &bodies, &starts, up)
                .unwrap()
                .unwrap();
            let (area, top) = area_and_top(&s);
            assert!(close(area, 80.0) && close(top, 8.0), "{area} {top}");
        }
        // A body out of the way cuts nothing.
        let aside = make_box([40.0, 40.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        assert!(stop_at_bodies(&wall, &order, &[&aside], &starts, up)
            .unwrap()
            .is_none());
        // A block over the left half only, from z = 20 to 22, under a sheet across at z = 30:
        // the piece beside the block runs on over it up to z = 30. That is refused, never kept.
        let half = make_box([-1.0, -1.0, 20.0], [6.0, 2.0, 2.0]).unwrap();
        let high = sheet([-1.0, -1.0, 30.0], [11.0, -1.0, 30.0], [0.0, 1.0, 0.0], 2.0);
        let e = stop_at_bodies(&wall, &order, &[&half, &high], &starts, up).unwrap_err();
        assert!(matches!(e, Error::Unsupported(_)), "{e}");
        // The walls and the bodies are unchanged.
        assert!(close(wall.area(1e-9).unwrap(), 500.0));
        assert_eq!(slab.counts().unwrap()[0], 6);
    }

    /// The side of an edge is proved along all of it, not at points. A plate bounded at the top
    /// by the cubic Bezier through (0, 10), (3.1535, 11), (0.682, 12), (2.5855, 13): its `x'` is
    /// `30 (t - 0.53) (t - 0.595)`, so the curve turns back (x falling as y rises) only for t in
    /// (0.53, 0.595), between the old sample points 1/2 and 5/8. There the plate runs on past the
    /// curve along +y: at t = 0.5625 the binormal into it is `(y', -x') / |T|` with `x' =
    /// -0.0317`, `y' = 3`, a part of 0.0106 along +y. At the samples t = k/8 that part is at most
    /// -0.0285, so a check at them passes it. The same plate under a curve that never turns back
    /// (the middle points (1, 11), (2, 12)) is within.
    #[test]
    fn the_side_of_a_cut_edge_is_proved_along_all_of_it() {
        all_fixes();
        let plate = |p1: [f64; 2], p2: [f64; 2]| {
            let at = |p: [f64; 2]| [p[0], p[1], 0.0];
            let profile = [
                Curve::Nurbs {
                    degree: 3,
                    points: [[0.0, 10.0], p1, p2, [2.5855, 13.0]]
                        .iter()
                        .map(|p| [p[0], p[1], 0.0, 1.0])
                        .collect(),
                    knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                },
                Curve::Line {
                    start: at([2.5855, 13.0]),
                    end: at([2.5855, 0.0]),
                },
                Curve::Line {
                    start: at([2.5855, 0.0]),
                    end: at([0.0, 0.0]),
                },
                Curve::Line {
                    start: at([0.0, 0.0]),
                    end: at([0.0, 10.0]),
                },
            ];
            extrude(
                &profile,
                [0.0, 0.0, 1.0],
                1.0,
                0.0,
                DraftCorner::Curvature,
                true,
            )
            .unwrap()
        };
        // The test's curve itself, in plain numbers: along +y, the plate's binormal into it has
        // the part `-x' / |T|`, so its sign is the sign of `-x'`. At the old samples t = k/8,
        // `x'` is at least 0.0855 (the part at most -0.0285); at t = 0.5625 it is -0.0317 (the
        // part 0.0106): the samples pass the edge, the plate runs on between them.
        let x_rate = |t: f64| {
            let [a, b, c, e] = [0.0, 3.1535, 0.682, 2.5855];
            let u = 1.0 - t;
            3.0 * (u * u * (b - a) + 2.0 * u * t * (c - b) + t * t * (e - c))
        };
        for k in 1..8 {
            let t = f64::from(k) / 8.0;
            assert!(x_rate(t) > 0.085, "{t} {}", x_rate(t));
        }
        assert!(x_rate(0.5625) < -0.03, "{}", x_rate(0.5625));
        // each use of the curve's edge on the plate at z = 0 (the side face's use runs along +z,
        // square to +y): the proof's answer
        let along = Vec3::new(0.0, 1.0, 0.0);
        let answers = |body: &Body| {
            with_body("test", body, |k, b| {
                let mut out = Vec::new();
                for e in b.edge_list().to_vec() {
                    let curved = edge::curve(b, e)?.is_some_and(|c| {
                        !matches!(c.kind(), solidcore::curve::curve::CurveKind::Line(_))
                    });
                    let ivl = edge::interval(b, e)?;
                    let mid = edge::curve(b, e)?
                        .map(|c| c.evaluate_point(k, 0.5 * (ivl.min() + ivl.max())))
                        .transpose()?;
                    if !curved || mid.is_none_or(|p| p.z.abs() > 1e-9) {
                        continue;
                    }
                    let mut uses = Vec::new();
                    for f in b.face_list().to_vec() {
                        if face::edges(b, f, None, false, None)?.contains(&e) {
                            uses.extend(edge::edgeuse_of_face(b, e, Some(f))?);
                        }
                    }
                    for eu in uses {
                        out.push(side_along(k, b, eu, along, ON_PAST)?);
                    }
                }
                Ok(Some(out))
            })
            .unwrap()
            .unwrap()
        };
        let folded = answers(&plate([3.1535, 11.0], [0.682, 12.0]));
        assert!(!folded.is_empty());
        assert!(
            folded
                .iter()
                .any(|side| matches!(side, SideAlong::RunsOn { at } if (0.53..0.595).contains(at))),
            "{folded:?}"
        );
        let plain = answers(&plate([1.0, 11.0], [2.0, 12.0]));
        assert!(!plain.is_empty());
        assert!(
            plain.iter().all(|side| *side == SideAlong::Within),
            "{plain:?}"
        );
    }

    /// A chain of lines through `points` (x, z) at y = `-half`, swept 2 `half` along y: a sheet
    /// with one face a line.
    fn folded(points: &[[f64; 2]], half: f64) -> Body {
        let at = |p: &[f64; 2]| [p[0], -half, p[1]];
        let lines: Vec<Curve> = points
            .windows(2)
            .map(|w| Curve::Line {
                start: at(&w[0]),
                end: at(&w[1]),
            })
            .collect();
        extrude(
            &lines,
            [0.0, 1.0, 0.0],
            2.0 * half,
            0.0,
            DraftCorner::Curvature,
            false,
        )
        .unwrap()
    }

    /// The ring of radius 5 about Z, from z = 0 up `height`.
    fn ring(height: f64) -> Body {
        let circle = [Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 5.0,
            start: 0.0,
            end: std::f64::consts::TAU,
        }];
        extrude(
            &circle,
            [0.0, 0.0, 1.0],
            height,
            0.0,
            DraftCorner::Curvature,
            false,
        )
        .unwrap()
    }

    /// An extension up to a whole body stops on every face of it that is in the way. A ring of
    /// radius 5 under the roof z = 20 - |x| / 2 is 20 high less the mean of |x| / 2 round it:
    /// its area is 2 pi 5 * 20 - (1/2) * integral of |x| ds = 200 pi - (1/2) * 25 * 4
    /// = 200 pi - 50, reaching z = 20 at x = 0 (one slope's plane alone would give 200 pi).
    #[test]
    fn an_extension_stops_on_every_face_of_the_body() {
        all_fixes();
        let (short, long) = (ring(2.0), ring(100.0));
        let (_, order) = long.to_record().unwrap();
        let inside = [[5.0 * 0.6, 5.0 * 0.8, 1.0]];
        let roof = folded(&[[-20.0, 10.0], [0.0, 20.0], [20.0, 10.0]], 20.0);
        let s = stop_extension(&long, &order, &BTreeSet::new(), &short, &inside, &roof)
            .unwrap()
            .unwrap();
        let (area, top) = area_and_top(&s);
        let want = 200.0 * std::f64::consts::PI - 50.0;
        assert!((area - want).abs() < 1e-6 * want, "{area} vs {want}");
        assert!((top - 20.0).abs() < 1e-6, "{top}");
        // Half the roof leaves half the ring with nothing to stop at; a roof beside it, all of it.
        let half = folded(&[[-20.0, 10.0], [0.0, 20.0]], 20.0);
        let aside = folded(&[[40.0, 10.0], [60.0, 20.0]], 20.0);
        for body in [&half, &aside] {
            assert!(
                stop_extension(&long, &order, &BTreeSet::new(), &short, &inside, body)
                    .unwrap()
                    .is_none()
            );
        }
        // A roof through the ring itself.
        let low = folded(&[[-20.0, 1.0], [20.0, 1.0]], 20.0);
        let e = stop_extension(&long, &order, &BTreeSet::new(), &short, &inside, &low).unwrap_err();
        assert!(matches!(e, Error::Unsupported(_)), "{e}");
        // The bodies are unchanged.
        assert_eq!(roof.counts().unwrap()[0], 2);
    }

    /// An extension whose sides leave the surface's corners at an angle (a law strip's end
    /// rulings) is no far end there: the square 0..10 x 0..10 with a strip sewn on its edge
    /// x = 10 splaying out to y -20..30 at x = 100 (each side 2/9 out per unit), stopped at the
    /// wall x = 30, keeps the square and the strip to x = 30, 10 + 2 * 20 * 2/9 = 18.889 wide
    /// there: 100 + 20 * (10 + 18.889) / 2 = 300 + 800/9. A wall at x = 30 only from y = 0 to
    /// 5 leaves most of the strip with nothing to stop at.
    #[test]
    fn an_extension_splaying_from_the_corners_stops_at_the_body() {
        all_fixes();
        let short = sheet([0.0; 3], [10.0, 0.0, 0.0], [0.0, 1.0, 0.0], 10.0);
        let line =
            |start: [f64; 3], end: [f64; 3]| solidcore_record::brep::Curve::Line { start, end };
        let strip = crate::surface::ruled(
            &line([10.0, 0.0, 0.0], [10.0, 10.0, 0.0]),
            &line([100.0, -20.0, 0.0], [100.0, 30.0, 0.0]),
            false,
        )
        .unwrap();
        let (strip, _) = Body::from_record(&strip, true).unwrap();
        let long = crate::stitch::sew(&[&short, &strip], 1e-6).unwrap().body;
        let (_, order) = long.to_record().unwrap();
        let inside = [[5.0, 5.0, 0.0]];
        let wall = make_box([30.0, -50.0, -5.0], [10.0, 100.0, 10.0]).unwrap();
        let s = stop_extension(&long, &order, &BTreeSet::new(), &short, &inside, &wall)
            .unwrap()
            .unwrap();
        let (b, _) = Body::from_record(&s.record, true).unwrap();
        let area = b.area(1e-9).unwrap();
        let want = 300.0 + 800.0 / 9.0;
        assert!((area - want).abs() < 1e-6 * want, "{area} vs {want}");
        assert!((b.bounds().unwrap().1[0] - 30.0).abs() < 1e-6);
        let part = make_box([30.0, 0.0, -5.0], [10.0, 5.0, 10.0]).unwrap();
        assert!(
            stop_extension(&long, &order, &BTreeSet::new(), &short, &inside, &part)
                .unwrap()
                .is_none()
        );
    }

    /// An edge through corners of the surface is the far end where nothing plainly far meets it:
    /// the far meridian of a sphere's lune runs from pole to pole. Drawn flat, the square
    /// 0..10 x 0..10 with a pointed piece sewn on its edge x = 10, its far edge one polyline from
    /// the corner (10, 0) out to (20, 5) and back to the corner (10, 10). A wall from x = 15 across
    /// only y -1..4 cuts off the piece's lower corner (it spans y 2.5..7.5 at x = 15) and leaves
    /// the rest of that far edge kept: part of the extension never meets the wall.
    #[test]
    fn a_far_edge_from_corner_to_corner_stays_the_far_end() {
        all_fixes();
        let short = sheet([0.0; 3], [10.0, 0.0, 0.0], [0.0, 1.0, 0.0], 10.0);
        let piece = crate::surface::ruled(
            &solidcore_record::brep::Curve::Line {
                start: [10.0, 0.0, 0.0],
                end: [10.0, 10.0, 0.0],
            },
            &solidcore_record::brep::Curve::Polyline {
                points: vec![[10.0, 0.0, 0.0], [20.0, 5.0, 0.0], [10.0, 10.0, 0.0]],
            },
            false,
        )
        .unwrap();
        let (piece, _) = Body::from_record(&piece, true).unwrap();
        let long = crate::stitch::sew(&[&short, &piece], 1e-6).unwrap().body;
        let (_, order) = long.to_record().unwrap();
        let wall = make_box([15.0, -1.0, -5.0], [10.0, 5.0, 10.0]).unwrap();
        assert!(stop_extension(
            &long,
            &order,
            &BTreeSet::new(),
            &short,
            &[[5.0, 5.0, 0.0]],
            &wall
        )
        .unwrap()
        .is_none());
    }

    /// A wall 10 wide and 2 high, extended under a stair (5 of it at z = 20, 5 at z = 30) is
    /// 5 * 20 + 5 * 30 = 250. Under a stair whose riser leans back over the lower step, the wall
    /// would run on over that step: refused.
    #[test]
    fn an_extension_runs_past_no_side_of_the_body() {
        all_fixes();
        let up = [0.0, 0.0, 1.0];
        let short = sheet([0.0; 3], [10.0, 0.0, 0.0], up, 2.0);
        let long = sheet([0.0; 3], [10.0, 0.0, 0.0], up, 100.0);
        let (_, order) = long.to_record().unwrap();
        let inside = [[3.0, 0.0, 1.0]];
        let stair = folded(&[[-1.0, 20.0], [5.0, 20.0], [5.0, 30.0], [11.0, 30.0]], 1.0);
        let s = stop_extension(&long, &order, &BTreeSet::new(), &short, &inside, &stair)
            .unwrap()
            .unwrap();
        let (area, top) = area_and_top(&s);
        assert!((area - 250.0).abs() < 1e-6, "{area}");
        assert!((top - 30.0).abs() < 1e-6, "{top}");
        let lean = folded(&[[-1.0, 20.0], [6.0, 20.0], [3.0, 30.0], [11.0, 30.0]], 1.0);
        let e =
            stop_extension(&long, &order, &BTreeSet::new(), &short, &inside, &lean).unwrap_err();
        assert!(matches!(e, Error::Unsupported(_)), "{e}");
        // Hostile points.
        for inside in [&[][..], &[[f64::NAN, 0.0, 1.0]][..]] {
            assert_eq!(
                stop_extension(&long, &order, &BTreeSet::new(), &short, inside, &stair)
                    .unwrap_err(),
                Error::Argument
            );
        }
    }

    /// The sheet 0..20 x 0..20 at z = 0 extended to x = 100 meets the box x 30..34, y 5..11,
    /// z -2..2 (#31077) first on its face x = 30: that face alone, not its far face x = 34 (the
    /// extension runs on past it) nor its sides y = 5 and y = 11 (the extension runs along
    /// them), with points along x = 30 from y = 5 to 11. The extension meets only part of the
    /// box, so [`stop_extension`] finds it missed; the face met first is the same for a box
    /// across the whole edge. A box beside the extension is met nowhere.
    #[test]
    fn the_faces_an_extension_meets_first() {
        all_fixes();
        let across = [1.0, 0.0, 0.0];
        let short = sheet([0.0; 3], [0.0, 20.0, 0.0], across, 20.0);
        let long = sheet([0.0; 3], [0.0, 20.0, 0.0], across, 100.0);
        let (_, order) = long.to_record().unwrap();
        let inside = [[10.0, 10.0, 0.0]];
        let faces = |m: &[MetFirst]| m.iter().map(|m| m.face).collect::<Vec<_>>();
        let stop = make_box([30.0, 5.0, -2.0], [4.0, 6.0, 4.0]).unwrap();
        let (_, stop_order) = stop.to_record().unwrap();
        assert!(
            stop_extension(&long, &order, &BTreeSet::new(), &short, &inside, &stop)
                .unwrap()
                .is_none()
        );
        let near = stop
            .face_at(&stop_order, [30.0, 8.0, 0.0], 1e-6)
            .unwrap()
            .unwrap();
        let met = faces_met_first(&long, &order, &short, &inside, &stop, &stop_order).unwrap();
        assert_eq!(faces(&met), vec![near]);
        let points = &met[0].points;
        assert!(!points.is_empty());
        for p in points {
            assert!(
                (p[0] - 30.0).abs() < 1e-9 && p[1] > 5.0 && p[1] < 11.0 && p[2].abs() < 1e-9,
                "{p:?}"
            );
        }
        let wide = make_box([30.0, -5.0, -2.0], [4.0, 30.0, 4.0]).unwrap();
        let (_, wide_order) = wide.to_record().unwrap();
        let near = wide
            .face_at(&wide_order, [30.0, 8.0, 0.0], 1e-6)
            .unwrap()
            .unwrap();
        let met = faces_met_first(&long, &order, &short, &inside, &wide, &wide_order).unwrap();
        assert_eq!(faces(&met), vec![near]);
        let aside = make_box([30.0, 40.0, -2.0], [4.0, 6.0, 4.0]).unwrap();
        let (_, aside_order) = aside.to_record().unwrap();
        let met = faces_met_first(&long, &order, &short, &inside, &aside, &aside_order).unwrap();
        assert!(met.is_empty(), "{met:?}");
        assert_eq!(
            faces_met_first(&long, &order, &short, &[], &stop, &stop_order).unwrap_err(),
            Error::Argument
        );
    }

    /// A sheet that ends inside the extension cuts it only along a slit (the imprint places an
    /// edge but cuts no face): the wall x = 30, y 5..11, z -2..2 in front of the same sheet is
    /// still met first, on its one face, along x = 30. The side of the slit facing the sheet
    /// counts; the other, facing away, does not keep it out.
    #[test]
    fn a_sheet_ending_inside_the_extension_is_met_first() {
        all_fixes();
        let across = [1.0, 0.0, 0.0];
        let short = sheet([0.0; 3], [0.0, 20.0, 0.0], across, 20.0);
        let long = sheet([0.0; 3], [0.0, 20.0, 0.0], across, 100.0);
        let (_, order) = long.to_record().unwrap();
        let inside = [[10.0, 10.0, 0.0]];
        let wall = sheet([30.0, 5.0, -2.0], [30.0, 11.0, -2.0], [0.0, 0.0, 1.0], 4.0);
        let (_, wall_order) = wall.to_record().unwrap();
        let met = faces_met_first(&long, &order, &short, &inside, &wall, &wall_order).unwrap();
        assert_eq!(met.iter().map(|m| m.face).collect::<Vec<_>>(), vec![0]);
        for p in &met[0].points {
            assert!(
                (p[0] - 30.0).abs() < 1e-9 && p[1] > 5.0 && p[1] < 11.0,
                "{p:?}"
            );
        }
    }

    /// The continuation is x = 5/8 s(s-6)^2, y = 2s, extruded over z = 0..20.
    /// It enters and leaves the half-height block before reaching the full-height wall.
    /// The kept region must not wrap around that first contact, even after two turns.
    #[test]
    fn a_folded_extension_cannot_resume_behind_a_partial_stop() {
        use crate::extend::{extend_sheet, Continuation};

        all_fixes();
        for (sign, top) in [(1.0, 10.0), (-1.0, 10.0), (1.0, 20.0), (1.0, 25.0)] {
            let points = [
                [18.0, -2.0, 0.0, 1.0],
                [18.0, -17.0, 0.0, 1.0],
                [18.0, -45.0, 0.0, 1.0],
                [-38.0, -45.0, 0.0, 1.0],
                [-43.75, -8.0 / 3.0, 0.0, 1.0],
                [-17.5, -4.0 / 3.0, 0.0, 1.0],
                [-7.5, -2.0 / 3.0, 0.0, 1.0],
                [0.0, 0.0, 0.0, 1.0],
            ];
            let short = extrude(
                &[Curve::Nurbs {
                    degree: 3,
                    points: points
                        .into_iter()
                        .map(|[x, y, z, w]| [sign * x, y, z, w])
                        .collect(),
                    knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0],
                }],
                [0.0, 0.0, 1.0],
                20.0,
                0.0,
                DraftCorner::Curvature,
                false,
            )
            .unwrap();
            let (_, order) = short.to_record().unwrap();
            let start = (0..order.edges.len())
                .find(|&i| {
                    short
                        .edge_closest_point(&order, i, [0.0, 0.0, 10.0])
                        .unwrap()
                        .is_some_and(|p| p.distance < 1e-6)
                })
                .unwrap();
            let inside = short.face_internal_points(&order).unwrap();
            // To s=8 the length is at most total variation in x plus y:
            // 20+20+20+16=76. Thus 100 reaches past the wall.
            let long = extend_sheet(&short, &order, start, 100.0, Continuation::Natural).unwrap();
            let block_x = if sign > 0.0 { 15.0 } else { -22.0 };
            let wall_x = if sign > 0.0 { 12.0 } else { -30.0 };
            let target = union_all(vec![
                make_box([block_x, 0.0, -5.0], [7.0, 9.0, top + 5.0]).unwrap(),
                make_box([wall_x, 13.0, -5.0], [18.0, 9.0, 30.0]).unwrap(),
                make_box([block_x, 0.0, -5.0], [7.0, 22.0, 4.0]).unwrap(),
            ])
            .unwrap();
            let (_, order) = long.to_record().unwrap();
            let result = stop_extension(&long, &order, &BTreeSet::new(), &short, &inside, &target);
            if top < 20.0 {
                assert!(
                    matches!(result, Err(Error::Unsupported(m)) if m.contains("runs on past the side")),
                    "sign={sign}, top={top}"
                );
            } else {
                let stopped = result.unwrap().unwrap();
                let (body, _) = Body::from_record(&stopped.record, false).unwrap();
                // Both full-height neighbours stop at the first x=15 crossing.
                // x(.93)=14.940973125 < 15 < x(.94)=15.042115, so 1.86 < y < 1.88.
                // This arc has increasing x,y: 15 < length < 15+1.88.
                // The added area is 20 times that length.
                let added = body.mass_properties(1e-6).unwrap().area
                    - short.mass_properties(1e-6).unwrap().area;
                assert!(added > 300.0 && added < 337.6, "{added}");
                let (_, hi) = body.bounds().unwrap();
                assert!(hi[1] > 1.86 && hi[1] < 1.88, "{hi:?}");
                assert!((hi[2] - 20.0).abs() < 1e-6, "{hi:?}");
            }
        }
    }

    /// SolidCraft #41759: a hooked sheet `(16, 3) -> (16, 20) -> (-10, 20) -> (-10, 0) -> (0, 0)`,
    /// 20 high, extended from `(0, 0)` in +X past a half-height block at `x = 7..9` to a full-height
    /// wall at `x = 20`: the hook's unrelated far end at `(16, 3)` is closer in 3D to `x = 9` than
    /// the extended edge `(0, 0)` is, but `stop_extension` must still refuse the strip running past
    /// the block's far side (in both natural and sewn-strip/law form), and `faces_met_first` must
    /// report only the block's near face at `x = 7`, never its far face at `x = 9`.
    #[test]
    fn a_hooked_sheet_stops_at_a_block_instead_of_continuing_behind_it() {
        all_fixes();
        let make_hook = |end_x: f64| -> Body {
            let pts = [
                [16.0, 3.0],
                [16.0, 20.0],
                [-10.0, 20.0],
                [-10.0, 0.0],
                [end_x, 0.0],
            ];
            let curves: Vec<Curve> = pts
                .windows(2)
                .map(|w| Curve::Line {
                    start: [w[0][0], w[0][1], 0.0],
                    end: [w[1][0], w[1][1], 0.0],
                })
                .collect();
            extrude(
                &curves,
                [0.0, 0.0, 1.0],
                20.0,
                0.0,
                DraftCorner::Curvature,
                false,
            )
            .unwrap()
        };
        let short = make_hook(0.0);
        let long_natural = make_hook(28.0);
        let strip = extrude(
            &[Curve::Line {
                start: [0.0, 0.0, 0.0],
                end: [28.0, 0.0, 0.0],
            }],
            [0.0, 0.0, 1.0],
            20.0,
            0.0,
            DraftCorner::Curvature,
            false,
        )
        .unwrap();
        let long_law = crate::stitch::sew(&[&short, &strip], 1e-6).unwrap().body;
        let inside = [
            [16.0, 11.5, 10.0],
            [3.0, 20.0, 10.0],
            [-10.0, 10.0, 10.0],
            [-5.0, 0.0, 10.0],
        ];
        let b1 = make_box([7.0, -5.0, -5.0], [2.0, 7.0, 15.0]).unwrap();
        let b2 = make_box([9.0, -5.0, -5.0], [11.0, 7.0, 4.0]).unwrap();
        let b3 = make_box([20.0, -5.0, -5.0], [6.0, 7.0, 30.0]).unwrap();
        let target = union_all(vec![b1, b2, b3]).unwrap();
        let (_, target_order) = target.to_record().unwrap();

        for (label, long) in [("natural", &long_natural), ("law", &long_law)] {
            let (_, order) = long.to_record().unwrap();
            let err = stop_extension(long, &order, &BTreeSet::new(), &short, &inside, &target)
                .unwrap_err();
            assert!(
                matches!(&err, Error::Unsupported(m) if m.contains("runs on past the side")),
                "{label}: expected runs-on-past refusal, got {err:?}"
            );
        }

        // Before the far wall at x = 20, `faces_met_first` must report only the block's near face
        // at x = 7, never its far face at x = 9.
        let mid_natural = make_hook(14.0);
        let (_, mid_order) = mid_natural.to_record().unwrap();
        let near = target
            .face_at(&target_order, [7.0, 0.0, 5.0], 1e-6)
            .unwrap()
            .unwrap();
        let met = faces_met_first(
            &mid_natural,
            &mid_order,
            &short,
            &inside,
            &target,
            &target_order,
        )
        .unwrap();
        let met_faces: Vec<usize> = met.iter().map(|m| m.face).collect();
        assert_eq!(met_faces, vec![near], "only x = 7 face should be met first");

        // A full-height block at x = 7..9 still stops the hooked sheet cleanly at x = 7.
        let full_block = make_box([7.0, -5.0, -5.0], [2.0, 7.0, 30.0]).unwrap();
        let (_, nat_order) = long_natural.to_record().unwrap();
        let stopped = stop_extension(
            &long_natural,
            &nat_order,
            &BTreeSet::new(),
            &short,
            &inside,
            &full_block,
        )
        .unwrap()
        .expect("full-height block should stop the hooked sheet");
        let (kept_body, _) = Body::from_record(&stopped.record, false).unwrap();
        let area = kept_body.mass_properties(1e-6).unwrap().area;
        // Original hook: (17 + 26 + 20 + 10) * 20 = 1460 mm^2; extended strip 0..7: 7 * 20 = 140 mm^2.
        assert!(
            (area - 1600.0).abs() < 1e-3,
            "expected 1600 mm^2 stopped at x = 7, got {area}"
        );
    }

    /// SolidCraft #41766: a sheet body with a wall at `x = 40` that turns back into a fin at
    /// `x = 30` covering only `y = 15..20` of a `20 x 20` sheet imprints a slit edge inside the
    /// kept face (`x = 0..40`). Both `stop_extension` and `stop_at_bodies` must check every edge
    /// use of that slit on the face and refuse running past the fin.
    #[test]
    fn a_slit_fin_in_front_of_a_wall_refuses_running_past_it() {
        all_fixes();
        let short = sheet([0.0, 0.0, 0.0], [0.0, 20.0, 0.0], [1.0, 0.0, 0.0], 20.0);
        let long_natural = sheet([0.0, 0.0, 0.0], [0.0, 20.0, 0.0], [1.0, 0.0, 0.0], 50.0);
        let strip = sheet([20.0, 0.0, 0.0], [20.0, 20.0, 0.0], [1.0, 0.0, 0.0], 30.0);
        let long_law = crate::stitch::sew(&[&short, &strip], 1e-6).unwrap().body;
        let pts = [[30.0, 15.0], [30.0, 22.0], [40.0, 22.0], [40.0, -2.0]];
        let curves: Vec<Curve> = pts
            .windows(2)
            .map(|w| Curve::Line {
                start: [w[0][0], w[0][1], -2.0],
                end: [w[1][0], w[1][1], -2.0],
            })
            .collect();
        let fin_and_wall = extrude(
            &curves,
            [0.0, 0.0, 1.0],
            4.0,
            0.0,
            DraftCorner::Curvature,
            false,
        )
        .unwrap();
        let inside = [[10.0, 10.0, 0.0]];

        for (label, long) in [("natural", &long_natural), ("law", &long_law)] {
            let (_, order) = long.to_record().unwrap();
            let err = stop_extension(
                long,
                &order,
                &BTreeSet::new(),
                &short,
                &inside,
                &fin_and_wall,
            )
            .unwrap_err();
            assert!(
                matches!(&err, Error::Unsupported(m) if m.contains("runs on past the side")),
                "{label}: expected runs-on-past refusal across fin slit, got {err:?}"
            );
        }

        // Same slit check for `stop_at_bodies` (surface extrude To Next).
        let (_, nat_order) = long_natural.to_record().unwrap();
        let err = stop_at_bodies(
            &long_natural,
            &nat_order,
            &[&fin_and_wall],
            &[[0.0, 0.0, 0.0]],
            [1.0, 0.0, 0.0],
        )
        .unwrap_err();
        assert!(
            matches!(&err, Error::Unsupported(m) if m.contains("runs on past the side")),
            "stop_at_bodies: expected runs-on-past refusal across fin slit, got {err:?}"
        );
    }

    /// Hostile input is refused, not a crash.
    #[test]
    fn hostile_stops_are_refused() {
        all_fixes();
        let up = [0.0, 0.0, 1.0];
        let wall = sheet([0.0; 3], [10.0, 0.0, 0.0], up, 50.0);
        let (_, order) = wall.to_record().unwrap();
        let slab = make_box([-1.0, -1.0, 20.0], [12.0, 2.0, 2.0]).unwrap();
        let starts = [[0.0; 3]];
        for (starts, along) in [
            (&[][..], up),
            (&starts[..], [0.0; 3]),
            (&starts[..], [f64::INFINITY, 0.0, 1.0]),
            (&starts[..], [f64::NAN, 0.0, 1.0]),
            (&[[f64::NAN, 0.0, 0.0]][..], up),
        ] {
            assert_eq!(
                stop_at_bodies(&wall, &order, &[&slab], starts, along).unwrap_err(),
                Error::Argument
            );
        }
    }

    /// What [`extrude_to_next`] kept, or the test fails with what it found.
    fn next_of(prism: &Body, bodies: &[&Body], along: [f64; 3]) -> ToNext {
        let (_, order) = prism.to_record().unwrap();
        let orders: Vec<Order> = bodies.iter().map(|b| b.to_record().unwrap().1).collect();
        let with: Vec<(&Body, &Order)> = bodies.iter().copied().zip(orders.iter()).collect();
        extrude_to_next(prism, &order, &with, along).unwrap()
    }

    /// The kept solid's volume, its hit bodies and whether it started inside.
    #[track_caller]
    fn kept(t: ToNext) -> (f64, Vec<usize>, bool) {
        let ToNext::Stopped(n) = t else {
            panic!("not stopped: {t:?}");
        };
        let (b, _) = Body::from_record(&n.record, true).unwrap();
        assert_eq!(n.from.len(), n.record.faces.len());
        (b.volume(1e-9).unwrap(), n.hit, n.inside)
    }

    /// What [`prism_to_next`] finds for the `prism` that starts at its face through `start` and
    /// ends at its face through `far`, or in its edge there where its sides meet.
    fn next_between(
        prism: &Body,
        [start, far]: [[f64; 3]; 2],
        bodies: &[&Body],
        along: [f64; 3],
    ) -> ToNext {
        let (record, order) = prism.to_record().unwrap();
        let tip: Vec<usize> = (0..record.edges.len())
            .filter(|&e| points_meet(prism.edge_middle(&order, e).unwrap(), far, 1e-9).unwrap())
            .collect();
        let face = |p| prism.face_at(&order, p, 1e-9).unwrap().unwrap();
        let ends = PrismEnds {
            start: vec![face(start)],
            far: if tip.is_empty() {
                vec![face(far)]
            } else {
                Vec::new()
            },
            tip,
        };
        let orders: Vec<Order> = bodies.iter().map(|b| b.to_record().unwrap().1).collect();
        let with: Vec<(&Body, &Order)> = bodies.iter().copied().zip(orders.iter()).collect();
        prism_to_next(prism, &order, &ends, &with, along).unwrap()
    }

    /// Extruding a parallelogram across the wall thickness produces a prism
    /// whose start and end are oblique to its growth. At y = 10 the run from
    /// x = 0..20 has shifted 7.5 mm. Only the shifted span fits the support.
    #[test]
    fn a_prism_to_next_can_start_at_an_oblique_cap() {
        all_fixes();
        let a = [0.0; 3];
        let b = [20.0, 0.0, 0.0];
        let c = [50.0, 40.0, 0.0];
        let d = [30.0, 40.0, 0.0];
        let profile =
            [(a, b), (b, c), (c, d), (d, a)].map(|(start, end)| Curve::Line { start, end });
        let wall = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            2.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let stop = make_box([7.0, 10.0, -1.0], [24.0, 4.0, 4.0]).unwrap();
        let ends = [[10.0, 0.0, 1.0], [40.0, 40.0, 1.0]];
        let (volume, hit, inside) = kept(next_between(&wall, ends, &[&stop], [0.6, 0.8, 0.0]));
        assert!(
            (volume - 20.0 * 10.0 * 2.0).abs() < 1e-6 && hit == [0] && !inside,
            "{volume} {hit:?}"
        );
    }

    /// tan 2 degrees, the double nearest it (ops computes no trigonometry, its tests included).
    const TAN_TWO: f64 = 0.034_920_769_491_747_73;

    /// A wall 20 long (x), drawn at y = 0 and run to y = `end`, 2 thick (z) at y = 0. Both long
    /// sides tilt by `slope` = tan(draft) about y = 0, so its section is |z| <= 1 + y slope: a
    /// triangle where `end` is where they meet, y = -1 / slope.
    fn drafted_wall(slope: f64, end: f64) -> Body {
        let half = 1.0 + end * slope;
        let mut corners = vec![[0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [0.0, end, -half]];
        if half > 1e-12 {
            corners.push([0.0, end, half]);
        }
        let next = corners.iter().cycle().skip(1);
        let section: Vec<Curve> = corners
            .iter()
            .zip(next)
            .map(|(&start, &end)| Curve::Line { start, end })
            .collect();
        let along_run = [1.0, 0.0, 0.0];
        extrude(&section, along_run, 20.0, 0.0, DraftCorner::Curvature, true).unwrap()
    }

    /// The tilted sides of a drafted wall face partly along the travel or partly against it, but
    /// are no caps. With a first support at y = 10 and a second at y = 20 only the run up to the
    /// first is kept: 20 times the integral of 2 + 2 y slope from 0 to 10, 400 + 2000 slope. The
    /// same where the wall narrows to an edge at y = 1 / tan 2 deg = 28.6 instead of a far cap.
    #[test]
    fn a_drafted_prism_to_next_keeps_nothing_behind_its_first_stop() {
        all_fixes();
        let stop = make_box([-1.0, 10.0, -5.0], [22.0, 4.0, 10.0]).unwrap();
        let behind = make_box([-1.0, 20.0, -5.0], [22.0, 4.0, 10.0]).unwrap();
        let slope = TAN_TWO;
        for (slope, end) in [(slope, 26.0), (-slope, 26.0), (-slope, 1.0 / slope)] {
            let wall = drafted_wall(slope, end);
            let ends = [[10.0, 0.0, 0.0], [10.0, end, 0.0]];
            let found = next_between(&wall, ends, &[&stop, &behind], [0.0, 1.0, 0.0]);
            let (volume, hit, inside) = kept(found);
            assert!(
                (volume - (400.0 + 2000.0 * slope)).abs() < 1e-6 && hit == [0] && !inside,
                "{slope} {end}: {volume} {hit:?}"
            );
        }
    }

    /// A wall narrowing to an edge at y = 1 / tan 2 deg that is not stopped all along its run
    /// before that edge has missed, as one that runs on to its far cap has: a support behind the
    /// edge, or one across half of the run only.
    #[test]
    fn a_prism_to_next_that_narrows_to_an_edge_first_has_missed() {
        all_fixes();
        let slope = TAN_TWO;
        let end = 1.0 / slope;
        let wall = drafted_wall(-slope, end);
        let ends = [[10.0, 0.0, 0.0], [10.0, end, 0.0]];
        let behind = make_box([-1.0, 30.0, -5.0], [22.0, 4.0, 10.0]).unwrap();
        let half = make_box([-1.0, 10.0, -5.0], [11.0, 4.0, 10.0]).unwrap();
        for body in [&behind, &half] {
            let found = next_between(&wall, ends, &[body], [0.0, 1.0, 0.0]);
            let ToNext::Missed { near } = found else {
                panic!("not missed: {found:?}");
            };
            assert!((near[1] - end).abs() < 1e-9, "{near:?}");
        }
    }

    /// What [`wall_to_next`] finds for a wall 2 thick (y = 19 to 21) from the line x = `run` at
    /// z = 15, run on by 40 along `along`, with an overlap of `overlap`.
    fn wall_over(run: [f64; 2], along: [f64; 3], overlap: f64, bodies: &[&Body]) -> ToNext {
        let far = |x: f64, y: f64| [x + 40.0 * along[0], y, 15.0 + 40.0 * along[2]];
        let wall = |[a, b]: [f64; 2]| {
            let corners = [[a, 19.0, 15.0], [b, 19.0, 15.0], far(b, 19.0), far(a, 19.0)];
            let next = corners.into_iter().cycle().skip(1);
            let lines = corners.into_iter().zip(next);
            let section: Vec<Curve> = lines
                .map(|(start, end)| Curve::Line { start, end })
                .collect();
            let across = [0.0, 1.0, 0.0];
            let wall = extrude(&section, across, 2.0, 0.0, DraftCorner::Curvature, true).unwrap();
            let (_, order) = wall.to_record().unwrap();
            let face = |p| wall.face_at(&order, p, 1e-9).unwrap().unwrap();
            let end = |x: f64| face([x + 20.0 * along[0], 20.0, 15.0 + 20.0 * along[2]]);
            let middle = 0.5 * (a + b);
            let ends = PrismEnds {
                start: vec![face([middle, 20.0, 15.0])],
                far: vec![face(far(middle, 20.0))],
                tip: Vec::new(),
            };
            let sides = [end(a), end(b)];
            (wall, order, ends, sides)
        };
        let (prism, order, ends, sides) = wall(run);
        let (longer, lorder, _, longer_sides) = wall([run[0] - 90.0, run[1] + 90.0]);
        let wall = Wall {
            prism: (&prism, &order),
            ends: &ends,
            sides: &sides,
            longer: (&longer, &lorder),
            longer_sides: &longer_sides,
            line: run.map(|x| [x, 20.0, 15.0]),
            overlap,
        };
        let orders: Vec<Order> = bodies.iter().map(|b| b.to_record().unwrap().1).collect();
        let with: Vec<(&Body, &Order)> = bodies.iter().copied().zip(orders.iter()).collect();
        wall_to_next(&wall, &with, along).unwrap()
    }

    /// A 40 x 40 plate from z = 5 - `deep` up to z = 5, with holes of these `[x, y, radius]`.
    fn plate_with_holes(deep: f64, holes: &[[f64; 3]]) -> Body {
        let plate = make_box([0.0, 0.0, 5.0 - deep], [40.0, 40.0, deep]).unwrap();
        holes.iter().fold(plate, |plate, &[x, y, r]| {
            let hole = make_cylinder([x, y, -5.0], r, 20.0).unwrap();
            boolean(plate, hole, BooleanOp::Subtract).unwrap().unwrap()
        })
    }

    /// asin(1 / 3), the double nearest it.
    const ASIN_THIRD: f64 = 0.339_836_909_454_121_94;

    /// A wall 20 x 2 falls 10 onto a plate: 400. Over a hole it ends 1 past the plate's top, which
    /// adds the hole's part under the wall: pi r r for a small hole wherever it is, half of that
    /// under the wall's end, and for a hole of radius 3 the strip 2 wide of its disc,
    /// 2 (2 sqrt 2 + 9 asin(1 / 3)). In a plate 1 thick it ends halfway, and a body behind the plate
    /// adds nothing. Leaning 3 along the line for 4 down it goes 0.8 deep into a hole.
    #[test]
    fn a_wall_over_a_hole_ends_past_the_face_beside_it() {
        all_fixes();
        let small = std::f64::consts::PI * 0.09;
        let strip = 2.0 * (2.0 * std::f64::consts::SQRT_2 + 9.0 * ASIN_THIRD);
        let down = [0.0, 0.0, -1.0];
        let lean = [0.6, 0.0, -0.8];
        for (deep, holes, along, more) in [
            (5.0, vec![[20.0, 20.0, 0.3]], down, small),
            (5.0, vec![[17.3, 20.0, 0.3]], down, small),
            (5.0, vec![[10.0, 20.0, 0.3]], down, 0.5 * small),
            (5.0, vec![[20.0, 20.0, 3.0]], down, strip),
            (
                5.0,
                vec![[14.0, 20.0, 0.3], [20.0, 20.0, 3.0]],
                down,
                small + strip,
            ),
            (1.0, vec![[20.0, 20.0, 0.3]], down, 0.5 * small),
            (5.0, vec![[30.0, 20.0, 0.3]], lean, 0.8 * small),
            (5.0, vec![[27.3, 20.0, 0.3]], lean, 0.8 * small),
            (
                5.0,
                vec![[24.0, 20.0, 0.3], [30.0, 20.0, 3.0]],
                lean,
                0.8 * (small + strip),
            ),
        ] {
            let plate = plate_with_holes(deep, &holes);
            let behind = make_box([0.0, 0.0, -20.0], [80.0, 40.0, 10.0]).unwrap();
            for bodies in [vec![&plate], vec![&behind, &plate]] {
                let found = wall_over([10.0, 30.0], along, 1.0, &bodies);
                let ToNext::Stopped(next) = &found else {
                    panic!("{deep} {holes:?} {along:?}: {found:?}");
                };
                let ends = next
                    .from
                    .iter()
                    .filter(|f| **f == NextFace::Opening)
                    .count();
                assert_eq!(ends, holes.len(), "{deep} {holes:?} {along:?}");
                let (volume, hit, inside) = kept(found);
                assert!(
                    (volume - 400.0 - more).abs() < 1e-6 && hit == [bodies.len() - 1] && !inside,
                    "{deep} {holes:?} {along:?}: {volume} {hit:?}, not {}",
                    400.0 + more
                );
            }
        }
    }

    /// The same wall over two posts with tops at z = 5 bridges the gap between them, 1 deep: 10 x 2
    /// more. Its end may lie in the gap (15 of it) when a post follows beyond. Where nothing does,
    /// or beside a hole one end lies past the plate's edge, that end stands on nothing.
    #[test]
    fn a_wall_ends_in_an_opening_only_where_the_bodies_go_on_beyond_it() {
        all_fixes();
        let down = [0.0, 0.0, -1.0];
        let post = |x: f64| make_box([x, 0.0, -10.0], [10.0, 40.0, 15.0]).unwrap();
        let run = [10.0, 30.0];
        for (other, more) in [(25.0, 20.0), (35.0, 30.0)] {
            let posts = union_all(vec![post(5.0), post(other), {
                make_box([5.0, 0.0, -12.0], [other + 5.0, 40.0, 2.0]).unwrap()
            }]);
            // (The floor between the posts, at z = -10, is met first: 15 lower than their tops.)
            let (volume, ..) = kept(wall_over(run, down, 1.0, &[&posts.unwrap()]));
            assert!(
                (volume - 400.0 - 15.0 * more).abs() < 1e-6,
                "{other}: {volume}"
            );
            let (one, two) = (post(5.0), post(other));
            let found = wall_over(run, down, 1.0, &[&one, &two]);
            let (volume, ..) = kept(found);
            assert!((volume - 400.0 - more).abs() < 1e-6, "{other}: {volume}");
        }
        for (run, body) in [
            (run, post(5.0)),
            ([10.0, 50.0], plate_with_holes(5.0, &[])),
            ([10.0, 50.0], plate_with_holes(5.0, &[[20.0, 20.0, 0.3]])),
            ([-10.0, 30.0], plate_with_holes(5.0, &[[20.0, 20.0, 3.0]])),
        ] {
            let found = wall_over(run, down, 1.0, &[&body]);
            assert!(matches!(found, ToNext::Missed { .. }), "{run:?}: {found:?}");
        }
    }

    /// A 10 x 10 column from z = 0 run up To Next ends on the first face it meets: the volumes
    /// are its section times the height up to that face.
    #[test]
    fn a_prism_to_next_ends_at_the_first_face_in_its_way() {
        all_fixes();
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-6 * b.abs().max(1.0);
        let up = [0.0, 0.0, 1.0];
        let column = make_box([0.0; 3], [10.0, 10.0, 50.0]).unwrap();
        // A slab across it at z = 20 to 22: 10 x 10 x 20, the end on the slab.
        let slab = make_box([-1.0, -1.0, 20.0], [12.0, 12.0, 2.0]).unwrap();
        let (v, hit, inside) = kept(next_of(&column, &[&slab], up));
        assert!(close(v, 2000.0) && hit == [0] && !inside, "{v} {hit:?}");
        // A nearer slab at z = 8 ends it there, whichever comes first.
        let low = make_box([-1.0, -1.0, 8.0], [12.0, 12.0, 1.0]).unwrap();
        let (v, hit, _) = kept(next_of(&column, &[&slab, &low], up));
        assert!(close(v, 800.0) && hit == [1], "{v} {hit:?}");
        let (v, hit, _) = kept(next_of(&column, &[&low, &slab], up));
        assert!(close(v, 800.0) && hit == [0], "{v} {hit:?}");
        // Run down from z = 30 over a block stepped from a top at 20 (x < 5) to one at 10:
        // 5 x 10 x 10 + 5 x 10 x 20.
        let down = [0.0, 0.0, -1.0];
        let column = make_box([0.0, 0.0, -20.0], [10.0, 10.0, 50.0]).unwrap();
        let step = union_all(vec![
            make_box([-1.0, -1.0, 0.0], [12.0, 12.0, 10.0]).unwrap(),
            make_box([-1.0, -1.0, 0.0], [6.0, 12.0, 20.0]).unwrap(),
        ])
        .unwrap();
        let (v, hit, _) = kept(next_of(&column, &[&step], down));
        assert!(close(v, 1500.0) && hit == [0], "{v} {hit:?}");
        // A round column of radius 7 down from z = 30 onto a frustum, radius 10 at z = 0 to 5
        // at z = 10 (its side at z = 2 (10 - r)): 20 x 25 pi = 500 pi over the top disc and
        // 2 pi r (10 + 2 r) dr from 5 to 7 = 1592 pi / 3 over the ring, 3092 pi / 3 in all.
        let round = make_cylinder([0.0, 0.0, -20.0], 7.0, 50.0).unwrap();
        let cone = make_cone([0.0; 3], 10.0, 5.0, 10.0).unwrap();
        let (v, hit, _) = kept(next_of(&round, &[&cone], down));
        assert!(
            close(v, 3092.0 * std::f64::consts::PI / 3.0) && hit == [0],
            "{v}"
        );
        // The prism and the bodies are unchanged.
        assert_eq!(slab.counts().unwrap()[0], 6);
    }

    /// Extrude To Next stops on a revolved B-spline vase, while refusing a boss that runs past
    /// the vase's silhouette.
    #[test]
    fn a_prism_to_next_stops_on_a_revolved_spline() {
        use crate::sweep::{revolve, Curve};
        use std::f64::consts::PI;
        all_fixes();

        // The vase: a quadratic Bezier r(t) from 10 at z = 0, peaking at r = 12 at z = 10, back
        // to 10 at z = 20.
        let vase_profile = vec![
            Curve::Line {
                start: [0.0, 0.0, 0.0],
                end: [10.0, 0.0, 0.0],
            },
            Curve::Nurbs {
                degree: 2,
                points: vec![
                    [10.0, 0.0, 0.0, 1.0],
                    [14.0, 0.0, 10.0, 1.0],
                    [10.0, 0.0, 20.0, 1.0],
                ],
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            },
            Curve::Line {
                start: [10.0, 0.0, 20.0],
                end: [0.0, 0.0, 20.0],
            },
            Curve::Line {
                start: [0.0, 0.0, 20.0],
                end: [0.0, 0.0, 0.0],
            },
        ];
        let vase = revolve(&vase_profile, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, true).unwrap();
        let vase_boss = make_box([-20.0, -3.0, 6.0], [40.0, 6.0, 8.0]).unwrap();
        let (v, hit, inside) = kept(next_of(&vase_boss, &[&vase], [1.0, 0.0, 0.0]));
        // On z in [6, 14], r in [11.68, 12.0]; on y in [-3, 3], x in [-12.0, -sqrt(11.68^2 - 9)]
        // (~ -11.29), so length in [8.0, 8.71], area = 48 -> volume in [384, 419].
        assert!(
            (384.0..=419.0).contains(&v) && hit == [0] && !inside,
            "vase side boss: {v}"
        );

        // A boss running past the vase's silhouette to a backstop slab is refused as
        // RunsOnPast (the revolved wall turns past 90°).
        let backstop = make_box([16.0, -20.0, 0.0], [4.0, 40.0, 20.0]).unwrap();
        let past_boss = make_box([-20.0, 8.0, 7.0], [50.0, 6.0, 6.0]).unwrap();
        assert!(
            matches!(
                next_of(&past_boss, &[&vase, &backstop], [1.0, 0.0, 0.0]),
                ToNext::RunsOnPast { body: 0, .. }
            ),
            "boss grazing past vase silhouette should be refused as RunsOnPast"
        );
    }

    /// A profile that starts inside a body runs on to the face it leaves by; one that starts
    /// partly inside, or that meets no body somewhere, or that runs on past a body's side, is
    /// refused.
    #[test]
    fn a_prism_to_next_from_inside_and_its_refusals() {
        all_fixes();
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-6 * b.abs().max(1.0);
        let up = [0.0, 0.0, 1.0];
        let column = make_box([0.0; 3], [10.0, 10.0, 50.0]).unwrap();
        // Inside a block from z = -5 to 15: kept up to 15, 10 x 10 x 15.
        let block = make_box([-1.0, -1.0, -5.0], [12.0, 12.0, 20.0]).unwrap();
        let (v, _, inside) = kept(next_of(&column, &[&block], up));
        assert!(close(v, 1500.0) && inside, "{v}");
        // Started on the block's bottom face, z = 0 to 15: the same.
        let flush = make_box([-1.0, -1.0, 0.0], [12.0, 12.0, 15.0]).unwrap();
        let (v, _, inside) = kept(next_of(&column, &[&flush], up));
        assert!(close(v, 1500.0) && inside, "{v}");
        // Inside a block under half of it only (x < 5): refused as mixed.
        let half_in = make_box([-1.0, -1.0, -5.0], [6.0, 12.0, 20.0]).unwrap();
        assert!(matches!(next_of(&column, &[&half_in], up), ToNext::Mixed));
        // The same for a cut: the half inside is kept up to 15, 5 x 10 x 15; the half in air
        // is left out.
        let (order, border) = (
            column.to_record().unwrap().1,
            half_in.to_record().unwrap().1,
        );
        let (v, _, inside) =
            kept(cut_to_next(&column, &order, &[(&half_in, &border)], up).unwrap());
        assert!(close(v, 750.0) && inside, "{v}");
        // A slab over half of it only: the other half runs on to the far cap at z = 50.
        let half = make_box([-1.0, -1.0, 20.0], [6.0, 12.0, 2.0]).unwrap();
        match next_of(&column, &[&half], up) {
            ToNext::Missed { near } => assert!(close(near[2], 50.0), "{near:?}"),
            t => panic!("{t:?}"),
        }
        // That slab under a whole one at z = 30: the half beside the slab runs on past its
        // side, over its top face (which faces away from the start). Refused, naming that face.
        let lid = make_box([-1.0, -1.0, 30.0], [12.0, 12.0, 2.0]).unwrap();
        let (record, order) = half.to_record().unwrap();
        match next_of(&column, &[&half, &lid], up) {
            ToNext::RunsOnPast { body, face } => {
                assert_eq!(body, 0);
                let angle = half
                    .face_normal_angle_interval(&order, face, up)
                    .unwrap()
                    .unwrap();
                assert!(
                    angle[0] < std::f64::consts::FRAC_PI_2,
                    "{angle:?} {}",
                    record.faces.len()
                );
            }
            t => panic!("{t:?}"),
        }
        // No body, or a direction of no length: an argument error.
        let (_, order) = column.to_record().unwrap();
        assert_eq!(
            extrude_to_next(&column, &order, &[], up).unwrap_err(),
            Error::Argument
        );
        let (_, border) = block.to_record().unwrap();
        assert_eq!(
            extrude_to_next(&column, &order, &[(&block, &border)], [0.0; 3]).unwrap_err(),
            Error::Argument
        );
    }

    /// A round column run down over the top of a ball stops on it, however wide a cap of it lies under
    /// the column (#40855): with the ball's top at z = 0 and its radius 15, a column of radius `a` from
    /// z = 6 holds `21 pi a^2 - 2 pi / 3 (15^3 - (15^2 - a^2)^(3/2))`. One wider than the ball misses it.
    #[test]
    fn a_prism_to_next_stops_on_a_ball_under_all_of_it() {
        use std::f64::consts::PI;
        all_fixes();
        let down = [0.0, 0.0, -1.0];
        let ball = crate::make_sphere([0.0, 0.0, -15.0], 15.0).unwrap();
        let column = |x: f64, a: f64| make_cylinder([x, 0.0, -40.0], a, 46.0).unwrap();
        // each with the root of `15^2 - a^2`
        for (a, root) in [(4.2, 14.4), (9.0, 12.0), (12.0, 9.0), (14.4, 4.2)] {
            let (v, hit, inside) = kept(next_of(&column(0.0, a), &[&ball], down));
            let want = 21.0 * PI * a * a - 2.0 * PI / 3.0 * (3375.0 - root * root * root);
            assert!(
                (v - want).abs() < 1e-6 * want && hit == [0] && !inside,
                "{a}: {v} against {want}"
            );
        }
        // from a direction along no axis of the ball too
        let ball = crate::make_sphere([0.0; 3], 15.0).unwrap();
        for (a, root) in [(9.0, 12.0), (12.0, 9.0), (14.4, 4.2)] {
            let tilted = make_cylinder([0.0, 0.0, -25.0], a, 46.0).unwrap();
            let (one, two) = (1.0 / 3.0, 2.0 / 3.0);
            tilted
                .transform(&[
                    [two, -one, two, 0.0],
                    [two, two, -one, 0.0],
                    [-one, two, two, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ])
                .unwrap();
            let (v, hit, inside) = kept(next_of(&tilted, &[&ball], [one, -two, -two]));
            let want = 21.0 * PI * a * a - 2.0 * PI / 3.0 * (3375.0 - root * root * root);
            assert!(
                (v - want).abs() < 1e-6 * want && hit == [0] && !inside,
                "tilted {a}: {v} against {want}"
            );
        }
        let ball = crate::make_sphere([0.0, 0.0, -15.0], 15.0).unwrap();
        for (x, a) in [(0.0, 16.0), (8.0, 9.0)] {
            assert!(matches!(
                next_of(&column(x, a), &[&ball], down),
                ToNext::Missed { .. }
            ));
        }
    }

    /// A prism run perpendicular to a ring torus's axis stops on its near side and even at an
    /// exact 90-degree tangent crest on a circular fillet blend, while a prism that runs past the
    /// crest over the body is refused.
    #[test]
    fn a_prism_to_next_stops_on_a_ring_torus_and_its_tangent_crest() {
        all_fixes();
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-5 * b.abs().max(1.0);
        let right = [1.0, 0.0, 0.0];
        // Box x -30..0, y -4..4, z 0.5..5.5 run +X onto the -X side of a ring torus about +Z
        // (major 20, minor 6): integral over [-4, 4] x [0.5, 5.5] of
        // 30 - sqrt((20 + sqrt(36 - z^2))^2 - y^2) = 208.535821...
        let torus = crate::make_torus([0.0; 3], 20.0, 6.0).unwrap();
        let column = make_box([-30.0, -4.0, 0.5], [30.0, 8.0, 5.0]).unwrap();
        let (v, hit, inside) = kept(next_of(&column, &[&torus], right));
        assert!(
            close(v, 208.535_821_195) && hit == [0] && !inside,
            "{v} {hit:?}"
        );

        // Cylinder r = 20, z 0..20 with its top edge rounded at R = 6 (ring torus major 14,
        // minor 6, centred at z = 14). A horizontal cylinder of radius 6 centred at (y = 0,
        // z = 14) run +X from x = -30 grazes the torus crest at (-14, 0, 20) where the outward
        // normal is +Z (exact 90 degrees to +X): integral over the disc y^2 + (z - 14)^2 <= 36 of
        // 30 - sqrt(r(z)^2 - y^2) with r(z) = 20 (z <= 14) and 14 + sqrt(36 - (z - 14)^2)
        // (z > 14) = 1208.407224...
        let filleted = make_cylinder([0.0; 3], 20.0, 20.0).unwrap();
        let (rec, order) = filleted.to_record().unwrap();
        let top_edges: Vec<usize> = (0..rec.edges.len())
            .filter(|&e| (filleted.edge_middle(&order, e).unwrap()[2] - 20.0).abs() < 1e-6)
            .collect();
        assert!(!top_edges.is_empty());
        crate::blend::blend_ordered(
            &filleted,
            &order,
            crate::blend::Blend::Round,
            &top_edges,
            &vec![6.0; top_edges.len()],
            &[],
            crate::blend::Corners::Filled,
            crate::blend::BlendOptions::default(),
        )
        .unwrap();
        let horiz_cyl = |zc: f64, len: f64| {
            let c = make_cylinder([0.0; 3], 6.0, len).unwrap();
            c.transform(&[
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [1.0, 0.0, 0.0, 0.0],
                [-30.0, 0.0, zc, 1.0],
            ])
            .unwrap();
            c
        };
        let tangent_boss = horiz_cyl(14.0, 40.0);
        let (v, hit, inside) = kept(next_of(&tangent_boss, &[&filleted], right));
        assert!(
            close(v, 1_208.407_224_228) && hit == [0] && !inside,
            "{v} {hit:?}"
        );

        // Shifted up by 2 mm (top at z = 22 > 20), the boss runs over the torus crest: missed
        // against the filleted cylinder alone, and runs-on-past when a backstop wall catches it
        // behind the cylinder.
        let high_boss = horiz_cyl(16.0, 40.0);
        assert!(matches!(
            next_of(&high_boss, &[&filleted], right),
            ToNext::Missed { .. }
        ));
        let long_high_boss = horiz_cyl(16.0, 60.0);
        let backstop = make_box([25.0, -15.0, 0.0], [5.0, 30.0, 30.0]).unwrap();
        assert!(matches!(
            next_of(&long_high_boss, &[&filleted, &backstop], right),
            ToNext::RunsOnPast { body: 0, .. }
        ));
    }
}
