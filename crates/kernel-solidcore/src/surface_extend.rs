//! Extend (Surface › Extend): boundary edges of a surface body pushed outward across their
//! face, by a distance, up to a plane, a face or a whole body (natural or law), or (natural only)
//! back to the surface's own bounds. Three ways to continue past an edge, each SMLib's extension of the surface
//! (`smlib_extend_sheet`, `SmBSplineSurface::CreateExtendedSurface`):
//!
//! - natural: the surface itself continued (a B-spline's end spans as their own polynomials,
//!   which keeps a plane, a cylinder or any conic section on itself);
//! - tangent: continued tangent to the surface across the edge (G1);
//! - curvature: continued keeping the surface's curvature across the edge too (G2).
//!
//! The face is extended where it is its surface's whole parameter box and the edge is a whole
//! side of it: the box grows past that side, the sides next to it continue along the surface's
//! parameter lines, and the face stays one face on the extended surface. Edges picked on two
//! sides grow the box on both, meeting at the box's corner. A face trimmed within its surface
//! (the edge not a whole side of its box: a trimmed edge) grows its trim instead: the edge moved
//! out across the surface by the distance, the edges next to it carried along their tangents to
//! meet it, the surface continued past its box (as the mode says) only where the moved edge
//! needs it, and the face stays one face (solidcore-ops' Extend, solidcore's
//! `extend_trim_on_surface`; a plane's trim grows within its plane the same way).
//!
//! A body of several faces grows face by face, each extended alone as above and the faces sewn
//! back together. A side that lengthens is shared with the face next to it: that face grows too,
//! past its edge continuing the picked one, when the two meet tangent along the side (the faces
//! of one smooth surface, a spline's spans extruded, grow as one); across a crease it grows only
//! when that edge is picked as well, and otherwise the extension is refused (it would run past
//! the face beside it), unless the face beside it does not grow and its edge runs on along the
//! side past the side's end (a wall standing on part of a floor's edge, #30988): there the side
//! grows along that edge, the face beside it stays as it is, and the two are sewn along the longer
//! stretch, that face's edge split where the side now ends ([`sewn_along`]); an extension that
//! would run on past the end of that edge, or off it, is refused, and so is one up to a target
//! (not supported yet). The lengthened sides must meet again: faces whose extensions part are
//! refused.
//! Trimmed faces whose moved edges would meet the side they share at different heights (two
//! walls' slanted tops at the edge between the walls) are moved apart only as far as needed
//! (solidcore's `trim_extend::corner`): the side is carried on to the farther of the two points,
//! and the face that falls short moves its edge on, parallel across its surface, to meet it
//! there, so both end on the one shared edge; faces that would part even so are refused with the
//! reason. A face grown farther than the distance by that is grown alone like any other.
//! Faces that shared no edge are not sewn, even where an extension reaches another. Up to a target, the face is extended
//! past it and trimmed back where the target meets it ([`crate::trim_keep`]: SMLib's exact
//! intersection). Up to a whole body, it is cut where it first runs into the body's faces as they
//! are, bounded where they end ([`crate::surface_trim::stop_extension`]); where the body is
//! smaller than the extension, so that part of it would run on past the body, it is cut instead
//! where it first meets the surfaces of the faces it meets first, each extended, as up to one face
//! ([`past_the_body`]). [`extend_surface_growing_target`] grows those faces of a surface body
//! too, so the two meet. Back to the bounds is the face untrimmed to its surface's box
//! ([`crate::untrim`]). A plane's straight edges pushed out with their neighbours lengthened
//! keep the exact planar extension ([`crate::surfaces::extend`]).
//!
//! Refused rather than built: edges between two faces, edges of holes, and a trimmed edge whose
//! trim cannot grow, with solidcore's reason (an edge next to it carried along its tangent never
//! meets the moved edge; the moved edge folds over itself, the distance past its radius of
//! curvature across the surface; the surface cannot be continued where the moved edge runs).
//!
//! A fourth mode, law, builds the extension from the picked edges themselves, not from the
//! surface's box, so a trimmed edge extends too: a ruled strip leaving the edge at a constant
//! angle to the surface (0: tangent), by a distance, up to a plane, a face or sketch curves (the
//! strip alone cut there, the surface never) or up to a whole body (the strip stopped where it
//! first runs into the body's faces), sewn to the surface along the edge. Not back to the
//! surface's bounds: a strip that leaves the surface has no point of them to stop at. See [`ExtendMode::Law`] and the
//! notes at [`law_strip`].

use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::ruled_strip::{Reach, far_tolerance, ruling_angle};
use solidcore_record::Vec3;
use solidcore_record::brep::{self};
use solidcraft_smlib::trim::Continuation;

use crate::body::Body;
use crate::history::{Change, FaceOrigin, FaceProv};
use crate::native::{body_from_smlib_ordered, smlib_body_ordered};
use crate::surface_trim::TrimKeep;
use crate::surfaces::Parts;
use crate::{KernelError, Result, SplitTool, record};

/// Most edge picks.
const MAX_PICKS: usize = 10_000;
/// The longest extension by a distance, in mm (a kilometre).
const MAX_DISTANCE: f64 = 1e6;
/// How far past its edge, in body sizes, an extension up to a target runs before it is trimmed
/// back to the target: a target farther than that is not reached.
const REACH: f64 = 50.0;
/// Samples along an edge that find the edge nearest a pick.
const PICK_SAMPLES: usize = 32;

/// How a surface continues past its edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExtendMode {
    /// The surface itself, continued.
    #[default]
    Natural,
    /// Continued tangent to the surface across the edge (G1).
    Tangent,
    /// Continued keeping the surface's curvature across the edge (G2).
    Curvature,
    /// A strip built from the picked edges themselves, ruled by straight lines leaving each edge
    /// at [`ExtendOptions::angle`] to the surface (0: tangent to it, square to the edge), so a
    /// trimmed edge extends too.
    Law,
}

/// The largest law-extension angle (radians, either way) short of a right angle: at 90° the
/// strip would stand along the surface's normal, no longer an extension of it
/// ([`solidcore_ops::ruled_strip::ANGLE_LIMIT`]).
pub const LAW_ANGLE_LIMIT: f64 = solidcore_ops::ruled_strip::ANGLE_LIMIT;

/// How far an extension goes.
#[derive(Clone, Copy, Debug)]
pub enum ExtendLimit<'a> {
    /// This far from the edge, measured across the surface.
    Distance(f64),
    /// To where it meets a plane, or the surface of a face (extended).
    UpTo(&'a SplitTool<'a>),
    /// To where it first runs into a whole body (natural or law): its faces as they are where they
    /// stop all of the extension; where the body is smaller than the extension, the surfaces of
    /// the faces it meets first, extended (as up to one face). An extension that meets no face of
    /// the body from in front, or runs on past those surfaces too, is refused.
    UpToBody(&'a Body),
    /// Back to the surface's own bounds (natural only), undoing a trim: a free-form surface's
    /// parameter box, an analytic surface's the box of the face's own span.
    Bounds,
}

/// What [`extend_surface`] does.
#[derive(Clone, Copy, Debug)]
pub struct ExtendOptions<'a> {
    pub mode: ExtendMode,
    pub limit: ExtendLimit<'a>,
    /// Lengthen the edges next to an extended edge to meet the extension. On a face that is its
    /// surface's whole box those edges are parameter lines, which the extension continues.
    pub neighbours: bool,
    /// The law extension's angle to the surface at the edge (radians, between −90° and 90°
    /// exclusive): 0 continues the surface tangent to it; positive turns the strip toward the
    /// side the face's normal points to, negative away. The other modes ignore it.
    pub angle: f64,
}

/// The boundary edges of `body` picked by points on them, extended as `opts` says. The result is
/// a surface body whose history is over `[body]`: an extended face is the face it was (bounded
/// differently) and its edges the edges they continue.
pub fn extend_surface(body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<Body> {
    extend_meeting(body, at, opts).map(|(out, _)| out)
}

/// [`extend_surface`] up to a whole body (`opts.limit` [`ExtendLimit::UpToBody`]), with the target
/// body's faces grown to meet it: where the target is smaller than the extension, so that the
/// extension stops on the surfaces of the faces it meets first, extended, those faces grow too,
/// each its surface continued naturally ([`grown_target`]), until the extension's far end lies on
/// them all along. The extended surface, and the grown target (its history over `[target]`), or
/// `None` where the extension stops on the target's faces as they are and nothing need grow.
/// Only a surface body's faces grow: a solid's are refused with the reason.
pub fn extend_surface_growing_target(body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<(Body, Option<Body>)> {
    let ExtendLimit::UpToBody(target) = opts.limit else {
        return Err(KernelError::Invalid("only an extension up to a whole body grows the body it extends up to".into()));
    };
    let (out, faces) = extend_meeting(body, at, opts)?;
    if faces.is_empty() {
        return Ok((out, None));
    }
    let grown = grown_target(target, &faces, &out, body, at, opts)?;
    Ok((out, Some(grown)))
}

/// [`extend_surface`], and the faces of the target body whose surfaces, extended, cut the
/// extension (up to a whole body smaller than the extension, [`past_the_body`]; none otherwise).
fn extend_meeting(body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<(Body, Vec<usize>)> {
    body.require_brep("extend")?;
    if at.is_empty() {
        return Err(KernelError::Invalid("pick the edges to extend".into()));
    }
    if at.len() > MAX_PICKS {
        return Err(KernelError::Invalid("too many edges picked".into()));
    }
    if at.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("an edge point is not finite".into()));
    }
    match opts.limit {
        ExtendLimit::Distance(d) if !(d.is_finite() && d > 0.0) => {
            return Err(KernelError::Invalid("the extension distance must be positive".into()));
        }
        ExtendLimit::Distance(d) if d > MAX_DISTANCE => {
            return Err(KernelError::Invalid(format!("the extension distance must be at most {MAX_DISTANCE} mm")));
        }
        ExtendLimit::Bounds if opts.mode != ExtendMode::Natural => {
            return Err(KernelError::Invalid("only a natural extension goes back to the surface's bounds".into()));
        }
        ExtendLimit::UpToBody(_) if !matches!(opts.mode, ExtendMode::Natural | ExtendMode::Law) => {
            return Err(KernelError::Invalid("not supported yet: a tangent or curvature extension up to a whole body (pick a face of it)".into()));
        }
        _ => {}
    }
    if opts.mode == ExtendMode::Law && ruling_angle(opts.angle).is_none() {
        return Err(KernelError::Invalid("the law extension's angle must lie between -90° and 90°".into()));
    }
    let record = crate::native::brep_record(body)?;
    if opts.mode == ExtendMode::Law {
        // The usual refusals: edges between two faces, edges of holes.
        let picked = picked_edges(&record, body.size(), at)?;
        let edges: BTreeSet<usize> = picked.iter().map(|(e, _)| *e).collect();
        return match opts.limit {
            ExtendLimit::Distance(d) => law(body, at, edges.len(), opts.angle, d).map(alone),
            ExtendLimit::UpTo(tool) => law_up_to(body, at, &record, &edges, opts.angle, tool).map(alone),
            ExtendLimit::UpToBody(target) => law_up_to_body(body, at, &record, &edges, opts.angle, target),
            // Refused above: a strip leaving the surface has no point of its bounds to stop at.
            ExtendLimit::Bounds => Err(KernelError::Invalid("only a natural extension goes back to the surface's bounds".into())),
        };
    }
    // A plane's straight edges pushed out with their neighbours lengthened: the exact planar
    // extension (what designs saved before the other modes build).
    if let (ExtendMode::Natural, ExtendLimit::Distance(d), true) = (opts.mode, opts.limit, opts.neighbours)
        && plain_planar(&record)
    {
        return crate::surfaces::extend(body, at, d).map(alone);
    }
    let picked = picked_edges(&record, body.size(), at)?;
    match opts.limit {
        ExtendLimit::Bounds => {
            let faces: BTreeSet<usize> = picked.iter().map(|(_, f)| *f).collect();
            back_to_bounds(body, &faces.into_iter().collect::<Vec<_>>()).map(alone)
        }
        ExtendLimit::Distance(d) => continued(body, at, &picked, d, opts.mode, true).map(|(out, _)| alone(out)),
        ExtendLimit::UpTo(tool) => up_to(body, at, &picked, tool, opts.mode).map(alone),
        ExtendLimit::UpToBody(target) => up_to_body(body, at, &picked, target, opts.mode),
    }
}

/// An extension that extended no face of a target body.
fn alone(out: Body) -> (Body, Vec<usize>) {
    (out, Vec::new())
}

/// One planar face, one loop of straight edges: what [`crate::surfaces::extend`] takes.
fn plain_planar(record: &brep::Brep) -> bool {
    let [face] = record.faces.as_slice() else { return false };
    let [brep::Loop::Edges { edges }] = face.loops.as_slice() else { return false };
    matches!(face.surface, brep::Surface::Plane { .. } | brep::Surface::PlaneThrough { .. })
        && edges.iter().all(|u| record.edges.get(u.edge as usize).is_some_and(|e| matches!(e.curve, brep::Curve::Line { .. })))
}

/// The boundary edges the points pick, each with its face: for each point, the record edge
/// nearest it (by samples along each edge), within a twentieth of the body's size. An edge two
/// faces share, or one of a hole, is refused.
fn picked_edges(record: &brep::Brep, size: f64, at: &[Vec3]) -> Result<Vec<(usize, usize)>> {
    let curves: Vec<ExactCurve> = record
        .edges
        .iter()
        .enumerate()
        .map(|(i, e)| ExactCurve::read(e.parameters()).map_err(|err| KernelError::Failed(format!("extend: edge {i}'s curve: {err}"))))
        .collect::<Result<_>>()?;
    let reach = size * 0.05 + 1e-6;
    let mut picked = Vec::with_capacity(at.len());
    for p in at {
        let mut best: Option<(f64, usize)> = None;
        for (i, (e, c)) in record.edges.iter().zip(&curves).enumerate() {
            let [t0, t1] = e.interval;
            for k in 0..=PICK_SAMPLES {
                let Some(q) = c.point(t0 + (t1 - t0) * k as f64 / PICK_SAMPLES as f64) else { continue };
                let d = q.dist(*p);
                if best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, i));
                }
            }
        }
        let (index, edge) = match best {
            Some((d, i)) if d <= reach => record.edges.get(i).map(|e| (i, e)),
            _ => None,
        }
        .ok_or_else(|| KernelError::Invalid(format!("no edge at {p}")))?;
        let [only] = edge.uses.as_slice() else {
            return Err(KernelError::Invalid("an edge between two faces can't be extended: pick edges on the surface's boundary".into()));
        };
        // A face's first loop is its outer one (as SMLib keeps them).
        if only.r#loop != 0 {
            return Err(KernelError::Invalid("not supported yet: extending an edge of a hole (Untrim takes holes away)".into()));
        }
        picked.push((index, only.face as usize));
    }
    Ok(picked)
}

/// The faces of `body` continued `distance` past the picked edges (`at`, which `picked` names
/// with their faces), as `mode` says, and the faces that grew. One face is extended by SMLib
/// ([`one_face`]); a body of several grows face by face ([`grown`] says which past which edges),
/// each face extended alone and the faces that shared edges sewn back together, each the face it
/// was. Where grown faces meet at a corner (a side two of them share at the ends of their grown
/// edges), each moves as far as solidcore's corner solve says ([`corner_distances`]: farther
/// than `distance` for a trimmed face whose edge would meet the side short of its neighbour's),
/// so both end on one point of it; a corner of faces that grow their surfaces past their boxes'
/// sides keeps `distance`, as before. Faces whose lengthened sides part (no longer one edge) are
/// refused.
///
/// A side lengthened across a crease onto a face that does not grow ([`Along`]) runs on along
/// that face's edge: the face's side and the edge running on from it are joined into one first
/// ([`rest_pieces`], before any face is extended; where they do not run on as one, the crease is
/// refused as it always was), the sewing splits that edge where the side now ends
/// ([`crate::surfaces::sheet_of_split`]), and [`sewn_along`] checks the result. Only for an
/// extension by its own distance (`exact`): one built long to be trimmed back to a target would
/// run past that face's edge before it is trimmed, and is refused as not supported yet.
fn continued(body: &Body, at: &[Vec3], picked: &[(usize, usize)], distance: f64, mode: ExtendMode, exact: bool) -> Result<(Body, Vec<usize>)> {
    if body.face_count() == 1 {
        return Ok((one_face(body, at, distance, mode)?, vec![0]));
    }
    let r = body.record();
    let Grown { faces: grow, along, crease: mut first } = grown(body, r, picked)?;
    if let (Some(c), true) = (first, along.is_empty()) {
        return Err(crease(c.side, c.cont));
    }
    // The faces that do not grow first, in every group, so that a crease is refused before any
    // face is extended, naming the first in `grown`'s order that fails.
    let groups = connected_faces(r);
    let mut rests = Vec::with_capacity(groups.len());
    for faces in &groups {
        let rest: Vec<(usize, bool)> = faces.iter().filter(|f| !grow.contains_key(f)).map(|f| (*f, false)).collect();
        rests.push(if rest.is_empty() { Vec::new() } else { rest_pieces(r, &rest, &along, &mut first)? });
    }
    if let Some(c) = first {
        return Err(crease(c.side, c.cont));
    }
    if !along.is_empty() && !exact {
        return Err(KernelError::Invalid(
            "not supported yet: extending up to a target along part of an edge of the face next to it (extend it by a distance)".into(),
        ));
    }
    let distances = if has_corner(r, &grow)? { corner_distances(body, r, &grow, distance, mode)? } else { BTreeMap::new() };
    let mut shells = Vec::new();
    // Each grown face may add edges of its own (a neighbour kept and a piece carried on beside
    // it); every edge the body had stays one edge, each side two faces shared shared again.
    let mut added = 0usize;
    for (faces, kept) in groups.iter().zip(rests) {
        let mut pieces = Vec::new();
        for (&f, edges) in grow.iter().filter(|(f, _)| faces.contains(f)) {
            let alone = crate::surfaces::taken(body, r, &[(f, false)])?;
            let points = edges.iter().map(|e| edge_middle(r, *e)).collect::<Result<Vec<_>>>()?;
            let longer = one_face(&alone, &points, distances.get(&f).copied().unwrap_or(distance), mode)?;
            added = added.saturating_add(longer.edge_count().saturating_sub(alone.edge_count()));
            pieces.push((longer.record().clone(), vec![record::from_face(0, f, Change::Modified)]));
        }
        pieces.extend(kept);
        shells.push(pieces);
    }
    // Only faces that shared an edge are sewn together: an extension that reaches another part
    // of the body leaves the two as they are, each face its own.
    if along.is_empty() {
        let out = if shells.len() == 1 {
            crate::surfaces::sheet_of(shells.into_iter().flatten().collect(), true, &[body])?
        } else {
            let mut joined = Vec::new();
            for pieces in shells {
                if pieces.len() > 1 {
                    joined.push(crate::surfaces::sewn(pieces)?);
                } else {
                    joined.extend(pieces);
                }
            }
            crate::surfaces::sheet_of(joined, false, &[body])?
        };
        if (out.face_count(), out.edge_count()) != (body.face_count(), body.edge_count() + added) {
            return Err(parted());
        }
        return Ok((out, grow.into_keys().collect()));
    }
    let (out, splits) = if shells.len() == 1 {
        crate::surfaces::sheet_of_split(shells.into_iter().flatten().collect(), &[body])?
    } else {
        let (mut joined, mut splits) = (Vec::new(), Vec::new());
        for pieces in shells {
            if pieces.len() > 1 {
                let (piece, made) = crate::surfaces::sewn_split(pieces)?;
                joined.push(piece);
                splits.extend(made);
            } else {
                joined.extend(pieces);
            }
        }
        (crate::surfaces::sheet_of(joined, false, &[body])?, splits)
    };
    sewn_along(body, &out, &along, &grow, &splits)?;
    Ok((out, grow.into_keys().collect()))
}

/// Whether two faces `grow` names meet at a corner: a side one grows along at the end of its
/// grown edge that the other shares, the other's edge there grown too.
fn has_corner(r: &brep::Brep, grow: &BTreeMap<usize, BTreeSet<usize>>) -> Result<bool> {
    for (&f, edges) in grow {
        for &e in edges {
            for (side, at) in next_to(r, f, e)? {
                let other = match record_edge(r, side)?.uses.as_slice() {
                    [a, b] => [a.face, b.face].into_iter().map(|g| g as usize).find(|g| *g != f),
                    _ => None,
                };
                let Some(g) = other else { continue };
                let Some(theirs) = grow.get(&g) else { continue };
                if theirs.contains(&continuing(r, g, side, at)?) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// How far each face `grow` names moves past its grown edges so that faces meeting at a corner
/// end on one point of the side they share: solidcore's corner solve (solidcraft-smlib's
/// `extend_distances_at_corners`, solidcore's `trim_extend::corner`), the distance or farther
/// for a trimmed face that moves on to meet its neighbour. By face; a face missing moves
/// `distance`.
fn corner_distances(
    body: &Body,
    r: &brep::Brep,
    grow: &BTreeMap<usize, BTreeSet<usize>>,
    distance: f64,
    mode: ExtendMode,
) -> Result<BTreeMap<usize, f64>> {
    let how = match mode {
        ExtendMode::Natural => Continuation::Natural,
        ExtendMode::Tangent => Continuation::Tangent,
        ExtendMode::Curvature => Continuation::Curvature,
        ExtendMode::Law => return Err(failed("extend", "a law extension is built from its edges, not by SMLib's continuation")),
    };
    let mut faces = Vec::new();
    let mut points = Vec::new();
    for (&f, edges) in grow {
        for &e in edges {
            let p = edge_middle(r, e)?;
            faces.push(f);
            points.push([p.x, p.y, p.z]);
        }
    }
    let reach = body.size() * 0.05 + 1e-6;
    let (sb, _) = smlib_body_ordered(body)?;
    let moved = sb.extend_distances_at_corners(&points, reach, distance, how).map_err(|e| match e {
        solidcraft_smlib::Error::Unported(why) => {
            KernelError::Invalid(format!("the extended faces can't meet at their corner: {why} (not supported yet)"))
        }
        solidcraft_smlib::Error::NotExact => KernelError::Invalid(format!(
            "the extended faces can't be made to meet exactly at their corner {distance} mm out: a face's moved edge or its corner can't be found to the kernel's tolerance"
        )),
        e => failed("extend", e),
    })?;
    let mut out: BTreeMap<usize, f64> = BTreeMap::new();
    for (f, d) in faces.into_iter().zip(moved) {
        let at = out.entry(f).or_insert(d);
        *at = at.max(d);
    }
    Ok(out)
}

/// The refusal of faces whose lengthened sides part.
fn parted() -> KernelError {
    KernelError::Invalid(
        "the extended faces part along the sides they lengthen: their extensions don't meet again (extend each face on its own)".into(),
    )
}

/// The refusal of a side lengthened along a crease (edge `side`) onto a face that does not grow
/// past its edge `cont` continuing the grown one.
fn crease(side: usize, cont: usize) -> KernelError {
    KernelError::Invalid(format!(
        "extending the edge lengthens its face along edge {side}, a crease with the face next to it: pick that face's edge {cont} too"
    ))
}

/// A face's faces with their histories, as [`crate::surfaces::sheet_of`] takes them.
type Piece = (brep::Brep, Vec<FaceProv>);

/// The faces `rest` of `r` (each with whether to turn it over) as one piece, each face kept.
fn kept_piece(r: &brep::Brep, rest: &[(usize, bool)]) -> Result<Piece> {
    let c = Parts::of(r, rest)?.canonical()?;
    let kept = c
        .faces
        .iter()
        .map(|p| rest.get(*p).map(|(f, _)| record::from_face(0, *f, Change::Kept)))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| failed("sew", "a face of the rest of the body is missing"))?;
    Ok((c.brep, kept))
}

/// The faces `rest` of `r` (those of one group that do not grow) as the pieces to sew back, each
/// face kept: one piece, as before, unless a lengthened side runs on along part of an edge of
/// some of them (`along`). Those faces are then a piece of their own, with each such side and
/// the edge running on from it joined into one edge ([`join_along`]; the side is free in the
/// piece, the face that grows being left out of it), so that the sewing splits it again where
/// the side now ends; the rest of them stay a piece as they are. Where a side and its edge do not
/// run on as one, the crease is noted in `first`, the first in [`grown`]'s order kept, and no
/// piece of those faces is given.
fn rest_pieces(r: &brep::Brep, rest: &[(usize, bool)], along: &[Along], first: &mut Option<Crease>) -> Result<Vec<Piece>> {
    let here: Vec<&Along> = along.iter().filter(|a| rest.iter().any(|(f, _)| *f == a.neighbour)).collect();
    if here.is_empty() {
        return Ok(vec![kept_piece(r, rest)?]);
    }
    let (beside, others): (Vec<(usize, bool)>, Vec<(usize, bool)>) = rest.iter().copied().partition(|(f, _)| here.iter().any(|a| a.neighbour == *f));
    let mut pieces = Vec::with_capacity(2);
    if !others.is_empty() {
        pieces.push(kept_piece(r, &others)?);
    }
    let (piece, kept) = kept_piece(r, &beside)?;
    match join_along(r, piece, &kept, &here)? {
        Ok(joined) => pieces.push(joined),
        Err(c) => {
            if first.is_none_or(|f| c.order < f.order) {
                *first = Some(c);
            }
        }
    }
    Ok(pieces)
}

/// Whether two points are the same to the bit: a vertex copied, not computed.
fn same_point(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// The piece `piece` (faces of `r` with the histories `kept`) with each side of `along` and the
/// edge running on from it joined into one edge at the side's end (solidcore's
/// [`solidcore_ops::stitch::join_edges_at`]), and each face's history; or the crease of the
/// first side, in [`grown`]'s order, whose edges are not joined there (they turn, a third edge
/// meets them, they are two curves rather than one running on, or joining them would grow a
/// tolerance; of the first [`NAMED_CREASES`] sides, else the first side).
fn join_along(r: &brep::Brep, piece: brep::Brep, kept: &[FaceProv], along: &[&Along]) -> Result<std::result::Result<Piece, Crease>> {
    let mut sides: Vec<(&Along, usize)> = Vec::with_capacity(along.len());
    for a in along {
        let p = r.vertices.get(a.at as usize).map(|v| v.point).ok_or_else(|| failed("sew", format!("no vertex {}", a.at)))?;
        let v = piece
            .vertices
            .iter()
            .position(|x| same_point(x.point, p))
            .ok_or_else(|| failed("sew", format!("vertex {} is missing from the faces beside the extension", a.at)))?;
        sides.push((*a, v));
    }
    sides.sort_by_key(|(a, _)| a.order);
    let mut vertices: Vec<usize> = Vec::with_capacity(sides.len());
    for (_, v) in &sides {
        if !vertices.contains(v) {
            vertices.push(*v);
        }
    }
    if vertices.len() > solidcore_ops::stitch::MAX_JOINS {
        return Err(KernelError::Invalid("too many sides run along the faces next to them".into()));
    }
    let Ok((record, edit)) = joined_at(&piece, &vertices)? else {
        // Which side's edges are not joined: the first alone that is not, of the first
        // `NAMED_CREASES` (or, where each of those is joined alone, the first).
        for (a, v) in sides.iter().take(NAMED_CREASES) {
            if joined_at(&piece, &[*v])?.is_err() {
                return Ok(Err(a.crease()));
            }
        }
        return match sides.first() {
            Some((a, _)) => Ok(Err(a.crease())),
            None => Err(failed("sew", "no side to join")),
        };
    };
    let faces = edit
        .faces
        .iter()
        .map(|f| match f.origins.as_slice() {
            [solidcore_ops::history::FaceOrigin::Face(i)] => kept.get(*i).cloned(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| joining("a face beside the extension is no longer the face it was"))?;
    Ok(Ok((record, faces)))
}

/// The most sides [`join_along`] tries one at a time to name the crease: each try is a round
/// trip of the piece through solidcore.
const NAMED_CREASES: usize = 16;

/// What [`joined_at`] gives: the joined record and the edit's history, or `Err(())` where
/// solidcore does not join the edges.
type Joined = std::result::Result<(brep::Brep, solidcore_ops::history::History), ()>;

/// `piece` with the two edges at each of its record's `vertices` joined, and the edit's history;
/// `Err(())` where solidcore does not join them (or cannot take the piece).
fn joined_at(piece: &brep::Brep, vertices: &[usize]) -> Result<Joined> {
    crate::guard("Extend", || joined_in(&Body::from_record(piece.clone())?, vertices))
}

/// [`joined_at`] on `body`, the piece made a body. A piece solidcore-ops cannot convert is an
/// error of its own, split as [`join_refusal`] splits the join's: a kernel defect converting it
/// is [`KernelError::Internal`], a cancelled, re-entered or out-of-fuel conversion or a refused
/// record fails the extension ([`Body::ops_body_result`]). The join never ran, so none is the
/// crease; only the join's own refusal is.
fn joined_in(body: &Body, vertices: &[usize]) -> Result<Joined> {
    const WHAT: &str = "extend: joining the edges beside the extension";
    let form = body.ops_body_result(WHAT, || KernelError::Failed(format!("{WHAT}: the piece has no exact form")))?;
    let (ops, order) = &*form;
    match solidcore_ops::stitch::join_edges_at(ops, order, vertices) {
        Ok((joined, edit)) => {
            let (record, _) = joined.to_record().map_err(|e| joining(e.to_string()))?;
            Ok(Ok((record, edit)))
        }
        Err(e) => join_refusal(e).map(Err),
    }
}

/// A failure joining the edges beside an extension.
/// [`joined_at`]'s answer to the join's error: a geometric refusal is the crease (`Ok`); a
/// cancelled, re-entered or out-of-fuel join fails the extension, and a kernel defect is
/// [`KernelError::Internal`], so the caller tells it from a modelling failure.
fn join_refusal(e: solidcore_ops::Error) -> Result<()> {
    match e {
        solidcore_ops::Error::Internal(m) => Err(KernelError::Internal(format!("extend: joining the edges beside the extension: {m}"))),
        e @ (solidcore_ops::Error::Cancelled | solidcore_ops::Error::Reentered | solidcore_ops::Error::OutOfFuel { .. }) => Err(joining(e)),
        _ => Ok(()),
    }
}

fn joining(e: impl std::fmt::Display) -> KernelError {
    KernelError::Failed(format!("extend: joining the edges beside the extension: {e}"))
}

/// The points of the vertices of face `f` of `r`, as stored.
fn face_points(r: &brep::Brep, f: usize) -> Vec<[f64; 3]> {
    let mut out = Vec::new();
    for l in r.faces.get(f).map(|face| face.loops.as_slice()).unwrap_or_default() {
        let vertices: Vec<u32> = match l {
            brep::Loop::Edges { edges } => edges.iter().filter_map(|u| r.edges.get(u.edge as usize)).flat_map(|e| e.vertices).collect(),
            brep::Loop::Vertex { vertex } => vec![*vertex],
        };
        out.extend(vertices.into_iter().filter_map(|v| r.vertices.get(v as usize)).map(|v| v.point));
    }
    out
}

/// `out` (the faces of `body`, those of `grow` extended, sewn back with the edges split where
/// another piece's vertex lies inside them, `splits`) checked for each side `along` names,
/// lengthened along part of an edge of the face next to it:
/// - the faces are those of `body`;
/// - the grown face and the face next to it share an edge: else the side left that face's edge;
/// - no edge of a grown face was split, but at one of that face's own vertices (a vertex its
///   extension left out, put back where another face meets it): else the side ran on past the
///   end of that face's edge (or past a vertex on it where another edge meets it);
/// - the edges two faces share are as many as before: fewer, and extensions parted; more, and
///   one met a face it did not share an edge with.
fn sewn_along(body: &Body, out: &Body, along: &[Along], grow: &BTreeMap<usize, BTreeSet<usize>>, splits: &[crate::surfaces::Split]) -> Result<()> {
    if out.face_count() != body.face_count() {
        return Err(parted());
    }
    let history = out.history().ok_or_else(|| failed("sew", "the extended faces can't be told apart"))?;
    let now = |f: usize| {
        history
            .faces
            .iter()
            .position(|h| h.origins.contains(&FaceOrigin::Face { operand: 0, face: f }))
            .ok_or_else(|| failed("sew", format!("face {f} is missing from the extended body")))
    };
    let (r, o) = (body.record(), out.record());
    for a in along {
        let (f, g) = (now(a.face)?, now(a.neighbour)?);
        let shared = o.edges.iter().any(|e| e.uses.iter().any(|u| u.face as usize == f) && e.uses.iter().any(|u| u.face as usize == g));
        if !shared {
            return Err(KernelError::Invalid(format!(
                "the extension leaves the face next to it: lengthened, edge {} runs off that face's edge {} instead of along it",
                a.side, a.cont
            )));
        }
    }
    for split in splits {
        for &f in split.faces.iter().filter(|f| grow.contains_key(*f)) {
            if face_points(r, f).into_iter().any(|p| same_point(p, split.at)) {
                continue;
            }
            return Err(match along.iter().find(|a| a.face == f) {
                Some(a) => KernelError::Invalid(format!(
                    "the extension runs past the end of the face next to it: lengthened, edge {} runs on past the end of that face's edge {}, or past a vertex on it where another edge meets it (extend it at most to there)",
                    a.side, a.cont
                )),
                None => parted(),
            });
        }
    }
    let sewn = |b: &brep::Brep| b.edges.iter().filter(|e| e.uses.len() == 2).count();
    match sewn(o).cmp(&sewn(r)) {
        std::cmp::Ordering::Less => Err(parted()),
        std::cmp::Ordering::Greater => Err(KernelError::Invalid(
            "not supported yet: the extension meets a face it shared no edge with, besides the one it runs along (extend it less)".into(),
        )),
        std::cmp::Ordering::Equal => Ok(()),
    }
}

/// The faces of `r` in the groups that shared edges connect, each in face order.
fn connected_faces(r: &brep::Brep) -> Vec<Vec<usize>> {
    let mut group: Vec<usize> = (0..r.faces.len()).collect();
    for e in &r.edges {
        let mut uses = e.uses.iter().map(|u| u.face as usize);
        let Some(first) = uses.next() else { continue };
        for other in uses {
            let (Some(&keep), Some(&gone)) = (group.get(first), group.get(other)) else { continue };
            for g in group.iter_mut().filter(|g| **g == gone) {
                *g = keep;
            }
        }
    }
    let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (f, g) in group.into_iter().enumerate() {
        out.entry(g).or_default().push(f);
    }
    out.into_values().collect()
}

/// A side that a growing face lengthens across a crease onto a face that does not grow: the side
/// may run on along that face's edge past its end ([`grown`], [`continued`]).
#[derive(Clone, Copy, Debug)]
struct Along {
    /// Where it comes among the creased sides, in [`grown`]'s order.
    order: usize,
    /// The face that grows.
    face: usize,
    /// The side it lengthens, an edge it shares with `neighbour`.
    side: usize,
    /// The face next to it, which does not grow.
    neighbour: usize,
    /// The neighbour's edge that meets the side at `at`, round its outer loop.
    cont: usize,
    /// The vertex where the side ends, which the extension moves on along `cont`.
    at: u32,
}

impl Along {
    fn crease(&self) -> Crease {
        Crease { order: self.order, side: self.side, cont: self.cont }
    }
}

/// A creased side that refuses the extension: where it comes in [`grown`]'s order, the side, and
/// the edge of the face next to it that would have to grow too ([`crease`]).
#[derive(Clone, Copy, Debug)]
struct Crease {
    order: usize,
    side: usize,
    cont: usize,
}

/// What [`grown`] finds: the boundary edges each face grows past (by face), the sides lengthened
/// along a crease onto a face that does not grow, and the first crease onto a face that grows
/// but not past the edge continuing the grown one.
struct Grown {
    faces: BTreeMap<usize, BTreeSet<usize>>,
    along: Vec<Along>,
    crease: Option<Crease>,
}

/// The boundary edges each face grows past (by face): the `picked` ones (edge, face), and those
/// that continue a grown edge across a side it lengthens onto a face meeting its own tangent
/// there (solidcore's exact test, [`crate::blend::smooth_joins`]). A side lengthening along a
/// crease onto a face that grows, but not past the edge continuing the grown one, is a crease
/// that refuses the extension (it would run past that face). Onto a face that does not grow at
/// all it is an [`Along`]: whether the side can run on along that face's edge is told when the
/// faces are sewn back ([`continued`]), and refused as the crease where it can't.
fn grown(body: &Body, r: &brep::Brep, picked: &[(usize, usize)]) -> Result<Grown> {
    let mut smooth: BTreeMap<usize, bool> = BTreeMap::new();
    let mut grow: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    let mut todo = picked.to_vec();
    // (face, the face next to it, its edge that must grow, the creased side between, the vertex
    // where the side ends): checked once all have grown.
    let mut creased = Vec::new();
    let mut count = 0usize;
    while let Some((e, f)) = todo.pop() {
        if !grow.entry(f).or_default().insert(e) {
            continue;
        }
        count += 1;
        if count > MAX_PICKS {
            return Err(KernelError::Invalid("too many edges to extend".into()));
        }
        for (side, at) in next_to(r, f, e)? {
            let uses = &record_edge(r, side)?.uses;
            let other = match uses.as_slice() {
                [_] => continue,
                [a, b] => [a.face, b.face].into_iter().map(|g| g as usize).find(|g| *g != f),
                _ => return Err(KernelError::Invalid(format!("not supported yet: extending along edge {side}, which more than two faces share"))),
            };
            // A seam: the face lengthens along it on both sides at once.
            let Some(g) = other else { continue };
            let cont = continuing(r, g, side, at)?;
            if !matches!(record_edge(r, cont)?.uses.as_slice(), [only] if only.r#loop == 0) {
                return Err(KernelError::Invalid(format!(
                    "not supported yet: extending past edge {e}, whose side {side} runs on into the inside of the face next to it"
                )));
            }
            let is_smooth = match smooth.get(&side) {
                Some(&known) => known,
                None => {
                    let known = crate::blend::smooth_joins(body, &[side])?.first().copied().unwrap_or(false);
                    *smooth.entry(side).or_insert(known)
                }
            };
            if is_smooth {
                todo.push((cont, g));
            } else {
                creased.push((f, g, cont, side, at));
            }
        }
    }
    let (mut along, mut crease) = (Vec::new(), None);
    for (order, (f, g, cont, side, at)) in creased.into_iter().enumerate() {
        match grow.get(&g) {
            Some(edges) if edges.contains(&cont) => {}
            Some(_) => {
                crease.get_or_insert(Crease { order, side, cont });
            }
            None => along.push(Along { order, face: f, side, neighbour: g, cont, at }),
        }
    }
    Ok(Grown { faces: grow, along, crease })
}

fn record_edge(r: &brep::Brep, e: usize) -> Result<&brep::Edge> {
    r.edges.get(e).ok_or_else(|| failed("topology", format!("no edge {e}")))
}

/// The outer loop of face `f` and where edge `e` is in it.
fn in_outer_loop(r: &brep::Brep, f: usize, e: usize) -> Result<(&[brep::OrientedEdge], usize)> {
    let face = r.faces.get(f).ok_or_else(|| failed("topology", format!("no face {f}")))?;
    let Some(brep::Loop::Edges { edges }) = face.loops.first() else { return Err(failed("topology", format!("face {f} has no edge loop"))) };
    let i = edges.iter().position(|u| u.edge as usize == e).ok_or_else(|| failed("topology", format!("edge {e} is not on face {f}'s outer loop")))?;
    Ok((edges, i))
}

/// The vertices edge use `u` runs from and to round its loop.
fn ends(r: &brep::Brep, u: &brep::OrientedEdge) -> Result<[u32; 2]> {
    let [a, b] = record_edge(r, u.edge as usize)?.vertices;
    Ok(if u.forward { [a, b] } else { [b, a] })
}

/// The sides of face `f` next to its edge `e` round its outer loop, each with the vertex it
/// shares with `e`: the edges an extension past `e` lengthens.
fn next_to(r: &brep::Brep, f: usize, e: usize) -> Result<Vec<(usize, u32)>> {
    let (edges, i) = in_outer_loop(r, f, e)?;
    let n = edges.len();
    let (Some(prev), Some(this), Some(next)) = (edges.get((i + n - 1) % n), edges.get(i), edges.get((i + 1) % n)) else { return Ok(Vec::new()) };
    let [from, to] = ends(r, this)?;
    let mut out = Vec::with_capacity(2);
    for (u, v) in [(prev, from), (next, to)] {
        if u.edge as usize != e && !out.iter().any(|(s, _)| *s == u.edge as usize) {
            out.push((u.edge as usize, v));
        }
    }
    Ok(out)
}

/// The edge of face `g`'s outer loop that meets its side `side` at vertex `at`.
fn continuing(r: &brep::Brep, g: usize, side: usize, at: u32) -> Result<usize> {
    let (edges, i) = in_outer_loop(r, g, side)?;
    let n = edges.len();
    let this = edges.get(i).ok_or_else(|| failed("topology", "a loop position"))?;
    let [from, to] = ends(r, this)?;
    let k = if from == at {
        (i + n - 1) % n
    } else if to == at {
        (i + 1) % n
    } else {
        return Err(failed("topology", format!("edge {side} does not end at vertex {at}")));
    };
    match edges.get(k) {
        Some(u) if u.edge as usize != side => Ok(u.edge as usize),
        _ => Err(KernelError::Invalid(format!("not supported yet: extending along edge {side}, the only side of the face next to it"))),
    }
}

/// The point halfway along record edge `e`.
fn edge_middle(r: &brep::Brep, e: usize) -> Result<Vec3> {
    let edge = record_edge(r, e)?;
    let c = ExactCurve::read(edge.parameters()).map_err(|err| failed("edge", format!("edge {e}'s curve: {err}")))?;
    c.point(0.5 * (edge.interval[0] + edge.interval[1])).ok_or_else(|| failed("edge", format!("edge {e} has no middle")))
}

/// The one face of `body` continued `distance` past each picked edge, as `mode` says.
fn one_face(body: &Body, at: &[Vec3], distance: f64, mode: ExtendMode) -> Result<Body> {
    let how = match mode {
        ExtendMode::Natural => Continuation::Natural,
        ExtendMode::Tangent => Continuation::Tangent,
        ExtendMode::Curvature => Continuation::Curvature,
        ExtendMode::Law => return Err(failed("extend", "a law extension is built from its edges, not by SMLib's continuation")),
    };
    let reach = body.size() * 0.05 + 1e-6;
    let (sb, ob) = smlib_body_ordered(body)?;
    let mut sheet = sb.tagged(0).map_err(|e| failed("tag", e))?;
    for p in at {
        sheet = sheet.extend_sheet([p.x, p.y, p.z], reach, distance, how).map_err(|e| match e {
            solidcraft_smlib::Error::Unsupported => KernelError::Invalid("not supported yet: extending this edge".into()),
            // solidcore-ops' reason for a sheet it cannot extend yet (a trimmed edge whose trim
            // cannot grow, a sheet no route takes), kept rather than dropped
            solidcraft_smlib::Error::Unported(why) => KernelError::Invalid(format!("not supported yet: extending this edge: {why}")),
            solidcraft_smlib::Error::NotExact => KernelError::Invalid(format!(
                "the surface cannot be extended exactly {distance} mm there: the extension would run past a pole of its surface, wrap round it, or not reach that length"
            )),
            solidcraft_smlib::Error::NoMatch { .. } => KernelError::Invalid(format!("no edge at {p}")),
            solidcraft_smlib::Error::NoEffect => KernelError::Invalid(format!(
                "the extension distance {distance} mm is too short to move the edge: within the body's tolerance or below what the surface's side can carry"
            )),
            // the kernel's refusal of this edge at this distance, in its words (the edge's
            // offset folds over itself or leaves the surface, the surface is singular there)
            solidcraft_smlib::Error::Rejected { reason, .. } => KernelError::Invalid(format!("the edge at {p} cannot be extended {distance} mm: {reason}")),
            solidcraft_smlib::Error::Argument => {
                KernelError::Invalid(format!("the edge at {p} cannot be extended: it is not an edge of its face's outer boundary"))
            }
            e => failed("extend", e),
        })?;
    }
    let (out, order) = body_from_smlib_ordered(&sheet)?;
    let history = match (ob, order) {
        (Some(ob), Some(or)) => sheet.history().map_err(|e| failed("history", e))?.history(&[ob], &or).ok().map(|mut h| {
            // The extended face is the face it was, bounded differently.
            for f in &mut h.faces {
                if f.origins.contains(&FaceOrigin::Face { operand: 0, face: 0 }) {
                    f.change = Change::Modified;
                }
            }
            h
        }),
        _ => None,
    };
    Ok(out.with_checked_history(history, &crate::record::counts(&[body])))
}

/// Whether `e` refuses an extension for running too far: the picked edge's offset folds over
/// itself (past its radius of curvature on the surface), leaves the surface, or the grown trim
/// runs past the surface's continuation or across the face's own outline. A shorter extension
/// does not.
fn too_long(e: &KernelError) -> bool {
    matches!(e, KernelError::Invalid(m) if m.contains("folds over itself")
        || m.contains("leaves the surface")
        || m.contains("runs past the surface's continuation")
        || m.contains("crosses the face's own outline"))
}

/// The up-to search over `attempt` ([`solidcore_ops::ruled_strip::up_to_target`]), an extension
/// too long ([`too_long`]) shortened. While it lengthens one again the search takes any failure
/// as a fold (one so near its fold it cannot be built); any other failure met there is kept
/// ([`kept_refusal`]) and said where no length cuts at the target, rather than told as a fold.
/// A failure of the work itself ([`halts`]: it was stopped, or the kernel failed inside) ends the
/// search there: it is the answer, and no other length is tried.
fn searched<T>(reach: f64, mut attempt: impl FnMut(f64) -> Result<Option<T>>) -> Result<Reach<T>> {
    let mut refused = None;
    let mut halted: Option<KernelError> = None;
    let found = solidcore_ops::ruled_strip::up_to_target(
        reach,
        |length| {
            // once halted the search only runs out its steps, trying nothing
            if let Some(e) = &halted {
                return Err(e.clone());
            }
            attempt(length).inspect_err(|e| {
                if halts(e) {
                    halted = Some(e.clone());
                } else if !too_long(e) {
                    refused = kept_refusal(refused.take(), e);
                }
            })
        },
        too_long,
    );
    if let Some(e) = halted {
        return Err(e);
    }
    match (found?, refused) {
        (Reach::Cut(cut), _) => Ok(Reach::Cut(cut)),
        (_, Some(e)) => Err(e),
        (found, None) => Ok(found),
    }
}

/// Whether failure `e` is the work's own rather than the extension's answer: the kernel failed
/// inside, or the work on this thread was stopped (cancelled, or its allowance spent).
fn halts(e: &KernelError) -> bool {
    matches!(e, KernelError::Internal(_)) || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) || crate::watch::cancelled()
}

/// The faces extended past the target and trimmed back where the target meets them, keeping the
/// pieces the faces themselves lie in. The extension is built [`REACH`] body sizes long; where
/// that is too long ([`too_long`]: a trimmed edge of a curved face whose offset folds past its
/// radius of curvature, or leaves the surface), a shorter one is built
/// ([`solidcore_ops::ruled_strip::up_to_target`] picks the lengths, as a law extension's): only
/// a target the extension reaches before it is too long is accepted, the target cutting it all
/// along (no point of its far edge kept). Where the first length builds, the result is that
/// length's cut, as it always was.
fn up_to(body: &Body, at: &[Vec3], picked: &[(usize, usize)], tool: &SplitTool, mode: ExtendMode) -> Result<Body> {
    let reach = body.size().max(1e-6) * REACH;
    // the cut's first refusal (the target misses the extension), said where no length reaches it
    let mut missed = None;
    // a length was too long: from then on a cut that keeps part of the far edge has not reached
    // the target, and a longer length is tried
    let mut shortened = false;
    let attempt = |length: f64| -> Result<Option<Body>> {
        let (long, faces) = match continued(body, at, picked, length, mode, false) {
            Ok(made) => made,
            Err(e) => {
                shortened |= too_long(&e);
                return Err(e);
            }
        };
        let inside = faces.iter().map(|f| crate::surface_untrim::face_point(body, *f)).collect::<Result<Vec<_>>>()?;
        let cut = match crate::trim_keep(&long, tool, TrimKeep::Regions(&inside)) {
            Ok(cut) => cut,
            Err(e @ KernelError::Invalid(_)) => {
                missed.get_or_insert(e);
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        if shortened && keeps_far_edge(body, &long, &cut, far_tolerance(body.size(), length))? {
            return Ok(None);
        }
        Ok(Some(crate::record::after(cut, &long, &crate::record::counts(&[body]))))
    };
    match searched(reach, attempt)? {
        Reach::Cut(cut) => Ok(cut),
        Reach::Missed => {
            Err(missed.unwrap_or_else(|| KernelError::Invalid("the extension never reaches the face it extends up to (all along the edges)".into())))
        }
        Reach::Folded => {
            Err(KernelError::Invalid("the extension folds over itself or leaves its surface before it reaches the face it extends up to".into()))
        }
    }
}

/// How far past its edges (picked at `at`) `body` extends to reach past all of `target`: its own
/// reach ([`REACH`]), or past the farthest corner of the target's box from a pick, with room for the
/// body's other points, when that is farther.
fn reach_of(body: &Body, at: &[Vec3], target: &Body) -> Result<f64> {
    let size = body.size().max(1e-6);
    let own = size * REACH;
    // A target with no solidcore form (a mesh) is refused where it would cut.
    let (Some(p), Some(form)) = (at.first(), target.ops_body()) else { return Ok(own) };
    let (lo, hi) = form.0.bounds().map_err(|e| failed("target bounds", e.to_string()))?;
    let farthest =
        solidcore_ops::measure::box_max_distance_to_point(lo, hi, [p.x, p.y, p.z]).map_err(|e| failed("target distance", e.to_string()))?;
    Ok(own.max(farthest + 2.0 * size))
}

/// Whether `e` is the stop's refusal of an extension part of which never meets the body
/// ([`crate::surface_trim::stop_extension`]).
fn never_meets(e: &KernelError) -> bool {
    matches!(e, KernelError::Invalid(m) if m.contains("never meets the body"))
}

/// The faces extended past the target body and cut where they first run into it, keeping the
/// pieces the surface's own faces lie in, and the faces of the target whose surfaces, extended,
/// cut them. Where the target's faces as they are stop all of the extension, they cut it and no
/// face is extended. Where the target is smaller than the extension (part of it never meets the
/// target as it is), the surfaces of the faces it meets first cut it, each extended
/// ([`past_the_body`]). Where the extension long enough to pass the whole body ([`reach_of`]) is
/// too long ([`too_long`]), a shorter one is built, as [`up_to`] does: only a body the extension
/// reaches before it is too long is accepted (the stop says where part of it never meets the body).
/// Where no shortened length is stopped whole by the body as it is, the longest one is stopped by
/// the faces it meets first, as the whole extension is: a body smaller than the extension (a lid
/// narrower than the edge) is still reached.
fn up_to_body(body: &Body, at: &[Vec3], picked: &[(usize, usize)], target: &Body, mode: ExtendMode) -> Result<(Body, Vec<usize>)> {
    let inside = (0..body.face_count()).map(|f| crate::surface_untrim::face_point(body, f)).collect::<Result<Vec<_>>>()?;
    let mut missed = None;
    let mut shortened = false;
    // the longest shortened extension that missed part of the body, with the stop's refusal: where
    // no length is cut whole, the faces it meets first may still stop it
    let mut longest: Option<(f64, Body, KernelError)> = None;
    let attempt = |length: f64| -> Result<Option<(Body, Vec<usize>)>> {
        let (long, _) = match continued(body, at, picked, length, mode, false) {
            Ok(made) => made,
            Err(e) => {
                shortened |= too_long(&e);
                return Err(e);
            }
        };
        match crate::surface_trim::stop_extension(&long, body, &inside, target) {
            Ok(cut) => Ok(Some((crate::record::after(cut, &long, &crate::record::counts(&[body])), Vec::new()))),
            // a shortened extension that misses part of the body may be too short: the search goes
            // on, the longest such kept
            Err(e) if shortened && never_meets(&e) => {
                missed.get_or_insert(e.clone());
                if longest.as_ref().is_none_or(|(l, _, _)| length > *l) {
                    longest = Some((length, long, e));
                }
                Ok(None)
            }
            // the whole extension passes the body by in part: the faces it meets first stop it
            Err(e) if never_meets(&e) => met_first(body, &long, &inside, target, e).map(Some),
            Err(e) => Err(e),
        }
    };
    let found = searched(reach_of(body, at, target)?, attempt);
    match &found {
        Ok(Reach::Cut(_)) => {}
        Err(e) if halts(e) => {}
        // No length was stopped whole by the body as it is (missed in part, or a longer one
        // lengthening again failed): a body smaller than the extension (part of the longest
        // shortened one never meets it) is stopped by the faces it meets first, as where the
        // whole extension builds ([`past_the_body`]'s checks guard it). Where that refuses too,
        // the search's own answer is said.
        _ => {
            if let Some((_, long, e)) = longest {
                match met_first(body, &long, &inside, target, e) {
                    Ok(cut) => return Ok(cut),
                    Err(e) if halts(&e) => return Err(e),
                    Err(_) => {}
                }
            }
        }
    }
    match found? {
        Reach::Cut(cut) => Ok(cut),
        Reach::Missed => {
            Err(missed.unwrap_or_else(|| KernelError::Invalid("part of the extension never meets the body it would extend up to".into())))
        }
        Reach::Folded => {
            Err(KernelError::Invalid("the extension folds over itself or leaves its surface before it reaches the body it extends up to".into()))
        }
    }
}

/// `long`, an extension of `body` that passes `target` by in part (`missed`, the stop's refusal),
/// stopped by the surfaces of the target's faces it meets first ([`stopping_faces`],
/// [`past_the_body`]), with those faces.
fn met_first(body: &Body, long: &Body, inside: &[Vec3], target: &Body, missed: KernelError) -> Result<(Body, Vec<usize>)> {
    let met = crate::surface_trim::faces_met_first(long, body, inside, target)?;
    let met = stopping_faces(body, target, met, missed)?;
    let cut = past_the_body(body, long, inside, target, &met)?;
    Ok((cut, met.into_iter().map(|(f, _)| f).collect()))
}

/// The most faces of a target whose surfaces, extended, cut an extension past it.
const MAX_STOP_FACES: usize = 64;

/// Of the faces of `target` an extension of `body` meets first (`met`, each with points along
/// where it does: [`crate::surface_trim::faces_met_first`]), those whose surfaces, extended, pass
/// the surface itself by. A face whose extended surface cuts or runs into the surface (a side the
/// extension runs nearly along, a face slanting back over the edge) is left out while others are
/// left to stop the extension; where none is left, that is refused. `missed` (the stop's refusal)
/// is told where no face is met from in front at all.
fn stopping_faces(body: &Body, target: &Body, met: Vec<(usize, Vec<Vec3>)>, missed: KernelError) -> Result<Vec<(usize, Vec<Vec3>)>> {
    if met.is_empty() {
        return Err(missed);
    }
    if met.len() > MAX_STOP_FACES {
        return Err(KernelError::Invalid(format!(
            "not supported yet: an extension that meets more than {MAX_STOP_FACES} faces of the body it extends up to first"
        )));
    }
    let all: Vec<usize> = (0..body.face_count()).collect();
    let mut kept = Vec::with_capacity(met.len());
    let mut crossing = None;
    for (face, points) in met {
        let tool = SplitTool::Face { body: target, face };
        match crate::splitface::split_faces_where_crossed(body, &all, &tool) {
            Err(KernelError::Invalid(m)) if m.contains("does not cross") => kept.push((face, points)),
            // It crosses the surface, or runs into it and ends there.
            Ok(_) | Err(KernelError::Invalid(_)) => {
                crossing.get_or_insert(face);
            }
            Err(e) => return Err(e),
        }
    }
    match (kept.is_empty(), crossing) {
        (true, Some(face)) => Err(KernelError::Invalid(format!(
            "the surface of face {face} of the body it extends up to, extended, cuts the surface itself: extend up to a face that passes it by instead"
        ))),
        _ => Ok(kept),
    }
}

/// The refusal of an extension that runs on past the body it extends up to, and past the
/// surfaces of the faces it meets first, extended.
fn runs_past_the_body() -> KernelError {
    KernelError::Invalid(
        "part of the extension runs on past the body it would extend up to, and no surface of the faces it meets first, extended, stops it there"
            .into(),
    )
}

/// The refusal of an extension that the surfaces of the faces it meets first, extended, would
/// stop elsewhere than on those faces where it meets them ([`ends_on`]).
fn stops_off_the_body() -> KernelError {
    KernelError::Invalid(
        "the surfaces of the faces of the body the extension meets first, extended, don't stop it on those faces: one stops it short of another, or a curved face's surface cuts it where there is no body (extend up to one face instead)"
            .into(),
    )
}

/// How near a point must be to an edge to lie on it: ten times the larger tolerance of `a` and
/// `b`, and at least a ten-millionth of `a`'s size.
fn on_tolerance(a: &Body, b: &Body) -> f64 {
    (10.0 * a.tolerance().max(b.tolerance())).max(1e-7 * a.size())
}

/// Whether every one of `points` lies on a boundary edge of `cut` within `tol` (the kernel's
/// closest point of each edge): where the extension meets the faces it was cut by, it ends there,
/// neither short of them (a face set back behind another's extended surface) nor past them (a
/// curved face's surface, extended, cutting where there is no body).
fn ends_on(cut: &Body, points: &[Vec3], tol: f64) -> Result<bool> {
    let form = cut.ops_body().ok_or_else(|| failed("stop", "the extension has no solidcore form"))?;
    let (ops, order) = &*form;
    let edges = cut.record().edges.iter().enumerate().filter(|(_, e)| e.uses.len() == 1).map(|(i, _)| i).collect::<Vec<_>>();
    for p in points {
        let mut on = false;
        for &i in &edges {
            let near = ops.edge_closest_point(order, i, [p.x, p.y, p.z]).map_err(|e| failed("stop", e.to_string()))?;
            if near.is_some_and(|c| c.distance <= tol) {
                on = true;
                break;
            }
        }
        if !on {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `long`, the faces of `body` extended past the whole of `target`, cut by the surfaces of the
/// target's faces `met` (those it meets first whose surfaces pass the surface by:
/// [`stopping_faces`]), each extended as up to one face ([`SplitTool::Face`]), keeping the pieces
/// the surface's own faces lie in (`inside`): so the extension stops where it first meets one of
/// them, all along its edges. Its history is over `[body]`. Refused where part of the extension
/// still runs on past them all, and where the cut does not end on the faces where the extension
/// meets them ([`ends_on`]: a face set back behind another's surface, or a curved face's surface
/// cutting where there is no body).
fn past_the_body(body: &Body, long: &Body, inside: &[Vec3], target: &Body, met: &[(usize, Vec<Vec3>)]) -> Result<Body> {
    let counts = crate::record::counts(&[body]);
    let mut cut = long.clone();
    for (face, _) in met {
        let tool = SplitTool::Face { body: target, face: *face };
        cut = match crate::trim_keep(&cut, &tool, TrimKeep::Regions(inside)) {
            Ok(next) => crate::record::after(next, &cut, &counts),
            // Already cut short of this face's surface by another's.
            Err(KernelError::Invalid(m)) if m.contains("does not cross") => cut,
            Err(KernelError::Invalid(_)) => return Err(runs_past_the_body()),
            Err(e) => return Err(e),
        };
    }
    if keeps_far_edge(body, long, &cut, far_tolerance(body.size(), long.size()))? {
        return Err(runs_past_the_body());
    }
    let points: Vec<Vec3> = met.iter().flat_map(|(_, p)| p.iter().copied()).collect();
    if !ends_on(&cut, &points, on_tolerance(&cut, target))? {
        return Err(stops_off_the_body());
    }
    Ok(cut)
}

/// Most rounds in which [`grown_target`] grows the target's face.
const GROW_ROUNDS: usize = 8;

/// Points along each edge of the extension's far end that [`grown_target`] brings onto the
/// target.
const GROW_SAMPLES: usize = 7;

/// `target` (a surface body of one face) with its face grown so that the far end of `out`
/// (`body` extended up to its surface, extended) lies on it: each round, every point of that far
/// end off the target ([`far_end_points`]) picks the boundary edge nearest it
/// ([`nearest_boundary_edge`]), and each edge picked moves out by the farthest such distance,
/// the face's surface continued naturally ([`extend_surface`], its neighbours lengthened). On a
/// plane whose edge the point lies square across from, one round reaches it exactly; on a curved
/// surface the distance across it is longer than the straight one, and the next round grows on;
/// a point nearest a corner moves an edge through it by the distance to the corner, so the face
/// may grow past what it needs there. Once every point lies on it, the grown target is checked
/// whole: `body` extended (at `at`, as `opts` says) up to it as it is must stop on its faces
/// ([`extend_meeting`] extends none), so a far end that crosses a gap or notch in it between the
/// points is refused, not left off it (as is one whose points all lie on the target as it was:
/// `faces` says the extension did not stop on it). The history is over `[target]`, the face the
/// face it was. A solid target, one of several faces, a face that can't be extended there, a far
/// end not reached in [`GROW_ROUNDS`] rounds and one that crosses a gap are refused.
fn grown_target(target: &Body, faces: &[usize], out: &Body, body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<Body> {
    if !target.is_surface() {
        return Err(KernelError::Invalid(
            "not supported yet: growing a face of a solid body to meet the extension (only a surface body's faces grow; leave the body as it is to stop on its face's surface, extended)"
                .into(),
        ));
    }
    if target.face_count() != 1 || faces.len() != 1 || faces.first() != Some(&0) {
        return Err(KernelError::Invalid(
            "not supported yet: growing a surface body of more than one face to meet the extension (leave it as it is to stop on its faces' surfaces, extended)"
                .into(),
        ));
    }
    let tol = on_tolerance(out, target);
    let ends = far_end_points(out, body, tol)?;
    let counts = crate::record::counts(&[target]);
    let cant = |why: String| KernelError::Invalid(format!("the face of the body the surface extends up to can't be grown to meet it: {why}"));
    // The target grown so far, its history over `[target]`.
    let mut grown: Option<Body> = None;
    for _ in 0..GROW_ROUNDS {
        let cur = grown.as_ref().unwrap_or(target);
        // Each edge to move, and how far.
        let mut past: BTreeMap<usize, f64> = BTreeMap::new();
        for p in &ends {
            if cur.face_at(*p, tol).is_some() {
                continue;
            }
            let Some((e, d)) = nearest_boundary_edge(cur, *p)? else {
                return Err(cant("it has no open edge to grow past".into()));
            };
            if d <= tol {
                continue;
            }
            let slot = past.entry(e).or_insert(d);
            if d > *slot {
                *slot = d;
            }
        }
        if past.is_empty() {
            let gap = || cant("part of the extension's far end crosses a gap or notch in it".into());
            let Some(g) = grown else { return Err(gap()) };
            let met = ExtendOptions { limit: ExtendLimit::UpToBody(&g), ..*opts };
            let (_, extended) = extend_meeting(body, at, &met).map_err(|e| cant(e.to_string()))?;
            if !extended.is_empty() {
                return Err(gap());
            }
            return Ok(g);
        }
        // The edges' middles before any moves: a lengthened neighbour still passes through its
        // old middle.
        let picks = past.iter().map(|(e, d)| Ok((edge_middle(cur.record(), *e)?, *d))).collect::<Result<Vec<_>>>()?;
        for (at, d) in picks {
            let opts = ExtendOptions { mode: ExtendMode::Natural, limit: ExtendLimit::Distance(d), neighbours: true, angle: 0.0 };
            let next = extend_surface(grown.as_ref().unwrap_or(target), &[at], &opts).map_err(|e| cant(e.to_string()))?;
            grown = Some(match grown {
                Some(prev) => crate::record::after(next, &prev, &counts),
                None => next,
            });
        }
    }
    Err(cant("the extension's far end lies too far beyond it".into()))
}

/// The points of the far end of `out` (an extension of `body`): its vertices that are off `body`
/// (within `tol`), and [`GROW_SAMPLES`] points along each of its edges both of whose ends are
/// (the kernel's points along the edge).
fn far_end_points(out: &Body, body: &Body, tol: f64) -> Result<Vec<Vec3>> {
    let r = out.record();
    let form = out.ops_body().ok_or_else(|| failed("grow", "the extension has no solidcore form"))?;
    let (ops, order) = &*form;
    let off = |v: u32| -> Option<Vec3> {
        let [x, y, z] = r.vertices.get(v as usize)?.point;
        let p = Vec3::new(x, y, z);
        body.face_at(p, tol).is_none().then_some(p)
    };
    let mut points: Vec<Vec3> = (0..r.vertices.len()).filter_map(|v| u32::try_from(v).ok().and_then(off)).collect();
    for (i, e) in r.edges.iter().enumerate() {
        let [a, b] = e.vertices;
        if off(a).is_some() && off(b).is_some() {
            let along = ops.edge_points(order, i, GROW_SAMPLES).map_err(|err| failed("grow", err.to_string()))?;
            points.extend(along.into_iter().map(|[x, y, z]| Vec3::new(x, y, z)));
        }
    }
    Ok(points)
}

/// The boundary edge of `b` nearest `p`, and how far (the kernel's closest point of each edge),
/// the nearest first: of edges as near (within a billionth), one whose nearest point lies inside
/// it, square across from `p`, before one whose nearest point is an end (within a billionth of
/// its interval). Moved out that far along its surface, an edge square across from `p` reaches
/// it; one through the corner nearest `p` brings `p` at least onto its side.
fn nearest_boundary_edge(b: &Body, p: Vec3) -> Result<Option<(usize, f64)>> {
    let form = b.ops_body().ok_or_else(|| failed("grow", "the body has no solidcore form"))?;
    let (ops, order) = &*form;
    let mut best: Option<(usize, f64, bool)> = None;
    for (i, e) in b.record().edges.iter().enumerate() {
        if e.uses.len() != 1 {
            continue;
        }
        let Some(c) = ops.edge_closest_point(order, i, [p.x, p.y, p.z]).map_err(|err| failed("grow", err.to_string()))? else { continue };
        let [t0, t1] = e.interval;
        let margin = 1e-9 * (t1 - t0).abs();
        let square = c.parameter > t0.min(t1) + margin && c.parameter < t0.max(t1) - margin;
        let better = match best {
            None => true,
            Some((_, d, was)) if (c.distance - d).abs() <= 1e-9 * d.max(c.distance) => square && !was,
            Some((_, d, _)) => c.distance < d,
        };
        if better {
            best = Some((i, c.distance, square));
        }
    }
    Ok(best.map(|(i, d, _)| (i, d)))
}

/// The faces of the picked edges back on their surfaces' bounds: each untrimmed in place, its
/// holes kept. One already there is refused.
fn back_to_bounds(body: &Body, faces: &[usize]) -> Result<Body> {
    let [face] = faces else {
        return Err(KernelError::Invalid("not supported yet: going back to the bounds of more than one face at a time".into()));
    };
    let before = crate::measure(body)?.area;
    let back = crate::untrim(body, *face, crate::UntrimHoles::At(&[]), true, true)?;
    let after = crate::measure(&back)?.area;
    if (after - before).abs() <= 1e-9 * before.abs().max(1e-12) {
        return Err(KernelError::Invalid("the edge already lies on its surface's bounds".into()));
    }
    Ok(back)
}

// ---- Law extension -------------------------------------------------------------------------
//
// The strip is built from the picked edges' own curves, never from the source surface's
// parameter box: the ruled surface on the chain of picked edges ([`crate::surface_ruled`]), each
// ruling leaving its edge square to it at `angle` to the surface (in the plane of the face's
// normal and the face's outward direction across the edge), `distance` long. On a straight edge of
// a plane the strip is a plane; on an arc whose rulings keep their angle to its axis, a cylinder
// or cone; elsewhere the exact ruled surface to a fair far curve. The strip is then sewn to the
// source along the picked edges: the source's faces are kept as they are, the strip's faces are
// made from the edges they stand on.

/// The ruled settings of a law extension at `angle` (0: tangent) reaching `distance`: the ruled
/// surface measures its angle from the face's normal, turned away from the face
/// ([`solidcore_ops::ruled_strip::ruling_angle`]).
fn law_rulings(angle: f64, distance: f64) -> Result<crate::surface_ruled::Ruled> {
    use crate::surface_ruled::{Ruled, RuledCorners, RuledMode};
    let angle = ruling_angle(angle).ok_or_else(|| KernelError::Invalid("the law extension's angle must lie between -90° and 90°".into()))?;
    let mode = RuledMode::Angle { angle, reference: None };
    Ok(Ruled { distance, mode, flip: false, corners: RuledCorners::Mitre, face: None })
}

/// The law strip alone on the edges `at` pick (one chain), as its own surface body whose history
/// is over `[body]`; a strip that would fold over itself is refused. Where the rulings turn
/// freely along an edge, the far edge is a fair curve of the ruled surface, refined until it
/// passes within [`far_tolerance`] of the rulings' ends.
fn law_strip(body: &Body, at: &[Vec3], angle: f64, distance: f64) -> Result<Body> {
    let r = law_rulings(angle, distance)?;
    let chain = |e: KernelError| match e {
        KernelError::Invalid(m) if m.contains("chain") || m.contains("branch") || m.contains("loop") => {
            KernelError::Invalid(format!("a law extension takes one chain of edges: {m}"))
        }
        e => e,
    };
    let tol = far_tolerance(body.size(), distance);
    crate::surface_ruled::ruled_surface_close(body, at, &r, tol).map_err(chain)
}

/// `strip` sewn to `body` along the `count` edges it stands on: one surface body whose history is
/// over `[body]`, the body's faces kept, the strip's faces as its own history says. A strip that
/// does not sew along every picked edge is refused.
fn sewn_to(body: &Body, strip: &Body, count: usize) -> Result<Body> {
    let r = body.record();
    let all: Vec<(usize, bool)> = (0..r.faces.len()).map(|f| (f, false)).collect();
    let c = Parts::of(r, &all)?.canonical()?;
    let kept = c
        .faces
        .iter()
        .map(|p| all.get(*p).map(|(f, _)| record::from_face(0, *f, Change::Kept)))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| failed("sew", "a face of the surface is missing"))?;
    let made = strip.history().map(|h| h.faces.clone()).ok_or_else(|| failed("sew", "the strip has no history"))?;
    let out = crate::surfaces::sheet_of(vec![(c.brep, kept), (strip.record().clone(), made)], true, &[body])?;
    if out.face_count() != body.face_count() + strip.face_count() || out.edge_count() + count != body.edge_count() + strip.edge_count() {
        return Err(KernelError::Invalid("the extension can't be sewn to the surface along the picked edges".into()));
    }
    Ok(out)
}

/// The law extension of the picked edges (`count` of them, picked by `at`) by `distance`.
fn law(body: &Body, at: &[Vec3], count: usize, angle: f64, distance: f64) -> Result<Body> {
    let strip = law_strip(body, at, angle, distance)?;
    sewn_to(body, &strip, count)
}

/// The law extension of the picked `edges` (of `record`, picked by `at`) up to a plane, a face or
/// sketch curves (swept along the sketch's normal, or their own `along`, as a natural extension
/// is cut by them): the strip built long ([`REACH`] body sizes), cut where the target meets it
/// keeping the piece on the edges, and sewn to the surface. The surface itself is never cut. A strip the target
/// misses, wholly or in part (the piece kept still holds part of the strip's far edge), is
/// refused. Where the long strip folds over itself (or its corners cut one of its strips away),
/// a shorter one is built
/// ([`solidcore_ops::ruled_strip::up_to_target`] picks the lengths): only a target the strip
/// reaches before it folds is accepted; one past the fold (or so near it the strip can't be
/// built) is refused as a fold.
fn law_up_to(body: &Body, at: &[Vec3], record: &brep::Brep, edges: &BTreeSet<usize>, angle: f64, tool: &SplitTool) -> Result<Body> {
    law_up_to_tools(body, at, record, edges, angle, std::slice::from_ref(tool), body.size().max(1e-6) * REACH)
}

/// [`law_up_to`] with the strip built up to `reach` long and cut by each of `tools` in turn,
/// keeping the piece on the edges: it stops where it first meets one of them. A tool that no
/// longer crosses the strip (another cut it shorter) cuts nothing; a strip one of them misses in
/// part, after all the cuts, is refused as [`law_up_to`] refuses it.
fn law_up_to_tools(
    body: &Body,
    at: &[Vec3],
    record: &brep::Brep,
    edges: &BTreeSet<usize>,
    angle: f64,
    tools: &[SplitTool],
    reach: f64,
) -> Result<Body> {
    let on_edges = edges.iter().map(|e| edge_middle(record, *e)).collect::<Result<Vec<_>>>()?;
    let missed = || KernelError::Invalid("the extension never reaches the face it extends up to (all along the edges)".into());
    // A strip too long for its corners (the mitres meet and cut a strip away) is shortened as a
    // folding one is: a shorter strip keeps that strip.
    let folds = |e: &KernelError| matches!(e, KernelError::Invalid(m) if m.contains("fold over itself") || m.contains("cut a strip away entirely"));
    let counts = crate::record::counts(&[body]);
    // The strip `length` long cut at the targets, or `None` where they miss it (wholly or in
    // part); `Err` with the fold's message where that strip folds.
    let attempt = |length: f64| -> Result<Option<Body>> {
        let long = law_strip(body, at, angle, length)?;
        let mut cut = long.clone();
        for tool in tools {
            cut = match crate::trim_keep(&cut, tool, TrimKeep::Regions(&on_edges)) {
                Ok(next) => crate::record::after(next, &cut, &counts),
                Err(KernelError::Invalid(m)) if m.contains("does not cross") && tools.len() > 1 => cut,
                Err(KernelError::Invalid(_)) => return Ok(None),
                Err(e) => return Err(e),
            };
        }
        if keeps_far_edge(body, &long, &cut, far_tolerance(body.size(), length))? {
            return Ok(None);
        }
        Ok(Some(cut))
    };
    let folded = || KernelError::Invalid("the strip would fold over itself before it reaches the face it extends up to: use a smaller angle".into());
    let cut = match solidcore_ops::ruled_strip::up_to_target(reach, attempt, folds)? {
        Reach::Cut(cut) => cut,
        Reach::Missed => return Err(missed()),
        Reach::Folded => return Err(folded()),
    };
    sewn_to(body, &cut, edges.len())
}

/// The law extension of the picked `edges` (of `record`, picked by `at`) up to a whole body: the
/// strip built long enough to pass the whole of `target` ([`reach_of`]) and sewn to the surface,
/// then stopped where it first runs into the body's faces as they are, never extended
/// ([`crate::surface_trim::stop_extension`], as a natural extension up to a body is), keeping the
/// pieces the surface's own faces lie in. The surface itself is never cut (the stop cuts only
/// what the extension added). A strip part of which never meets the body, or that runs on past a
/// side of it, is refused, as the stop refuses it. Where the long strip folds over itself (or its
/// corners cut one of its strips away), a shorter one is built
/// ([`solidcore_ops::ruled_strip::up_to_target`]): only a body the strip reaches before it folds
/// is accepted. Where no strip that was built meets the body all along (a body smaller than the
/// extension, the long strip folding or not), the longest of them that the body missed in part is
/// cut by the surfaces of the faces it meets first, extended ([`law_past_the_body`]), never a
/// longer one that folds.
fn law_up_to_body(body: &Body, at: &[Vec3], record: &brep::Brep, edges: &BTreeSet<usize>, angle: f64, target: &Body) -> Result<(Body, Vec<usize>)> {
    let reach = reach_of(body, at, target)?;
    let inside = (0..body.face_count()).map(|f| crate::surface_untrim::face_point(body, f)).collect::<Result<Vec<_>>>()?;
    let folds = |e: &KernelError| matches!(e, KernelError::Invalid(m) if m.contains("fold over itself") || m.contains("cut a strip away entirely"));
    // The extension `length` long stopped at the body, or `None` where part of it never meets
    // the body (a shorter strip may still reach it before folding: the stop says which).
    let missed_by = |e: &KernelError| matches!(e, KernelError::Invalid(m) if m.contains("never meets the body"));
    // The stop's own refusal of a strip that was built (it runs on past a side of the body, or
    // the body cuts the surface), or an internal failure building one, the first internal
    // failure over any other ([`noted`]): the search takes any failure as a fold while it
    // lengthens a strip again, and this says why instead.
    let mut refused = None;
    // The longest strip that was built and that the body missed in part.
    let mut longest_missed: Option<f64> = None;
    let attempt = |length: f64| -> Result<Option<Body>> {
        let long = law(body, at, edges.len(), angle, length).map_err(|e| noted(&mut refused, e, false))?;
        match crate::surface_trim::stop_extension(&long, body, &inside, target) {
            Ok(cut) => Ok(Some(crate::record::after(cut, &long, &crate::record::counts(&[body])))),
            Err(e) if missed_by(&e) => {
                longest_missed = Some(longest_missed.map_or(length, |l| l.max(length)));
                Ok(None)
            }
            Err(e) => Err(noted(&mut refused, e, true)),
        }
    };
    let found = solidcore_ops::ruled_strip::up_to_target(reach, attempt, folds)?;
    // Missed, or folded past a strip the body missed in part, the stop refusing none.
    let short = matches!(found, Reach::Missed | Reach::Folded) && refused.is_none();
    match (reached_body(found, refused), longest_missed) {
        (Ok(cut), _) => Ok((cut, Vec::new())),
        (Err(missed), Some(length)) if short => law_past_the_body(body, at, record, edges, angle, target, length, &inside, missed),
        (Err(e), _) => Err(e),
    }
}

/// A law extension up to a whole body smaller than it ([`law_up_to_body`] found part of the strip
/// that never meets it): the strip `reach` long (one that was built and that the body missed in
/// part, so short of any fold), sewn to the surface, meets the target first on
/// some faces ([`crate::surface_trim::faces_met_first`]); of those whose surfaces pass the surface
/// by ([`stopping_faces`]), the strip is cut by the surfaces, each extended, as up to one face,
/// and sewn to the surface ([`law_up_to_tools`]). With those faces. `missed` (the search's miss
/// or fold) is told where the strip can't be built or meets no face from in front. Refused, as [`past_the_body`]
/// refuses it, where the cut does not end on those faces where the strip meets them.
#[allow(clippy::too_many_arguments)]
fn law_past_the_body(
    body: &Body,
    at: &[Vec3],
    record: &brep::Brep,
    edges: &BTreeSet<usize>,
    angle: f64,
    target: &Body,
    reach: f64,
    inside: &[Vec3],
    missed: KernelError,
) -> Result<(Body, Vec<usize>)> {
    let Ok(long) = law(body, at, edges.len(), angle, reach) else { return Err(missed) };
    let met = crate::surface_trim::faces_met_first(&long, body, inside, target)?;
    let met = stopping_faces(body, target, met, missed)?;
    let tools: Vec<SplitTool> = met.iter().map(|(face, _)| SplitTool::Face { body: target, face: *face }).collect();
    // Already sewn to the surface.
    let out = law_up_to_tools(body, at, record, edges, angle, &tools, reach).map_err(|e| match e {
        KernelError::Invalid(m) if m.contains("never reaches") => runs_past_the_body(),
        e => e,
    })?;
    let points: Vec<Vec3> = met.iter().flat_map(|(_, p)| p.iter().copied()).collect();
    if !ends_on(&out, &points, on_tolerance(&out, target))? {
        return Err(stops_off_the_body());
    }
    Ok((out, met.into_iter().map(|(f, _)| f).collect()))
}

/// `e`, a failure of a law strip up to a body (`stopped`: the stop's, else building the strip),
/// noted in `refused` ([`kept_refusal`]) unless it is a strip that could not be built short of
/// an internal failure: one so near its fold it can't be built is a fold
/// ([`solidcore_ops::ruled_strip::up_to_target`]), never told.
fn noted(refused: &mut Option<KernelError>, e: KernelError, stopped: bool) -> KernelError {
    if stopped || matches!(e, KernelError::Internal(_)) {
        *refused = kept_refusal(refused.take(), &e);
    }
    e
}

/// The stop's refusal kept of `saved` and a new one `e`: the first internal failure, else the
/// first refusal ([`law_up_to_body`]).
fn kept_refusal(saved: Option<KernelError>, e: &KernelError) -> Option<KernelError> {
    match saved {
        Some(s @ KernelError::Internal(_)) => Some(s),
        Some(s) if !matches!(e, KernelError::Internal(_)) => Some(s),
        _ => Some(e.clone()),
    }
}

/// What a law extension up to a whole body comes to ([`law_up_to_body`]): the strip cut, a miss,
/// or a fold, unless the stop refused a strip it was given (`refused`), whose reason is told. A
/// strip found later still stands over a refusal of a longer one (a strip that ran on past a
/// side of the body); an internal failure of the stop is never hidden by one.
fn reached_body<T>(reach: Reach<T>, refused: Option<KernelError>) -> Result<T> {
    match (reach, refused) {
        (_, Some(e @ KernelError::Internal(_))) => Err(e),
        (Reach::Cut(cut), _) => Ok(cut),
        (_, Some(e)) => Err(e),
        (Reach::Missed, None) => Err(KernelError::Invalid("part of the extension never meets the body it would extend up to".into())),
        (Reach::Folded, None) => {
            Err(KernelError::Invalid("the strip would fold over itself before it reaches the body it extends up to: use a smaller angle".into()))
        }
    }
}

/// Whether `cut`, the law strip `long` cut at a target, still holds part of the strip's far edge
/// (the target missed the strip there): a point of a far edge (an edge of `long` with neither
/// end on the surface `body`) within `tol` of `cut`.
fn keeps_far_edge(body: &Body, long: &Body, cut: &Body, tol: f64) -> Result<bool> {
    for e in long.edges(tol)? {
        let (Some(a), Some(b)) = (e.points.first(), e.points.last()) else { continue };
        if body.face_at(*a, tol).is_some() || body.face_at(*b, tol).is_some() {
            continue;
        }
        if e.points.iter().chain([&e.mid]).any(|p| cut.face_at(*p, 2.0 * tol).is_some()) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn failed(what: &str, e: impl crate::Cause) -> KernelError {
    crate::smlib_error(format!("SMLib extend: {what}"), e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{measure, patch_region};
    use cad_geom::det::DetMath;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    /// The neighbouring piece's conversion for the join keeps its errors, as
    /// [`a_kernel_defect_joining_the_edges_is_internal`] keeps the join's: a kernel defect
    /// converting it stays [`KernelError::Internal`], a refusal to take it fails the extension;
    /// neither is the crease, since the join never ran.
    #[test]
    fn a_piece_the_kernel_cannot_convert_is_no_crease() {
        for (internal, defect) in [(true, true), (false, false)] {
            let mut piece = crate::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
            piece.ops =
                std::sync::Arc::new(crate::form_cell::FormCell::refused_for(crate::body::OpsRefusal { why: "test refusal".into(), internal }));
            match joined_in(&piece, &[0]) {
                Err(KernelError::Internal(m)) if defect => assert!(m.contains("test refusal"), "{m}"),
                Err(KernelError::Failed(m)) if !defect => assert!(m.contains("test refusal"), "{m}"),
                other => panic!("internal {internal}: {:?}", other.err()),
            }
        }
    }

    /// A kernel defect while joining the edges beside the extension stays
    /// [`KernelError::Internal`]; a cancelled join fails the extension; a refusal, the edges
    /// turning there, is the crease.
    #[test]
    fn a_kernel_defect_joining_the_edges_is_internal() {
        assert!(matches!(
            join_refusal(solidcore_ops::Error::Internal("boom".into())),
            Err(KernelError::Internal(m)) if m.contains("boom")
        ));
        assert!(matches!(join_refusal(solidcore_ops::Error::Cancelled), Err(KernelError::Failed(_))));
        assert_eq!(join_refusal(solidcore_ops::Error::Unsupported("turns")), Ok(()));
    }

    /// A trim grown 10 or more crosses its face's own outline; a target 3 out is cut by any
    /// shorter one. The up-to search shortens past the crossing as past a fold: from 100 it is
    /// halved to 6.25 (100 / 2^4), which reaches the target.
    #[test]
    fn an_up_to_search_shortens_past_a_trim_crossing_its_outline() {
        let crossing = || KernelError::Invalid("the grown trim crosses the face's own outline".into());
        let got = searched(100.0, |l| if l >= 10.0 { Err(crossing()) } else { Ok((l >= 3.0).then_some(l)) });
        assert_eq!(got, Ok(Reach::Cut(6.25)));
    }

    /// An extension folds from 10 on and a target 8 out is missed short of that; between 5
    /// (the first that does not fold) and 10 every length fails for another reason (the target
    /// cuts the surface). Lengthening again, the search takes those failures as folds; their
    /// reason is said, not a fold.
    #[test]
    fn an_up_to_search_says_a_failure_met_lengthening_again() {
        let other = KernelError::Invalid("the body it extends up to cuts the surface itself".into());
        let got = searched(20.0, |l| {
            if l >= 10.0 {
                Err(KernelError::Invalid("the offset folds over itself".into()))
            } else if l > 5.0 {
                Err(other.clone())
            } else {
                Ok(None::<f64>)
            }
        });
        assert_eq!(got, Err(other));
    }

    /// A search stopped while it narrows down (the reach too long, half of it missing the
    /// target): the attempt that met the stop gives the answer, its failure, over a refusal met
    /// before it, and no length is tried after it.
    #[test]
    fn an_up_to_search_stops_where_its_work_is_stopped() {
        let other = KernelError::Invalid("the body it extends up to cuts the surface itself".into());
        let stopped = KernelError::Failed("the extension cancelled".into());
        let stop = solidcraft_smlib::stop::Stop::new();
        let mut calls = 0;
        let got = stop.within(|| {
            searched(20.0, |l| {
                calls += 1;
                match calls {
                    1 => Err(KernelError::Invalid("the offset folds over itself".into())),
                    2 => Ok(None::<f64>),
                    3 => Err(other.clone()),
                    _ => {
                        stop.stop();
                        assert!(l > 10.0 && l < 20.0, "{l}");
                        Err(stopped.clone())
                    }
                }
            })
        });
        assert_eq!((got, calls), (Err(stopped), 4));
    }

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }
    fn area(b: &Body) -> f64 {
        measure(b).unwrap().area
    }
    fn with(mode: ExtendMode, limit: ExtendLimit, neighbours: bool) -> ExtendOptions {
        ExtendOptions { mode, limit, neighbours, angle: 0.0 }
    }
    fn natural(d: f64) -> ExtendOptions<'static> {
        with(ExtendMode::Natural, ExtendLimit::Distance(d), true)
    }
    fn edges(b: &Body) -> usize {
        b.edge_count()
    }
    fn square() -> Body {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        patch_region(&Plane::XY, &r).unwrap()
    }
    /// A strip of the cylinder of radius 10 about Z, heights 0…20, angles 0…`sweep`: the arc
    /// extruded, one face, its edges two generators and two arcs.
    fn cylinder_strip(sweep: f64) -> Body {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep }];
        crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap()
    }

    /// Arc length of z = x²/20 from 0 to x.
    fn parabola_arc(x: f64) -> f64 {
        0.5 * x * (1.0 + (x / 10.0).det_powi(2)).sqrt() + 5.0 * (x / 10.0).det_asinh()
    }
    /// The parabolic sheet z = x²/20 over 0 ≤ x, y ≤ 10: the parabola (a quadratic Bézier,
    /// sketched on the plane y = 0 whose sketch y is −z) extruded 10 along y.
    fn parabola() -> Body {
        let p = vec![Seg2::Conic { a: Vec2::new(0.0, 0.0), apex: Vec2::new(5.0, 0.0), b: Vec2::new(10.0, -5.0), w: 1.0 }];
        crate::extrude_sheet(&Plane::XZ, &[p], 0.0, 10.0).unwrap()
    }

    /// Two faces of one body, in the plane y = 0 with a 3 mm gap between them: each corner
    /// extended 1.5 lands on the plane x = 0 where the other reaches too. They stay two faces,
    /// each extended as it would be alone.
    #[test]
    fn faces_apart_extend_without_taking_each_other_in() {
        let line = |a: f64, b: f64| vec![Seg2::Line { a: Vec2::new(a, 0.0), b: Vec2::new(b, 0.0) }];
        let two = crate::extrude_sheet(&Plane::XY, &[line(1.5, 10.0), line(-10.0, -1.5)], 1.5, 10.0).unwrap();
        assert!(rel(area(&two), 144.5) < 1e-9);
        let first = extend_surface(&two, &[Vec3::new(1.5, 0.0, 5.0), Vec3::new(5.0, 0.0, 1.5)], &natural(1.5)).unwrap();
        assert!(rel(area(&first), 172.25) < 1e-9, "{}", area(&first));
        assert_eq!(first.face_count(), 2);
        let both = extend_surface(&first, &[Vec3::new(-1.5, 0.0, 5.0), Vec3::new(-5.0, 0.0, 1.5)], &natural(1.5)).unwrap();
        assert!(rel(area(&both), 200.0) < 1e-9, "{}", area(&both));
        assert_eq!((both.face_count(), edges(&both)), (2, 8));
        // The one edge that reaches the other face leaves two faces as well.
        let inner = extend_surface(&first, &[Vec3::new(-1.5, 0.0, 5.0)], &natural(1.5)).unwrap();
        assert_eq!((inner.face_count(), edges(&inner)), (2, 8));
    }

    /// The default (natural, by a distance, neighbours lengthened) on a plane's straight edges
    /// is today's planar extension, exactly; the general path builds the same square.
    #[test]
    fn a_planar_extension_is_unchanged() {
        let s = square();
        let old = crate::extend(&s, &[Vec3::new(10.0, 5.0, 0.0)], 5.0).unwrap();
        let new = extend_surface(&s, &[Vec3::new(10.0, 5.0, 0.0)], &natural(5.0)).unwrap();
        assert_eq!(measure(&old).unwrap().area, measure(&new).unwrap().area);
        assert_eq!(edges(&old), edges(&new));
        // Up to the plane x = 15 takes the general path: the same 15 × 10, its lengthened sides
        // one edge each.
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(15.0, 0.0, 0.0), Vec3::X).unwrap());
        let up = extend_surface(&s, &[Vec3::new(10.0, 5.0, 0.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        assert!(rel(area(&up), 150.0) < 1e-9, "{}", area(&up));
        assert_eq!((up.face_count(), edges(&up)), (1, 4));
        // Up to x = 17: 170.
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(17.0, 0.0, 0.0), Vec3::X).unwrap());
        let up = extend_surface(&s, &[Vec3::new(10.0, 5.0, 0.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        assert!(rel(area(&up), 170.0) < 1e-9, "{}", area(&up));
        let bb = measure(&up).unwrap().bbox;
        assert!((bb.max.x - 17.0).abs() < 1e-9, "{bb:?}");
    }

    /// A cylinder strip (radius 10, a quarter turn, heights 0…20): extended 5 along its axis
    /// (its top arc picked), 10 · π/2 · 25; 5 around its circumference (a straight edge
    /// picked), 10 · (π/2 + ½) · 20; both, meeting at the box's corner, 10 · (π/2 + ½) · 25; up
    /// to the plane z = 30, 10 · π/2 · 30. Each stays one cylindrical face; the sides along the
    /// extension are the old edges lengthened.
    #[test]
    fn a_cylinder_strip_extended_along_its_axis_and_around() {
        let c = cylinder_strip(FRAC_PI_2);
        assert!(rel(area(&c), 100.0 * PI) < 1e-3);
        let top = Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0);
        let side = Vec3::new(0.0, 10.0, 10.0);
        let cylinder =
            |b: &Body| matches!(crate::face_surface(b, 0), Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-6);

        let up = extend_surface(&c, &[top], &natural(5.0)).unwrap();
        let want = 10.0 * FRAC_PI_2 * 25.0;
        assert!(rel(area(&up), want) < 1e-3, "{} vs {want}", area(&up)); // (measured on meshes)
        assert!((measure(&up).unwrap().bbox.max.z - 25.0).abs() < 1e-6);
        assert!(up.face_count() == 1 && cylinder(&up) && edges(&up) == 4, "{}", edges(&up));

        let round = extend_surface(&c, &[side], &natural(5.0)).unwrap();
        let want = 10.0 * (FRAC_PI_2 + 0.5) * 20.0;
        assert!(rel(area(&round), want) < 1e-3, "{} vs {want}", area(&round)); // (measured on meshes)
        assert!(round.face_count() == 1 && cylinder(&round) && edges(&round) == 4);
        // The moved edge is at angle π/2 + ½ (5 mm of arc): x = −10 sin ½.
        assert!((measure(&round).unwrap().bbox.min.x + 10.0 * 0.5f64.det_sin()).abs() < 1e-6, "{:?}", measure(&round).unwrap().bbox);

        let both = extend_surface(&c, &[top, side], &natural(5.0)).unwrap();
        let want = 10.0 * (FRAC_PI_2 + 0.5) * 25.0;
        assert!(rel(area(&both), want) < 1e-3, "{} vs {want}", area(&both)); // (measured on meshes)

        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 30.0), Vec3::Z).unwrap());
        let to = extend_surface(&c, &[top], &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        let want = 10.0 * FRAC_PI_2 * 30.0;
        assert!(rel(area(&to), want) < 1e-3, "{} vs {want}", area(&to)); // (measured on meshes)
        assert!((measure(&to).unwrap().bbox.max.z - 30.0).abs() < 1e-6);

        // The history: the face is the one it was, trimmed differently.
        let h = up.history().unwrap();
        assert_eq!(h.faces.first().map(|f| f.change), Some(crate::history::Change::Modified));
    }

    /// The same strip swept as a B-spline sheet (a rational arc extruded): its end spans
    /// continue as themselves, so the extension stays on the cylinder.
    #[test]
    fn an_extruded_cylinder_strip_continues_on_its_cylinder() {
        let sheet = cylinder_strip(FRAC_PI_2);
        let top = Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0);
        let up = extend_surface(&sheet, &[top], &natural(5.0)).unwrap();
        let want = 10.0 * FRAC_PI_2 * 25.0;
        assert!(rel(area(&up), want) < 1e-3, "{} vs {want}", area(&up)); // (measured on meshes)
        let round = extend_surface(&sheet, &[Vec3::new(0.0, 10.0, 10.0)], &natural(5.0)).unwrap();
        let want = 10.0 * (FRAC_PI_2 + 0.5) * 20.0;
        assert!(rel(area(&round), want) < 1e-3, "{} vs {want}", area(&round)); // (measured on meshes)
        assert!(matches!(crate::face_surface(&round, 0), Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-6));
    }

    /// The parabolic B-spline sheet z = x²/20 (0 ≤ x, y ≤ 10) extended 5 past its edge x = 10,
    /// naturally: the parabola itself continues, 5 mm of arc further (to x* where its arc
    /// length grows by 5): area 10 · (s(10) + 5), reaching z = x*²/20.
    #[test]
    fn a_bspline_extended_naturally() {
        let p = parabola();
        let base = 10.0 * parabola_arc(10.0);
        assert!(rel(area(&p), base) < 1e-4, "{} vs {base}", area(&p)); // (measured on meshes)
        let edge = [Vec3::new(10.0, 5.0, 5.0)];
        let nat = extend_surface(&p, &edge, &natural(5.0)).unwrap();
        let (mut lo, mut hi) = (10.0, 20.0);
        for _ in 0..100 {
            let m = 0.5 * (lo + hi);
            if parabola_arc(m) - parabola_arc(10.0) < 5.0 { lo = m } else { hi = m }
        }
        let x = 0.5 * (lo + hi);
        let bb = measure(&nat).unwrap().bbox;
        assert!((bb.max.x - x).abs() < 1e-6 && (bb.max.z - x * x / 20.0).abs() < 1e-6, "{bb:?} vs x* = {x}");
        assert!(rel(area(&nat), base + 50.0) < 1e-4, "{} vs {}", area(&nat), base + 50.0); // (measured on meshes)
        assert_eq!(nat.face_count(), 1);
    }

    /// Back to the surface's own bounds: the half saddle (a B-spline over 0…10 × 0…10, x from 0
    /// to 5) goes back to its whole patch; the half cylinder trimmed by a slanted plane (top
    /// from z = 15 down to 10 and back) goes back to its span, heights 0…15: 150π.
    #[test]
    fn extended_back_to_the_surfaces_bounds() {
        let front = (Plane::XZ, vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }]);
        let back = (Plane { origin: Vec3::new(0.0, 10.0, 0.0), ..Plane::XZ }, vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, -10.0) }]);
        let saddle = crate::loft_sheet(&[front, back]).unwrap();
        let cut = SplitTool::Plane(Plane::from_normal(Vec3::new(5.0, 0.0, 0.0), Vec3::X).unwrap());
        let half = crate::trim(&saddle, &cut, Vec3::new(1.0, 5.0, 0.5)).unwrap();
        let bounds = with(ExtendMode::Natural, ExtendLimit::Bounds, true);
        let whole = extend_surface(&half, &[Vec3::new(5.0, 5.0, 2.5)], &bounds).unwrap();
        let bb = measure(&whole).unwrap().bbox;
        assert!((bb.max.x - 10.0).abs() < 1e-9 && (bb.max.z - 10.0).abs() < 1e-9, "{bb:?}");
        // Already there: refused.
        assert!(extend_surface(&whole, &[Vec3::new(10.0, 5.0, 5.0)], &bounds).is_err());

        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::new(0.0, 0.5, 1.0)).unwrap());
        let cut = crate::trim(&sheet, &tool, Vec3::new(0.0, 10.0, 1.0)).unwrap();
        let back = extend_surface(&cut, &[Vec3::new(0.0, 10.0, 10.0)], &bounds).unwrap();
        let a = area(&back);
        assert!(rel(a, 150.0 * PI) < 1e-3, "{a} vs {}", 150.0 * PI); // (measured on meshes)
        assert!((measure(&back).unwrap().bbox.max.z - 15.0).abs() < 1e-6);
    }

    /// Three cubic spans of a spline meeting tangent, extruded 0…20 along Z: a sheet of three
    /// faces, as a fit-point spline's surface is (#3830).
    fn spline_spans() -> Body {
        let v = Vec2::new;
        let c = |p0, p1, p2, p3| Seg2::Cubic { p0, p1, p2, p3 };
        let chain = vec![
            c(v(0.0, 0.0), v(5.0, 0.0), v(10.0, 5.0), v(15.0, 5.0)),
            c(v(15.0, 5.0), v(20.0, 5.0), v(25.0, 0.0), v(30.0, 0.0)),
            c(v(30.0, 0.0), v(35.0, 0.0), v(40.0, 5.0), v(45.0, 5.0)),
        ];
        crate::extrude_sheet(&Plane::XY, &[chain], 0.0, 20.0).unwrap()
    }

    /// A sheet of several faces grows face by face (#3830): its end edge (the last span's
    /// generator) 10 further, the last span continued, 10 · 20 more; the middle span's top edge
    /// 5 up takes its tangent neighbours with it, the whole spline 25 tall. The faces stay three,
    /// sewn as before, each the face it was.
    #[test]
    fn a_sheet_of_tangent_faces_grows_face_by_face() {
        let s = spline_spans();
        assert_eq!(s.face_count(), 3);
        let base = area(&s);
        let end = extend_surface(&s, &[Vec3::new(45.0, 5.0, 10.0)], &natural(10.0)).unwrap();
        assert!(rel(area(&end), base + 200.0) < 1e-4, "{} vs {}", area(&end), base + 200.0); // (measured on meshes)
        assert_eq!((end.face_count(), edges(&end)), (3, edges(&s)));
        assert!(measure(&end).unwrap().bbox.max.x > 50.0, "{:?}", measure(&end).unwrap().bbox);
        let h = end.history().unwrap();
        let changes: Vec<Change> = h.faces.iter().map(|f| f.change).collect();
        assert_eq!(changes.iter().filter(|c| **c == Change::Modified).count(), 1, "{changes:?}");

        let up = extend_surface(&s, &[Vec3::new(22.5, 2.5, 20.0)], &natural(5.0)).unwrap();
        assert!(rel(area(&up), base * 25.0 / 20.0) < 1e-4, "{} vs {}", area(&up), base * 25.0 / 20.0); // (measured on meshes)
        assert_eq!((up.face_count(), edges(&up)), (3, edges(&s)));
        assert!((measure(&up).unwrap().bbox.max.z - 25.0).abs() < 1e-6);
    }

    /// Across a crease the face next door grows only when its edge is picked too: an L of two
    /// planes, one top edge refused (it would run past the other wall), both 5 up, 25 · 20.
    #[test]
    fn a_crease_grows_only_when_both_edges_are_picked() {
        let l =
            vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }, Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) }];
        let s = crate::extrude_sheet(&Plane::XY, &[l], 0.0, 20.0).unwrap();
        assert_eq!(s.face_count(), 2);
        let e = extend_surface(&s, &[Vec3::new(5.0, 0.0, 20.0)], &natural(5.0)).unwrap_err();
        assert!(e.to_string().contains("crease"), "{e}");
        let both = extend_surface(&s, &[Vec3::new(5.0, 0.0, 20.0), Vec3::new(10.0, 5.0, 20.0)], &natural(5.0)).unwrap();
        assert!(rel(area(&both), 500.0) < 1e-9, "{}", area(&both));
        assert_eq!((both.face_count(), edges(&both)), (2, edges(&s)));
    }

    /// The issue's corner (#31079): a floor (the 20 square on XY), wall A on x = 0 and a spline
    /// wall B (the cubic from the origin through y < 0 to (20, 0), its first leg along (5, −4)),
    /// 10 high, sewn into one sheet of three faces meeting at the origin and trimmed by the plane
    /// z = 8 − 0.2x − 0.3y, so both wall tops are trimmed edges. Both tops extended 5 together.
    /// Grown alone, A (its top falling 0.3 a unit of y) carries the edge it shares with B up to
    /// z = 8 + 5√1.09 = 13.22, and B (its top all but level where it leaves the corner: its
    /// tangent (5, −4)/√41 against the plane's slope (0.2, 0.3) falls 0.2·5/√41 − 0.3·4/√41 < 0.04
    /// a unit) to below 13.01: the two part. Grown together A sets the corner and is what it is
    /// alone, its area from 160 − 60 = 100 to 100 + 20 · 5√1.09; B moves on, parallel across its
    /// surface, to meet it there. The floor stays 400 − ½ · 10 · 20/3. One sheet of three faces;
    /// the walls share one edge, the corner line from the origin to (0, 0, 8 + 5√1.09), on A's
    /// plane and on B's surface; every edge of B lies on B's spline surface (the cubic extruded
    /// from z = −10 to 40, which every continuity continues as itself along its straight rulings).
    /// Natural, Tangent and Curvature alike. Untrimmed, the same corner still grows face by face
    /// as before (grown alone, the faces meet), with as many edges.
    #[test]
    fn a_trimmed_corner_of_three_faces_grows_together() {
        let v = Vec2::new;
        let cubic = || vec![Seg2::Cubic { p0: v(0.0, 0.0), p1: v(5.0, -4.0), p2: v(14.0, -3.0), p3: v(20.0, 0.0) }];
        let floor =
            patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&[v(0.0, 0.0), v(20.0, 0.0), v(20.0, 20.0), v(0.0, 20.0)]), holes: vec![] })
                .unwrap();
        let wall_a = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: v(0.0, 0.0), b: v(0.0, 20.0) }]], 0.0, 10.0).unwrap();
        let wall_b = crate::extrude_sheet(&Plane::XY, &[cubic()], 0.0, 10.0).unwrap();
        let corner = crate::stitch(&[&floor, &wall_a, &wall_b], 0.0).unwrap();
        assert_eq!(corner.face_count(), 3);
        let reference = crate::extrude_sheet(&Plane::XY, &[cubic()], -10.0, 40.0).unwrap();
        let on_b = |p: Vec3| crate::point_closest(p, &reference, crate::Members::Faces(&[0])).unwrap().unwrap().distance;
        // B's top at the cubic's middle, (9.625, −2.625), where the plane is at 6.8625
        let tops = [Vec3::new(0.0, 10.0, 5.0), Vec3::new(9.625, -2.625, 6.8625)];

        // Untrimmed: grown alone, the faces meet (as before #31079).
        let up = extend_surface(&corner, &[Vec3::new(0.0, 10.0, 10.0), Vec3::new(9.625, -2.625, 10.0)], &natural(5.0)).unwrap();
        assert_eq!((up.face_count(), edges(&up)), (3, edges(&corner)));

        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 8.0), Vec3::new(0.2, 0.3, 1.0)).unwrap());
        let cut = crate::trim(&corner, &tool, Vec3::new(10.0, 10.0, 0.0)).unwrap();
        assert_eq!(cut.face_count(), 3);
        let rise = 5.0 * 1.09f64.sqrt();
        for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
            let out = extend_surface(&cut, &tops, &with(mode, ExtendLimit::Distance(5.0), true)).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
            assert_eq!(out.face_count(), 3, "{mode:?}");
            let (mut floor_f, mut a_f, mut b_f) = (None, None, None);
            for f in 0..3 {
                let p = crate::surface_untrim::face_point(&out, f).unwrap();
                if p.z.abs() < 1e-9 {
                    floor_f = Some(f);
                } else if p.x.abs() < 1e-9 {
                    a_f = Some(f);
                } else {
                    b_f = Some(f);
                }
            }
            let (floor_f, a_f, b_f) = (floor_f.unwrap(), a_f.unwrap(), b_f.unwrap());
            let a_area = out.face_area(a_f).unwrap().unwrap();
            let want = 100.0 + 20.0 * rise;
            assert!(rel(a_area, want) < 1e-6, "{mode:?}: A {a_area} vs {want}");
            let floor_area = out.face_area(floor_f).unwrap().unwrap();
            let want = 400.0 - 100.0 / 3.0;
            assert!(rel(floor_area, want) < 1e-6, "{mode:?}: floor {floor_area} vs {want}");
            let r = out.record();
            let at = [0.0, 0.0, 8.0 + rise];
            assert!(r.vertices.iter().any(|x| x.point.iter().zip(at).all(|(p, q)| (p - q).abs() < 1e-6)), "{mode:?}: no corner at {at:?}");
            let samples = |e: &brep::Edge| -> Vec<Vec3> {
                let c = ExactCurve::read(e.parameters()).unwrap();
                let [t0, t1] = e.interval;
                (0..=8).map(|i| c.point(t0 + (t1 - t0) * i as f64 / 8.0).unwrap()).collect()
            };
            let uses = |e: &brep::Edge, f: usize| e.uses.iter().any(|u| u.face as usize == f);
            let mut shared = 0;
            for e in &r.edges {
                if uses(e, b_f) {
                    for p in samples(e) {
                        assert!(on_b(p) < 1e-6, "{mode:?}: {p} off B's surface by {}", on_b(p));
                    }
                }
                if uses(e, a_f) && uses(e, b_f) {
                    shared += 1;
                    for p in samples(e) {
                        assert!(p.x.abs() < 1e-6 && p.y.abs() < 1e-6, "{mode:?}: {p} off the corner line");
                    }
                }
            }
            assert_eq!(shared, 1, "{mode:?}: the walls share one edge");
        }
        // Only one top picked: refused, as for any crease (its neighbour's edge is not picked).
        let e = extend_surface(&cut, &tops[..1], &natural(5.0)).unwrap_err();
        assert!(e.to_string().contains("crease"), "{e}");
    }

    /// A trimmed corner with a closed form on both faces (#31079): a quarter cylinder wall
    /// (radius 10 about Z, from (10, 0) to (0, 10)) cut level at z = 15, and a flat wall on y = 0
    /// from x = 10 to 30 cut by the plane through (10, 0, 15) with normal (0.5, 0, 1), its top
    /// falling from 15 to 5, sewn along the ruling at (10, 0). Both tops extended 5. Alone the
    /// flat wall carries the ruling up 5√1.25 = 2.5√5, the cylinder (its level top moved straight
    /// up its rulings) 5: the flat wall sets the corner, and the cylinder moves on 2.5√5 to meet
    /// it, to 5π (15 + 2.5√5) (a quarter of 2π r h); the flat wall grows from 200 by 20 · 2.5√5.
    /// Two faces, one shared edge up to (10, 0, 15 + 2.5√5). Every continuity alike.
    #[test]
    fn a_trimmed_cylinder_wall_moves_on_to_meet_a_slanted_flat_one() {
        let v = Vec2::new;
        let arc = vec![Seg2::Arc { center: v(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 }];
        let round = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let level = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::Z).unwrap());
        let mid = Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 1.0);
        let round = crate::trim(&round, &level, mid).unwrap();
        let flat = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: v(10.0, 0.0), b: v(30.0, 0.0) }]], 0.0, 20.0).unwrap();
        let slant = SplitTool::Plane(Plane::from_normal(Vec3::new(10.0, 0.0, 15.0), Vec3::new(0.5, 0.0, 1.0)).unwrap());
        let flat = crate::trim(&flat, &slant, Vec3::new(20.0, 0.0, 1.0)).unwrap();
        let corner = crate::stitch(&[&flat, &round], 0.0).unwrap();
        assert_eq!(corner.face_count(), 2);
        let rise = 2.5 * 5f64.sqrt();
        let tops = [Vec3::new(20.0, 0.0, 10.0), Vec3::new(mid.x, mid.y, 15.0)];
        for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
            let out = extend_surface(&corner, &tops, &with(mode, ExtendLimit::Distance(5.0), true)).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
            assert_eq!(out.face_count(), 2, "{mode:?}");
            let mut areas: Vec<f64> = (0..2).map(|f| out.face_area(f).unwrap().unwrap()).collect();
            areas.sort_by(f64::total_cmp);
            let (flat_want, round_want) = (200.0 + 20.0 * rise, 5.0 * PI * (15.0 + rise));
            assert!(rel(areas[0], flat_want) < 1e-6, "{mode:?}: {areas:?} vs {flat_want}");
            assert!(rel(areas[1], round_want) < 1e-6, "{mode:?}: {areas:?} vs {round_want}");
            let r = out.record();
            let at = [10.0, 0.0, 15.0 + rise];
            assert!(r.vertices.iter().any(|x| x.point.iter().zip(at).all(|(p, q)| (p - q).abs() < 1e-6)), "{mode:?}: no corner at {at:?}");
            assert_eq!(r.edges.iter().filter(|e| e.uses.len() == 2).count(), 1, "{mode:?}: the walls share one edge");
        }
    }

    /// The floor of #30988, 0…20 × 0…20 in z = 0.
    const FLOOR: [[f64; 2]; 4] = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];

    /// The planar region of `points` in z = 0.
    fn floor(points: &[[f64; 2]]) -> Body {
        let pts: Vec<Vec2> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&pts), holes: vec![] }).unwrap()
    }

    /// A wall 10 tall standing on the line y = 20, z = 0 over x `from`…`to` (one plane face, its
    /// surface's whole box).
    fn wall(from: f64, to: f64) -> Body {
        crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(from, 20.0), b: Vec2::new(to, 20.0) }]], 0.0, 10.0).unwrap()
    }

    /// Two sheets stitched into one body of two faces, the longer edge split where the shorter
    /// one ends.
    fn sewn_up(a: &Body, b: &Body) -> Body {
        let s = crate::stitch(&[a, b], 0.0).unwrap();
        assert_eq!(s.face_count(), 2);
        s
    }

    /// Whether `b` has an edge of `uses` face uses from `p` to `q` (either way).
    fn edge_between(b: &Body, p: Vec3, q: Vec3, uses: usize) -> bool {
        let r = b.record();
        let at = |v: u32| r.vertices.get(v as usize).map(|x| Vec3::new(x.point[0], x.point[1], x.point[2]));
        r.edges.iter().any(|e| {
            e.uses.len() == uses
                && match (at(e.vertices[0]), at(e.vertices[1])) {
                    (Some(a), Some(z)) => (a.dist(p) < 1e-6 && z.dist(q) < 1e-6) || (a.dist(q) < 1e-6 && z.dist(p) < 1e-6),
                    _ => false,
                }
        })
    }

    /// #30988: a wall standing on part of the floor's back edge (x 0…10 of 0…20), its free side
    /// x = 10 pushed 5, grows along that edge: the wall 15 × 10, the floor as it was, 400 + 150 =
    /// 550, two faces and as many edges as before (the floor's back edge split at x = 15 instead
    /// of 10), the wall's bottom sewn to the floor from x = 0 to 15 and the floor's edge free from
    /// 15 to 20. Tangent and curvature continue a plane as itself: the same. Only the wall
    /// changed.
    #[test]
    fn a_wall_on_part_of_an_edge_grows_along_it() {
        let s = sewn_up(&floor(&FLOOR), &wall(0.0, 10.0));
        assert!(rel(area(&s), 500.0) < 1e-9, "{}", area(&s));
        assert_eq!(edges(&s), 8);
        let at = [Vec3::new(10.0, 20.0, 5.0)];
        for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
            let out = extend_surface(&s, &at, &with(mode, ExtendLimit::Distance(5.0), true)).unwrap();
            assert!(rel(area(&out), 550.0) < 1e-9, "{mode:?}: {}", area(&out));
            assert_eq!((out.face_count(), edges(&out)), (2, 8), "{mode:?}");
            assert!(edge_between(&out, Vec3::new(0.0, 20.0, 0.0), Vec3::new(15.0, 20.0, 0.0), 2), "{mode:?}");
            assert!(edge_between(&out, Vec3::new(15.0, 20.0, 0.0), Vec3::new(20.0, 20.0, 0.0), 1), "{mode:?}");
            assert!(edge_between(&out, Vec3::new(15.0, 20.0, 0.0), Vec3::new(15.0, 20.0, 10.0), 1), "{mode:?}");
            let bb = measure(&out).unwrap().bbox;
            assert!(bb.min.dist(Vec3::new(0.0, 0.0, 0.0)) < 1e-9 && bb.max.dist(Vec3::new(20.0, 20.0, 10.0)) < 1e-9, "{mode:?}: {bb:?}");
        }
        let out = extend_surface(&s, &at, &natural(5.0)).unwrap();
        let changes: Vec<Change> = out.history().unwrap().faces.iter().map(|f| f.change).collect();
        assert_eq!(changes.iter().filter(|c| **c == Change::Modified).count(), 1, "{changes:?}");
    }

    /// The same wall pushed 10 reaches the end of the floor's edge: 400 + 200 = 600, its bottom
    /// sewn along the whole of that edge, now one edge (7 edges). Pushed 12 it would run on 2 past
    /// the floor's corner: refused. Up to the plane x = 15 it would be built long and trimmed back,
    /// running past the floor's edge first: not supported yet.
    #[test]
    fn a_wall_grows_along_an_edge_to_its_end_and_no_further() {
        let s = sewn_up(&floor(&FLOOR), &wall(0.0, 10.0));
        let at = [Vec3::new(10.0, 20.0, 5.0)];
        let out = extend_surface(&s, &at, &natural(10.0)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        assert_eq!((out.face_count(), edges(&out)), (2, 7));
        assert!(edge_between(&out, Vec3::new(0.0, 20.0, 0.0), Vec3::new(20.0, 20.0, 0.0), 2));
        let e = extend_surface(&s, &at, &natural(12.0)).unwrap_err();
        assert!(e.to_string().contains("past the end"), "{e}");
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(15.0, 0.0, 0.0), Vec3::X).unwrap());
        let e = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap_err();
        assert!(e.to_string().contains("not supported yet"), "{e}");
    }

    /// A wall over the floor's whole back edge, as before: its side alone is refused (the wall's
    /// bottom would run past the floor's corner, where the floor's edge turns), and with the
    /// floor's side picked too both grow 5: 25 × 20 + 25 × 10 = 750.
    #[test]
    fn a_wall_over_the_whole_edge_still_needs_the_floor_s_edge() {
        let s = sewn_up(&floor(&FLOOR), &wall(0.0, 20.0));
        let e = extend_surface(&s, &[Vec3::new(20.0, 20.0, 5.0)], &natural(5.0)).unwrap_err();
        assert!(e.to_string().contains("crease"), "{e}");
        let both = extend_surface(&s, &[Vec3::new(20.0, 20.0, 5.0), Vec3::new(20.0, 10.0, 0.0)], &natural(5.0)).unwrap();
        assert!(rel(area(&both), 750.0) < 1e-9, "{}", area(&both));
        assert_eq!((both.face_count(), edges(&both)), (2, edges(&s)));
    }

    /// Trimmed faces: the floor a trapezoid (0, 0), (30, 0), (20, 20), (0, 20), (30 + 20) / 2 · 20
    /// = 500, and the wall a plane face over x 0…10 with a 2 × 2 hole, 96. Its free side pushed
    /// 5 grows its trim within its plane, the hole kept: 146, 646 in all, the faces and edges as
    /// many as before, the wall's bottom sewn to the floor from x = 0 to 15.
    #[test]
    fn a_trimmed_wall_on_part_of_a_trimmed_floor_s_edge_grows_along_it() {
        let trapezoid = floor(&[[0.0, 0.0], [30.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
        // In the plane y = 20, whose sketch y is −z: z 0…10.
        let square = |a: f64, b: f64| Loop2::polygon(&[Vec2::new(a, -a), Vec2::new(b, -a), Vec2::new(b, -b), Vec2::new(a, -b)]);
        let holed = patch_region(
            &Plane { origin: Vec3::new(0.0, 20.0, 0.0), ..Plane::XZ },
            &Region2 { outer: square(0.0, 10.0), holes: vec![square(4.0, 6.0)] },
        )
        .unwrap();
        assert!(rel(area(&holed), 96.0) < 1e-9, "{}", area(&holed));
        let s = sewn_up(&trapezoid, &holed);
        let out = extend_surface(&s, &[Vec3::new(10.0, 20.0, 5.0)], &natural(5.0)).unwrap();
        assert!(rel(area(&out), 646.0) < 1e-9, "{}", area(&out));
        assert_eq!((out.face_count(), edges(&out)), (2, edges(&s)));
        assert!(edge_between(&out, Vec3::new(0.0, 20.0, 0.0), Vec3::new(15.0, 20.0, 0.0), 2));
    }

    /// A curved floor: the parabolic sheet z = x²/20 (0 ≤ x, y ≤ 10) and a wall in the plane
    /// x = 10 standing on its straight edge there (z = 5) over y 0…5, 10 tall, a crease of 45°.
    /// Its free side y = 5 pushed 3 grows along the floor's edge: 10 · s(10) + 10 · 8, the wall's
    /// bottom sewn to the floor from y = 0 to 8.
    #[test]
    fn a_wall_on_part_of_a_curved_floor_s_edge_grows_along_it() {
        let w = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 5.0) }]], 5.0, 15.0).unwrap();
        let s = sewn_up(&parabola(), &w);
        let out = extend_surface(&s, &[Vec3::new(10.0, 5.0, 10.0)], &natural(3.0)).unwrap();
        let want = 10.0 * parabola_arc(10.0) + 80.0;
        assert!(rel(area(&out), want) < 1e-4, "{} vs {want}", area(&out)); // (measured on meshes)
        assert_eq!((out.face_count(), edges(&out)), (2, edges(&s)));
        assert!(edge_between(&out, Vec3::new(10.0, 0.0, 5.0), Vec3::new(10.0, 8.0, 5.0), 2));
    }

    /// A curved shared edge: a cylinder wall (radius 10, 10 tall) standing on the arc of a half
    /// disc (radius 10, 50π) over angles 0…π/4. Its free side at π/4 pushed 5 round the axis:
    /// the cylinder continues along the disc's arc to π/4 + ½, 10 · 10 (π/4 + ½), 75π + 50 in
    /// all, the faces and edges as many as before. A tangent run-off leaves the arc: refused.
    /// Pushed 25, past the arc's end at π (10 · 3π/4 = 23.56 away): refused.
    #[test]
    fn a_cylinder_wall_grows_along_part_of_an_arc() {
        let disc = patch_region(
            &Plane::XY,
            &Region2 {
                outer: Loop2 {
                    segs: vec![
                        Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI },
                        Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
                    ],
                },
                holes: vec![],
            },
        )
        .unwrap();
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_4 }];
        let w = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 10.0).unwrap();
        let s = sewn_up(&disc, &w);
        let side = [Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 5.0)];
        let out = extend_surface(&s, &side, &natural(5.0)).unwrap();
        let want = 75.0 * PI + 50.0;
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        assert_eq!((out.face_count(), edges(&out)), (2, edges(&s)));
        let e = extend_surface(&s, &side, &with(ExtendMode::Tangent, ExtendLimit::Distance(5.0), true)).unwrap_err();
        assert!(e.to_string().contains("leaves the face next to it"), "{e}");
        let e = extend_surface(&s, &side, &natural(25.0)).unwrap_err();
        assert!(e.to_string().contains("past the end"), "{e}");
    }

    /// The cylinder wall of [`a_cylinder_wall_grows_along_part_of_an_arc`] over 0…3π/4, so that
    /// the edge it shares with the disc is longer than the arc running on from it (its circle the
    /// curve the join keeps): pushed 5 it continues along the arc to 3π/4 + ½, 50π + 10 · 10
    /// (3π/4 + ½) = 125π + 50; pushed 10, past the arc's end at π (10 · π/4 = 7.85 away): refused.
    #[test]
    fn a_long_cylinder_wall_grows_along_the_rest_of_an_arc() {
        let disc = patch_region(
            &Plane::XY,
            &Region2 {
                outer: Loop2 {
                    segs: vec![
                        Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI },
                        Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
                    ],
                },
                holes: vec![],
            },
        )
        .unwrap();
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 3.0 * FRAC_PI_4 }];
        let w = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 10.0).unwrap();
        let s = sewn_up(&disc, &w);
        let end = 3.0 * FRAC_PI_4;
        let side = [Vec3::new(10.0 * end.det_cos(), 10.0 * end.det_sin(), 5.0)];
        let out = extend_surface(&s, &side, &natural(5.0)).unwrap();
        let want = 125.0 * PI + 50.0;
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        assert_eq!((out.face_count(), edges(&out)), (2, edges(&s)));
        let e = extend_surface(&s, &side, &natural(10.0)).unwrap_err();
        assert!(e.to_string().contains("past the end"), "{e}");
    }

    /// Up to a target across a real crease is refused as the crease, as before (#30988 keeps the
    /// L's refusal): the L of two planes, one top edge up to the plane z = 30, and up to a sheet
    /// across the top. Along part of an edge, up to a target is not supported yet: the issue's
    /// wall up to a sheet standing at x = 15.
    #[test]
    fn up_to_a_target_across_a_crease_is_still_the_crease() {
        let l =
            vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }, Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) }];
        let s = crate::extrude_sheet(&Plane::XY, &[l], 0.0, 20.0).unwrap();
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 30.0), Vec3::Z).unwrap());
        let e = extend_surface(&s, &[Vec3::new(5.0, 0.0, 20.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap_err();
        assert!(e.to_string().contains("crease"), "{e}");
        let lid = patch_region(
            &Plane { origin: Vec3::new(0.0, 0.0, 30.0), ..Plane::XY },
            &Region2 {
                outer: Loop2::polygon(&[Vec2::new(-5.0, -5.0), Vec2::new(15.0, -5.0), Vec2::new(15.0, 15.0), Vec2::new(-5.0, 15.0)]),
                holes: vec![],
            },
        )
        .unwrap();
        let e = extend_surface(&s, &[Vec3::new(5.0, 0.0, 20.0)], &with(ExtendMode::Natural, ExtendLimit::UpToBody(&lid), true)).unwrap_err();
        assert!(e.to_string().contains("crease"), "{e}");

        let s = sewn_up(&floor(&FLOOR), &wall(0.0, 10.0));
        let stop = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(15.0, 15.0), b: Vec2::new(15.0, 25.0) }]], -5.0, 15.0).unwrap();
        let e = extend_surface(&s, &[Vec3::new(10.0, 20.0, 5.0)], &with(ExtendMode::Natural, ExtendLimit::UpToBody(&stop), true)).unwrap_err();
        assert!(e.to_string().contains("not supported yet"), "{e}");
    }

    /// A wall whose top edge is two edges (the wall a plane face of five sides, a vertex at
    /// x = 5 on its top): pushed 5 it grows along the floor's edge, 550, its bottom sewn from
    /// x = 0 to 15; pushed 12 it would overhang the floor's corner by 2: refused, though its
    /// face may come out with another number of edges than it had.
    #[test]
    fn a_wall_of_five_sides_grows_along_an_edge_and_no_further() {
        let w = patch_region(
            &Plane { origin: Vec3::new(0.0, 20.0, 0.0), ..Plane::XZ },
            &Region2 {
                outer: Loop2::polygon(&[
                    Vec2::new(0.0, 0.0),
                    Vec2::new(10.0, 0.0),
                    Vec2::new(10.0, -10.0),
                    Vec2::new(5.0, -10.0),
                    Vec2::new(0.0, -10.0),
                ]),
                holes: vec![],
            },
        )
        .unwrap();
        assert_eq!(edges(&w), 5);
        let s = sewn_up(&floor(&FLOOR), &w);
        let at = [Vec3::new(10.0, 20.0, 5.0)];
        let out = extend_surface(&s, &at, &natural(5.0)).unwrap();
        assert!(rel(area(&out), 550.0) < 1e-9, "{}", area(&out));
        assert!(edge_between(&out, Vec3::new(0.0, 20.0, 0.0), Vec3::new(15.0, 20.0, 0.0), 2));
        let e = extend_surface(&s, &at, &natural(12.0)).unwrap_err();
        assert!(e.to_string().contains("past the end"), "{e}");
    }

    /// A wall over the middle of the floor's back edge, x 5…15 of 0…20, both its sides pushed
    /// 3: two sides run along the one floor edge, each joined where it ended and split where it
    /// now ends: the wall 16 × 10, 400 + 160 = 560, as many edges as before (9), its bottom sewn
    /// from x = 2 to 18.
    #[test]
    fn a_wall_in_the_middle_of_an_edge_grows_both_ways_along_it() {
        let s = sewn_up(&floor(&FLOOR), &wall(5.0, 15.0));
        assert_eq!(edges(&s), 9);
        let out = extend_surface(&s, &[Vec3::new(5.0, 20.0, 5.0), Vec3::new(15.0, 20.0, 5.0)], &natural(3.0)).unwrap();
        assert!(rel(area(&out), 560.0) < 1e-9, "{}", area(&out));
        assert_eq!((out.face_count(), edges(&out)), (2, 9));
        assert!(edge_between(&out, Vec3::new(2.0, 20.0, 0.0), Vec3::new(18.0, 20.0, 0.0), 2));
    }

    /// A curved face grows along part of a flat face's edge: the parabolic B-spline sheet
    /// z = x²/20 (0 ≤ x, y ≤ 10) lying on the top edge of a wall in the plane x = 0 (y 0…20,
    /// z −10…0), its edge x = 0 on the wall's top over y 0…10, a right-angle crease. Its free
    /// edge y = 10 pushed 5: the spline swept on to y = 15, 15 · s(10), and the wall's 200: its
    /// edge x = 0 sewn to the wall's top from y = 0 to 15.
    #[test]
    fn a_curved_face_grows_along_part_of_a_flat_face_s_edge() {
        let w = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 20.0) }]], -10.0, 0.0).unwrap();
        let s = sewn_up(&parabola(), &w);
        let out = extend_surface(&s, &[Vec3::new(5.0, 10.0, 1.25)], &natural(5.0)).unwrap();
        let want = 15.0 * parabola_arc(10.0) + 200.0;
        assert!(rel(area(&out), want) < 1e-4, "{} vs {want}", area(&out)); // (measured on meshes)
        assert_eq!((out.face_count(), edges(&out)), (2, edges(&s)));
        assert!(edge_between(&out, Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 15.0, 0.0), 2));
    }

    /// Up to a whole body: a square sheet extended in x under a stair of two risers, x = 15 for
    /// y < 5 and x = 18 for y > 5, stops on each: 5 * 15 + 5 * 18 = 165. Up to a wall over half of
    /// the edge, the wall's plane x = 15, extended, stops the other half too (#31077): 10 * 15. A
    /// wall beside the extension is met nowhere, and refused; so are a tangent extension and a
    /// body through the sheet.
    #[test]
    fn extends_up_to_every_face_of_a_whole_body() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        let wall = |points: &[[f64; 2]]| {
            let v = |p: &[f64; 2]| Vec2::new(p[0], p[1]);
            let chain = points.windows(2).map(|w| Seg2::Line { a: v(&w[0]), b: v(&w[1]) }).collect::<Vec<_>>();
            crate::extrude_sheet(&Plane::XY, &[chain], -5.0, 5.0).unwrap()
        };
        let to = |body: &Body, mode| extend_surface(&s, &at, &with(mode, ExtendLimit::UpToBody(body), true));
        let stair = wall(&[[15.0, -1.0], [15.0, 5.0], [18.0, 5.0], [18.0, 11.0]]);
        let out = to(&stair, ExtendMode::Natural).unwrap();
        assert!(rel(area(&out), 165.0) < 1e-9, "{}", area(&out));
        let bb = measure(&out).unwrap().bbox;
        assert!(bb.min.x.abs() < 1e-9 && (bb.max.x - 18.0).abs() < 1e-9, "{bb:?}");
        // A wall far past 50 times the sheet's size is reached: 10 * 1000.
        let distant = wall(&[[1000.0, -1.0], [1000.0, 11.0]]);
        let out = to(&distant, ExtendMode::Natural).unwrap();
        assert!(rel(area(&out), 10_000.0) < 1e-9, "{}", area(&out));
        let half = wall(&[[15.0, -1.0], [15.0, 5.0]]);
        let out = to(&half, ExtendMode::Natural).unwrap();
        assert!(rel(area(&out), 150.0) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 15.0).abs() < 1e-9);
        let aside = wall(&[[15.0, 20.0], [15.0, 30.0]]);
        let e = to(&aside, ExtendMode::Natural).unwrap_err();
        assert!(e.to_string().contains("never meets"), "{e}");
        let through = wall(&[[5.0, -1.0], [5.0, 11.0]]);
        assert!(to(&through, ExtendMode::Natural).is_err());
        assert!(to(&stair, ExtendMode::Tangent).is_err());
    }

    /// The square 0…20 × 0…20 of #31077, its edge x = 20.
    fn square20() -> Body {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![],
        };
        patch_region(&Plane::XY, &r).unwrap()
    }

    /// Up to a whole body smaller than the extension (#31077): the box `Stop` x 30…34, y 5…11,
    /// z −2…2 stands in front of the middle of the square's edge x = 20. Its face x = 30, met
    /// first, has its plane extended across the whole edge: the sheet runs to x = 30, 20 × 30 =
    /// 600, one face, as up to that face alone. A cylinder lying along y (radius 2, axis at
    /// x = 32, z = 1, y 5…11) is met first on its side, which crosses z = 0 at x = 32 − √3: the
    /// side, extended along its axis, stops the whole edge there, 20 (32 − √3).
    #[test]
    fn extends_up_to_a_body_smaller_than_the_extension() {
        let s = square20();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        let stop = crate::box_solid(Vec3::new(30.0, 5.0, -2.0), Vec3::new(34.0, 11.0, 2.0)).unwrap();
        let out = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&stop), true)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        let bb = measure(&out).unwrap().bbox;
        assert!(bb.min.x.abs() < 1e-9 && (bb.max.x - 30.0).abs() < 1e-9 && bb.min.y.abs() < 1e-9 && (bb.max.y - 20.0).abs() < 1e-9, "{bb:?}");
        assert_eq!(out.face_count(), 1);
        let h = out.history().unwrap();
        assert!(h.faces.iter().all(|f| f.origins.contains(&FaceOrigin::Face { operand: 0, face: 0 })), "{h:?}");
        let face = crate::surfaces::nearest_face(&stop, Vec3::new(30.0, 8.0, 0.0)).unwrap();
        let tool = SplitTool::Face { body: &stop, face };
        let one = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        assert!(rel(area(&one), area(&out)) < 1e-9, "{} vs {}", area(&one), area(&out));
        // Its sides square to the edge: the same, the square's sides continued.
        let out = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&stop), false)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        // Law at 0°: the square and a 20 × 10 strip, 600 in two faces.
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(&stop))).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        assert_eq!(out.face_count(), 2);

        let rod = crate::cylinder(Vec3::new(32.0, 5.0, 1.0), Vec3::Y, 2.0, 6.0).unwrap();
        let out = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&rod), true)).unwrap();
        let x = 32.0 - 3f64.sqrt();
        assert!(rel(area(&out), 20.0 * x) < 1e-9, "{} vs {}", area(&out), 20.0 * x);
        assert!((measure(&out).unwrap().bbox.max.x - x).abs() < 1e-9, "{:?}", measure(&out).unwrap().bbox);
    }

    /// Up to a body smaller than the extension, off curved and spline bases and a trimmed sheet
    /// (#31077). The quarter cylinder strip (radius 10, heights 0…20) up its axis under a slab
    /// z 30…32 over x −1…5 only (the arc's part past 60°): the slab's underside z = 30, extended,
    /// stops the whole arc, 10 · π/2 · 30. The parabolic sheet z = x²/20 (0 ≤ x, y ≤ 10)
    /// continued past x = 10 into a box x 15…18, z 0…30 over y 4…6 only: its face x = 15, extended,
    /// stops it at x = 15, 10 · s(15) (s the parabola's arc length from x = 0). The square with
    /// its corner (0, 20) cut off 5 × 5 (a trimmed sheet, 400 − 12.5), its edge x = 20 by law at
    /// 0° up to the box of #31077: a 20 × 10 strip, 587.5.
    #[test]
    fn extends_off_curved_spline_and_trimmed_sheets_up_to_a_smaller_body() {
        let c = cylinder_strip(FRAC_PI_2);
        let top = [Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0)];
        let slab = crate::box_solid(Vec3::new(-1.0, 0.0, 30.0), Vec3::new(5.0, 12.0, 32.0)).unwrap();
        let out = extend_surface(&c, &top, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&slab), true)).unwrap();
        let want = 10.0 * FRAC_PI_2 * 30.0;
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        assert!((measure(&out).unwrap().bbox.max.z - 30.0).abs() < 1e-6);

        let p = parabola();
        let block = crate::box_solid(Vec3::new(15.0, 4.0, 0.0), Vec3::new(18.0, 6.0, 30.0)).unwrap();
        let out = extend_surface(&p, &[Vec3::new(10.0, 5.0, 5.0)], &with(ExtendMode::Natural, ExtendLimit::UpToBody(&block), true)).unwrap();
        let want = 10.0 * parabola_arc(15.0);
        assert!(rel(area(&out), want) < 1e-4, "{} vs {want}", area(&out)); // (measured on meshes)
        let bb = measure(&out).unwrap().bbox;
        assert!((bb.max.x - 15.0).abs() < 1e-6 && (bb.max.z - 11.25).abs() < 1e-6, "{bb:?}");

        let pts = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (5.0, 20.0), (0.0, 15.0)];
        let r = Region2 { outer: Loop2::polygon(&pts.map(|(x, y)| Vec2::new(x, y))), holes: vec![] };
        let cut = patch_region(&Plane::XY, &r).unwrap();
        let stop = crate::box_solid(Vec3::new(30.0, 5.0, -2.0), Vec3::new(34.0, 11.0, 2.0)).unwrap();
        let out = extend_surface(&cut, &[Vec3::new(20.0, 10.0, 0.0)], &law(0.0, ExtendLimit::UpToBody(&stop))).unwrap();
        assert!(rel(area(&out), 587.5) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 30.0).abs() < 1e-9);
    }

    /// Refused up to a body smaller than the extension (#31077), natural and law alike: a wall
    /// slanting from (30, 5) to (25, 11) in front of the edge, whose plane runs on into the square
    /// (it reaches y = 20 at x = 17.5): stopping there would cut the surface itself. A box beside
    /// the extension is met nowhere. A block x 28…34, y 6…14 with a half-round groove (axis along
    /// z through (28, 10), radius 3) facing the edge: the groove's cylinder, extended, would bite
    /// a half disc out of the sheet in front of the block, where there is no body. A stair
    /// narrower than the edge (x = 25 over y 2…5, x = 28 over y 5…8): the plane x = 25, extended,
    /// would stop the sheet 3 short of the face x = 28 where the sheet meets it. Tangent and
    /// curvature extensions up to a whole body are still not supported.
    #[test]
    fn up_to_a_smaller_body_refused() {
        let s = square20();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        let natural_to = |b: &Body| extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(b), true));
        let law_to = |b: &Body| extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(b)));
        let line = vec![Seg2::Line { a: Vec2::new(30.0, 5.0), b: Vec2::new(25.0, 11.0) }];
        let slant = crate::extrude_sheet(&Plane::XY, &[line], -2.0, 2.0).unwrap();
        for e in [natural_to(&slant).unwrap_err(), law_to(&slant).unwrap_err()] {
            assert!(e.to_string().contains("cuts the surface itself"), "{e}");
        }
        let aside = crate::box_solid(Vec3::new(30.0, 25.0, -2.0), Vec3::new(34.0, 31.0, 2.0)).unwrap();
        for e in [natural_to(&aside).unwrap_err(), law_to(&aside).unwrap_err()] {
            assert!(e.to_string().contains("never meets the body"), "{e}");
        }
        let block = crate::box_solid(Vec3::new(28.0, 6.0, -2.0), Vec3::new(34.0, 14.0, 2.0)).unwrap();
        let round = crate::cylinder(Vec3::new(28.0, 10.0, -5.0), Vec3::Z, 3.0, 10.0).unwrap();
        let groove = crate::boolean(&block, &round, crate::BoolOp::Cut).unwrap().unwrap();
        for e in [natural_to(&groove).unwrap_err(), law_to(&groove).unwrap_err()] {
            assert!(e.to_string().contains("don't stop it on those faces"), "{e}");
        }
        let chain = vec![
            Seg2::Line { a: Vec2::new(25.0, 2.0), b: Vec2::new(25.0, 5.0) },
            Seg2::Line { a: Vec2::new(25.0, 5.0), b: Vec2::new(28.0, 5.0) },
            Seg2::Line { a: Vec2::new(28.0, 5.0), b: Vec2::new(28.0, 8.0) },
        ];
        let stair = crate::extrude_sheet(&Plane::XY, &[chain], -2.0, 2.0).unwrap();
        for e in [natural_to(&stair).unwrap_err(), law_to(&stair).unwrap_err()] {
            assert!(e.to_string().contains("don't stop it on those faces"), "{e}");
        }
        let stop = crate::box_solid(Vec3::new(30.0, 5.0, -2.0), Vec3::new(34.0, 11.0, 2.0)).unwrap();
        for mode in [ExtendMode::Tangent, ExtendMode::Curvature] {
            let e = extend_surface(&s, &at, &with(mode, ExtendLimit::UpToBody(&stop), true)).unwrap_err();
            assert!(e.to_string().contains("not supported yet"), "{mode:?}: {e}");
        }
    }

    /// Up to a body smaller than the extension where the whole extension folds (CodeRabbit on
    /// #31359): the half cylinder (radius 10, x from 10 over y = 10 to -10) cut by the slanted
    /// plane z = 15 - 0.3 y, its top edge moved up. Unrolled, the top is z = 15 - 3 sin(s/10),
    /// whose radius of curvature at its low point is 33.3, so the extension the body's reach asks
    /// (fifty body sizes) folds or leaves the surface, and shorter ones are built. A lid x -3..3, y 0..12, z 20..22 is narrower than the arc: every
    /// shortened extension misses it in part, and its underside z = 20, extended, stops the whole
    /// top there, as up to that face alone: the half cylinder up to z = 20, 200 pi, ending on the
    /// lid.
    #[test]
    fn a_folding_extension_up_to_a_narrower_lid_stops_on_it() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::new(0.0, 0.3, 1.0)).unwrap());
        let cut = crate::trim(&sheet, &tool, Vec3::new(0.0, 10.0, 1.0)).unwrap();
        let at = [Vec3::new(0.0, 10.0, 12.0)];
        let lid = crate::box_solid(Vec3::new(-3.0, 0.0, 20.0), Vec3::new(3.0, 12.0, 22.0)).unwrap();
        let out = extend_surface(&cut, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&lid), true)).unwrap();
        let want = 200.0 * PI;
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        let bb = measure(&out).unwrap().bbox;
        assert!((bb.max.z - 20.0).abs() < 1e-6, "{bb:?}");
        let face = crate::surfaces::nearest_face(&lid, Vec3::new(0.0, 10.0, 20.0)).unwrap();
        let under = SplitTool::Face { body: &lid, face };
        let one = extend_surface(&cut, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&under), true)).unwrap();
        assert!(rel(area(&one), area(&out)) < 1e-6, "{} vs {}", area(&one), area(&out));
    }

    /// A face met first whose surface, extended, cuts the surface itself is left out while
    /// another stops the extension (#31077): a wall sheet of two faces, x = 30 over y 5…11 and a
    /// side slanting from (30, 5) to (34, 4), whose plane runs back into the square (y = 7.5 at
    /// x = 20). The face x = 30 alone stops the sheet: 20 × 30 = 600.
    #[test]
    fn a_face_whose_surface_cuts_the_sheet_is_left_out() {
        let s = square20();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        let chain =
            vec![Seg2::Line { a: Vec2::new(34.0, 4.0), b: Vec2::new(30.0, 5.0) }, Seg2::Line { a: Vec2::new(30.0, 5.0), b: Vec2::new(30.0, 11.0) }];
        let bent = crate::extrude_sheet(&Plane::XY, &[chain], -2.0, 2.0).unwrap();
        assert_eq!(bent.face_count(), 2);
        let out = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&bent), true)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 30.0).abs() < 1e-9);
        // Its faces don't grow: there are two of them.
        let e = extend_surface_growing_target(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&bent), true)).unwrap_err();
        assert!(e.to_string().contains("more than one face"), "{e}");
    }

    /// Growing the target (#31077): a wall sheet at x = 30 over y 5…11, z −2…2 (24), in front of
    /// the square's edge x = 20. The sheet stops on its plane, 600; the wall grows past its edges
    /// y = 5 (by 5) and y = 11 (by 9) so the sheet's far edge, x = 30 from y = 0 to 20, lies on
    /// it: 20 × 4 = 80, still one face, the face it was. A wall across the whole edge is met as it
    /// is and stays; the box of #31077, a solid, is refused; so is a limit other than a body.
    #[test]
    fn growing_the_target_to_meet_the_extension() {
        let s = square20();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        let wall = |y0: f64, y1: f64| {
            let line = vec![Seg2::Line { a: Vec2::new(30.0, y0), b: Vec2::new(30.0, y1) }];
            crate::extrude_sheet(&Plane::XY, &[line], -2.0, 2.0).unwrap()
        };
        let small = wall(5.0, 11.0);
        assert!(rel(area(&small), 24.0) < 1e-9);
        let opts = with(ExtendMode::Natural, ExtendLimit::UpToBody(&small), true);
        let (out, grown) = extend_surface_growing_target(&s, &at, &opts).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        let grown = grown.unwrap();
        assert!(rel(area(&grown), 80.0) < 1e-9, "{}", area(&grown));
        let bb = measure(&grown).unwrap().bbox;
        assert!(bb.min.y.abs() < 1e-9 && (bb.max.y - 20.0).abs() < 1e-9 && (bb.max.z - 2.0).abs() < 1e-9, "{bb:?}");
        assert_eq!(grown.face_count(), 1);
        let h = grown.history().unwrap();
        assert!(h.faces.iter().all(|f| f.origins.contains(&FaceOrigin::Face { operand: 0, face: 0 })), "{h:?}");
        // Law at 0°: the same strip, the same wall.
        let (out, grown) = extend_surface_growing_target(&s, &at, &law(0.0, ExtendLimit::UpToBody(&small))).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9 && grown.is_some_and(|g| rel(area(&g), 80.0) < 1e-9), "{}", area(&out));
        let across = wall(-5.0, 25.0);
        let (out, grown) = extend_surface_growing_target(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&across), true)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9 && grown.is_none(), "{}", area(&out));
        // A sheet in the plane x = 30 over the polygon `yz` (y, z).
        let upright = |yz: &[(f64, f64)]| {
            let plane = Plane { origin: Vec3::new(30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
            let r = Region2 { outer: Loop2::polygon(&yz.iter().map(|&(y, z)| Vec2::new(y, z)).collect::<Vec<_>>()), holes: vec![] };
            patch_region(&plane, &r).unwrap()
        };
        // A triangle (5, −2), (11, 0), (5, 2) whose apex is nearer the far end's corner (20, 0)
        // than its base: it grows until the whole far edge x = 30, y 0…20, z = 0 lies on it.
        let tri = upright(&[(5.0, -2.0), (11.0, 0.0), (5.0, 2.0)]);
        let (out, grown) = extend_surface_growing_target(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&tri), true)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        let grown = grown.unwrap();
        assert_eq!(grown.face_count(), 1);
        for y in (0..=20).map(f64::from) {
            assert!(grown.face_at(Vec3::new(30.0, y, 0.0), 1e-7).is_some(), "y = {y}: {:?}", measure(&grown).unwrap().bbox);
        }
        // A wall across the whole edge (y −5…25, z −2…2) but for a notch y 13…14 up to z = 1,
        // between the points along the far edge (y = 2.5 k): stopped on its plane, extended, the
        // far end crosses the notch, which growing can't close.
        let notched = upright(&[(-5.0, -2.0), (13.0, -2.0), (13.0, 1.0), (14.0, 1.0), (14.0, -2.0), (25.0, -2.0), (25.0, 2.0), (-5.0, 2.0)]);
        let to_notched = with(ExtendMode::Natural, ExtendLimit::UpToBody(&notched), true);
        assert!(rel(area(&extend_surface(&s, &at, &to_notched).unwrap()), 600.0) < 1e-9);
        let e = extend_surface_growing_target(&s, &at, &to_notched).unwrap_err();
        assert!(e.to_string().contains("gap or notch"), "{e}");
        let stop = crate::box_solid(Vec3::new(30.0, 5.0, -2.0), Vec3::new(34.0, 11.0, 2.0)).unwrap();
        let e = extend_surface_growing_target(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&stop), true)).unwrap_err();
        assert!(e.to_string().contains("solid body"), "{e}");
        assert!(extend_surface_growing_target(&s, &at, &natural(5.0)).is_err());
    }

    fn law(angle_deg: f64, limit: ExtendLimit) -> ExtendOptions {
        ExtendOptions { mode: ExtendMode::Law, limit, neighbours: true, angle: angle_deg.to_radians() }
    }

    /// Law at 0° off the square's edge x = 10, 5 long: the natural extension's 15 × 10 (area
    /// 150, box 0…15 × 0…10 in z = 0), as the square and a 10 × 5 strip sewn along the edge (two
    /// faces, 4 + 4 − 1 edges). The square is kept as it was; the strip is made from the edge.
    #[test]
    fn a_law_extension_at_zero_is_the_natural_one() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        let nat = extend_surface(&s, &at, &natural(5.0)).unwrap();
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::Distance(5.0))).unwrap();
        assert!(rel(area(&out), 150.0) < 1e-9, "{}", area(&out));
        assert!(rel(area(&out), area(&nat)) < 1e-9);
        let (bb, nb) = (measure(&out).unwrap().bbox, measure(&nat).unwrap().bbox);
        assert!(bb.min.dist(nb.min) < 1e-9 && bb.max.dist(nb.max) < 1e-9, "{bb:?} vs {nb:?}");
        assert!(bb.max.dist(Vec3::new(15.0, 10.0, 0.0)) < 1e-9, "{bb:?}");
        assert_eq!((out.face_count(), edges(&out)), (2, 7));
        let h = out.history().unwrap();
        let kept = h.faces.iter().filter(|f| f.change == Change::Kept && f.origins == [FaceOrigin::Face { operand: 0, face: 0 }]).count();
        let made =
            h.faces.iter().filter(|f| f.change == Change::Generated && matches!(f.origins.as_slice(), [FaceOrigin::Edge { operand: 0, .. }])).count();
        assert_eq!((kept, made), (1, 1), "{h:?}");
    }

    /// At 30° the strip leaves the edge tilted 30° toward the square's normal (+z): its far
    /// edge at x = 10 + 5 cos 30°, z = 5 sin 30° = 2.5, its area still 10 × 5 (100 + 50). At
    /// −30° it tilts the other way, down to z = −2.5.
    #[test]
    fn a_law_extension_on_a_plane_at_30_degrees() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        for (deg, z) in [(30.0, 2.5), (-30.0, -2.5)] {
            let out = extend_surface(&s, &at, &law(deg, ExtendLimit::Distance(5.0))).unwrap();
            assert!(rel(area(&out), 150.0) < 1e-9, "{deg}: {}", area(&out));
            let bb = measure(&out).unwrap().bbox;
            let x = 10.0 + 5.0 * 30f64.to_radians().det_cos();
            assert!((bb.max.x - x).abs() < 1e-9 && (bb.max.y - 10.0).abs() < 1e-9, "{deg}: {bb:?}");
            assert!((bb.max.z.max(0.0) + bb.min.z.min(0.0) - z).abs() < 1e-9 && (bb.max.z - bb.min.z - 2.5).abs() < 1e-9, "{deg}: {bb:?}");
            assert_eq!(out.face_count(), 2);
        }
    }

    /// The quarter cylinder strip (radius 10, heights 0…20, area 100π), its top arc extended 5:
    /// at 0° the cylinder continued, 10 · π/2 · 25 = 125π, up to z = 25, the strip a cylinder;
    /// at 30° (toward the outward normal) a quarter of the cone frustum from radius 10 to
    /// 10 + 5 sin 30° = 12.5 with slant 5, π/4 · (10 + 12.5) · 5 more, up to z = 20 + 5 cos 30°.
    /// A straight edge (the generator at angle 0) 5 out at 0°: a 20 × 5 plane, 100π + 100.
    #[test]
    fn a_law_extension_off_a_cylinder() {
        let c = cylinder_strip(FRAC_PI_2);
        let top = [Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0)];
        let up = extend_surface(&c, &top, &law(0.0, ExtendLimit::Distance(5.0))).unwrap();
        assert!(rel(area(&up), 125.0 * PI) < 1e-3, "{} vs {}", area(&up), 125.0 * PI); // (measured on meshes)
        assert!((measure(&up).unwrap().bbox.max.z - 25.0).abs() < 1e-6);
        assert!(
            matches!(crate::face_surface(&up, 1), Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-6)
                || matches!(crate::face_surface(&up, 0), Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-6)
        );
        assert_eq!(up.face_count(), 2);

        let cone = extend_surface(&c, &top, &law(30.0, ExtendLimit::Distance(5.0))).unwrap();
        let want = 100.0 * PI + FRAC_PI_4 * 22.5 * 5.0;
        assert!(rel(area(&cone), want) < 1e-3, "{} vs {want}", area(&cone)); // (measured on meshes)
        let bb = measure(&cone).unwrap().bbox;
        assert!((bb.max.z - (20.0 + 5.0 * 30f64.to_radians().det_cos())).abs() < 1e-6, "{bb:?}");
        assert!((bb.max.x - 12.5).abs() < 1e-6 && (bb.max.y - 12.5).abs() < 1e-6, "{bb:?}");
        let half = (0..2).find_map(|f| match crate::face_surface(&cone, f) {
            Some(crate::FaceSurface::Cone { half_angle, .. }) => Some(half_angle),
            _ => None,
        });
        assert!(half.is_some_and(|h| (h - 30f64.to_radians()).abs() < 1e-6), "{half:?}");

        let side = extend_surface(&c, &[Vec3::new(10.0, 0.0, 10.0)], &law(0.0, ExtendLimit::Distance(5.0))).unwrap();
        assert!(rel(area(&side), 100.0 * PI + 100.0) < 1e-3, "{}", area(&side)); // (measured on meshes)
        assert!((measure(&side).unwrap().bbox.min.y + 5.0).abs() < 1e-6, "{:?}", measure(&side).unwrap().bbox);
    }

    /// A flat sheet trimmed by a sketch arc and offset (a Surface Offset sheet): the square 0…10
    /// cut to the quarter disc of radius 8, offset 2 (z = ±2). The law extension builds from the
    /// arc: at 0° the quarter ring from radius 8 to 10 (the quarter disc of radius 10, 25π); at
    /// 30° a quarter of the cone frustum from radius 8 to 8 + 2 cos 30°, slant 2,
    /// π/4 · (16 + 2 cos 30°) · 2 more, rising 2 sin 30° = 1.
    #[test]
    fn a_law_extension_of_an_offset_sheets_arc() {
        let s = square();
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 8.0, start: 0.0, sweep: FRAC_PI_2 }];
        let cut = SplitTool::Curves { plane: Plane::XY, curves: vec![arc], along: None };
        let disc = crate::trim(&s, &cut, Vec3::new(1.0, 1.0, 0.0)).unwrap();
        assert!(rel(area(&disc), 16.0 * PI) < 1e-6, "{}", area(&disc));
        let off = crate::offset_surface(&disc, &[0], 2.0, 1e-3).unwrap();
        let bb = measure(&off).unwrap().bbox;
        assert!((bb.max.z.abs() - 2.0).abs() < 1e-9 && (bb.max.x - 8.0).abs() < 1e-6, "{bb:?}");
        let z = bb.max.z;
        let rim = [Vec3::new(8.0 * FRAC_PI_4.det_cos(), 8.0 * FRAC_PI_4.det_sin(), z)];
        let flat = extend_surface(&off, &rim, &law(0.0, ExtendLimit::Distance(2.0))).unwrap();
        assert!(rel(area(&flat), 25.0 * PI) < 1e-3, "{} vs {}", area(&flat), 25.0 * PI); // (measured on meshes)
        let bb = measure(&flat).unwrap().bbox;
        assert!((bb.max.x - 10.0).abs() < 1e-6 && (bb.max.y - 10.0).abs() < 1e-6 && (bb.max.z - bb.min.z).abs() < 1e-9, "{bb:?}");
        assert_eq!(flat.face_count(), 2);
        let tilted = extend_surface(&off, &rim, &law(30.0, ExtendLimit::Distance(2.0))).unwrap();
        let c30 = 30f64.to_radians().det_cos();
        let want = 16.0 * PI + FRAC_PI_4 * (16.0 + 2.0 * c30) * 2.0;
        assert!(rel(area(&tilted), want) < 1e-3, "{} vs {want}", area(&tilted)); // (measured on meshes)
        let bb = measure(&tilted).unwrap().bbox;
        assert!((bb.max.x - (8.0 + 2.0 * c30)).abs() < 1e-6 && (bb.max.z - bb.min.z - 1.0).abs() < 1e-6, "{bb:?}");
    }

    /// A trimmed edge of a curved Surface Offset sheet, the #17384 case: the quarter cylinder
    /// strip (radius 10) cut by the slanted plane z = 15 − y/2 and offset 2 outward. The offset is
    /// the cylinder of radius 12 under the edge C(φ) = (12 cos φ, 12 sin φ, 15 − 5 sin φ),
    /// 0 ≤ φ ≤ π/2, area ∫ 12 (15 − 5 sin φ) dφ = 90π − 60. The edge is no side of the surface's
    /// box: the other modes grow its trim across the cylinder (#30989). Unrolled (s = 12φ) the
    /// edge is z = 15 − 5 sin(s/12), s from 0 to 6π, and moved 3 it is its parallel curve 3
    /// above: at φ = 0 (slope −5/12, normal (5, 12)/13) it ends at s = 15/13 and is carried on
    /// along its tangent to the side s = 0, at z = 15 + 36/13 + 25/52 = 18.25; at φ = π/2 (slope
    /// 0) it meets the side itself, at z = 13. Area: 90π − 60 under the edge, plus the band
    /// 3L − (9/2) atan(5/12) (L the edge's length, the band turning atan(5/12) toward its far
    /// side), less what lies before the end normal at φ = 0 (15 · 15/13 + (6/5)(15/13)²), plus
    /// the carried end's trapezoid under it: 281.7702. The surface is left nowhere, so every mode
    /// gives it. The law extension at 0°, 3 long, is the ruled surface
    /// C(φ) + v D(φ), 0 ≤ v ≤ 3, D the unit direction tangent to the cylinder, square to the edge
    /// and away from the face; its area ∫∫ |C' × D + v D' × D| dv dφ is integrated here from those
    /// formulas (the far edge is the kernel's fair curve through the rulings' ends, so 1e-3).
    #[test]
    fn a_law_extension_of_a_trimmed_curved_edge() {
        let c = cylinder_strip(FRAC_PI_2);
        let cut = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::new(0.0, 0.5, 1.0)).unwrap());
        let trimmed = crate::trim(&c, &cut, Vec3::new(7.0, 7.0, 1.0)).unwrap();
        let off = crate::offset_surface(&trimmed, &[0], 2.0, 1e-3).unwrap();
        let base = 90.0 * PI - 60.0;
        assert!(rel(area(&off), base) < 1e-3, "{} vs {base}", area(&off)); // (measured on meshes)
        let on_edge = |phi: f64| Vec3::new(12.0 * phi.det_cos(), 12.0 * phi.det_sin(), 15.0 - 5.0 * phi.det_sin());
        let at = [on_edge(FRAC_PI_4)];
        let n = 4000;
        let length = (0..n)
            .map(|i| FRAC_PI_2 * (i as f64 + 0.5) / n as f64)
            .map(|phi| 12.0 * (1.0 + (5.0 / 12.0 * phi.det_cos()).det_powi(2)).sqrt())
            .sum::<f64>()
            * (FRAC_PI_2 / n as f64);
        let s0: f64 = 15.0 / 13.0;
        let corner: f64 = 15.0 + 36.0 / 13.0 + 5.0 / 12.0 * s0;
        assert!((corner - 18.25).abs() < 1e-12);
        let grown = base + 3.0 * length - 4.5 * (5.0f64 / 12.0).det_atan() - (15.0 * s0 + 1.2 * s0 * s0) + s0 * (corner + 15.0 + 36.0 / 13.0) / 2.0;
        for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
            let out = extend_surface(&off, &at, &with(mode, ExtendLimit::Distance(3.0), true)).unwrap();
            assert_eq!(out.face_count(), 1, "{mode:?}");
            assert!(rel(area(&out), grown) < 1e-3, "{mode:?}: {} vs {grown}", area(&out)); // (measured on meshes)
        }
        let out = extend_surface(&off, &at, &law(0.0, ExtendLimit::Distance(3.0))).unwrap();
        // The strip by its formulas.
        let dc = |phi: f64| Vec3::new(-12.0 * phi.det_sin(), 12.0 * phi.det_cos(), -5.0 * phi.det_cos());
        let dir = |phi: f64| {
            let n = Vec3::new(phi.det_cos(), phi.det_sin(), 0.0);
            let d = n.cross(dc(phi)).normalized().unwrap();
            if d.z < 0.0 { d * -1.0 } else { d }
        };
        let (m, k) = (4000, 60);
        let mut strip = 0.0;
        for i in 0..m {
            let phi = FRAC_PI_2 * (i as f64 + 0.5) / m as f64;
            let h = 1e-6;
            let (d, dd) = (dir(phi), (dir(phi + h) - dir(phi - h)) * (0.5 / h));
            for j in 0..k {
                let v = 3.0 * (j as f64 + 0.5) / k as f64;
                strip += (dc(phi).cross(d) + dd.cross(d) * v).len() * (FRAC_PI_2 / m as f64) * (3.0 / k as f64);
            }
        }
        let worst = (0..=64)
            .map(|i| FRAC_PI_2 * i as f64 / 64.0)
            .map(|phi| out.nearest_edge(on_edge(phi) + dir(phi) * 3.0, 1e-4).unwrap().unwrap().1)
            .fold(0.0, f64::max);
        // The far edge follows the rulings' ends (to the law tolerance, 1e-5 of size + length).
        assert!(worst < 1e-5 * (off.size() + 3.0) + 1e-4, "{worst}");
        assert!(rel(area(&out), base + strip) < 1e-3, "{} vs {} (strip {strip})", area(&out), base + strip); // (measured on meshes)
        // The strip's corner over φ = 0: the edge's end (12, 0, 15) plus 3 D(0) = 3 (0, 5, 12) / 13.
        let top = measure(&out).unwrap().bbox.max.z;
        let want = (0..=1000).map(|i| FRAC_PI_2 * i as f64 / 1000.0).map(|phi| on_edge(phi).z + 3.0 * dir(phi).z).fold(f64::MIN, f64::max);
        assert!((want - (15.0 + 36.0 / 13.0)).abs() < 1e-9, "{want}");
        assert!((top - want).abs() < 1e-3, "{top} vs {want}");
        assert_eq!(out.face_count(), 2);
    }

    /// Up to a target: at 0° up to the plane x = 17, the strip cut there: 170, to x = 17; at 30°
    /// up to the plane z = 2, the strip 2 / sin 30° = 4 long: 100 + 40; up to the face x = 13
    /// of a box standing across the edge: 130. The square itself is never cut, even where the
    /// target crosses it.
    #[test]
    fn a_law_extension_up_to_a_face() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        let plane = |o: Vec3, n: Vec3| SplitTool::Plane(Plane::from_normal(o, n).unwrap());
        let x17 = plane(Vec3::new(17.0, 0.0, 0.0), Vec3::X);
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&x17))).unwrap();
        assert!(rel(area(&out), 170.0) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 17.0).abs() < 1e-9);
        let z2 = plane(Vec3::new(0.0, 0.0, 2.0), Vec3::Z);
        let out = extend_surface(&s, &at, &law(30.0, ExtendLimit::UpTo(&z2))).unwrap();
        assert!(rel(area(&out), 140.0) < 1e-9, "{}", area(&out));
        let bb = measure(&out).unwrap().bbox;
        assert!((bb.max.z - 2.0).abs() < 1e-9 && (bb.max.x - (10.0 + 4.0 * 30f64.to_radians().det_cos())).abs() < 1e-9, "{bb:?}");
        let wall = crate::box_solid(Vec3::new(13.0, -5.0, -5.0), Vec3::new(20.0, 15.0, 5.0)).unwrap();
        let face = crate::surfaces::nearest_face(&wall, Vec3::new(13.0, 5.0, 0.0)).unwrap();
        let tool = SplitTool::Face { body: &wall, face };
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&tool))).unwrap();
        assert!(rel(area(&out), 130.0) < 1e-9, "{}", area(&out));
        // The plane x − 3z = 5 crosses the square (along x = 5) and the strip at 30° (where
        // 10 + t cos 30° − 3 t sin 30° = 5, t = 5 / (1.5 − cos 30°)): only the strip is cut, the
        // square stays whole: 100 + 10 t.
        let slant = plane(Vec3::new(5.0, 0.0, 0.0), Vec3::new(1.0, 0.0, -3.0));
        let out = extend_surface(&s, &at, &law(30.0, ExtendLimit::UpTo(&slant))).unwrap();
        let t = 5.0 / (1.5 - 30f64.to_radians().det_cos());
        assert!(rel(area(&out), 100.0 + 10.0 * t) < 1e-9, "{} vs {}", area(&out), 100.0 + 10.0 * t);
        assert!(measure(&out).unwrap().bbox.min.x.abs() < 1e-9);
    }

    /// Up to sketch curves (a sketch line at x = 17 on the square's plane, cutting along the
    /// sketch's normal): the strip is cut along them as a natural extension is, the square left
    /// whole. At 0° the strip runs in the plane to x = 17, 100 + 10 × 7 = 170; at 30° it rises
    /// toward +z and meets the curves' sweep (the plane x = 17) 7 / cos 30° out along it,
    /// 100 + 10 × 7 / cos 30°. The plane x = 17 (170) and the box face x = 13 (130) still extend.
    #[test]
    fn a_law_extension_up_to_sketch_curves() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        let line = vec![Seg2::Line { a: Vec2::new(17.0, -5.0), b: Vec2::new(17.0, 15.0) }];
        let curves = SplitTool::Curves { plane: Plane::XY, curves: vec![line], along: None };
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&curves))).unwrap();
        assert!(rel(area(&out), 170.0) < 1e-9, "{}", area(&out));
        let out = extend_surface(&s, &at, &law(30.0, ExtendLimit::UpTo(&curves))).unwrap();
        let want = 100.0 + 10.0 * 7.0 / 30f64.to_radians().det_cos();
        assert!(rel(area(&out), want) < 1e-9, "{} vs {want}", area(&out));
        assert!(out.face_count() == 2 && measure(&out).unwrap().bbox.min.x.abs() < 1e-9, "{:?}", measure(&out));
        let x17 = SplitTool::Plane(Plane::from_normal(Vec3::new(17.0, 0.0, 0.0), Vec3::X).unwrap());
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&x17))).unwrap();
        assert!(rel(area(&out), 170.0) < 1e-9, "{}", area(&out));
        let wall = crate::box_solid(Vec3::new(13.0, -5.0, -5.0), Vec3::new(20.0, 15.0, 5.0)).unwrap();
        let face = crate::surfaces::nearest_face(&wall, Vec3::new(13.0, 5.0, 0.0)).unwrap();
        let tool = SplitTool::Face { body: &wall, face };
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&tool))).unwrap();
        assert!(rel(area(&out), 130.0) < 1e-9, "{}", area(&out));
    }

    /// A law extension up to a body that the stop refused a strip for says why, not that the
    /// strip folds: the search that lengthens a strip again takes any failure as a fold.
    #[test]
    fn a_law_extension_up_to_a_body_tells_the_stops_refusal() {
        let past = || KernelError::Invalid("the extension runs on past the side of the body".into());
        for reach in [Reach::<()>::Folded, Reach::Missed] {
            assert_eq!(reached_body(reach, Some(past())).unwrap_err().to_string(), past().to_string());
        }
        assert!(reached_body(Reach::<()>::Folded, None).unwrap_err().to_string().contains("fold"));
        assert!(reached_body(Reach::<()>::Missed, None).unwrap_err().to_string().contains("never meets"));
        assert_eq!(reached_body(Reach::Cut(7), Some(past())).unwrap(), 7);
        // A probe the stop failed on internally, then a shorter strip that reached the body:
        // the failure is told, not hidden behind the cut.
        let internal = KernelError::Internal("a piece that comes from no face of the extension".into());
        assert_eq!(reached_body(Reach::Cut(7), Some(internal.clone())), Err(internal.clone()));
        // An internal failure after an ordinary refusal is kept over it; the first of each kind
        // is kept over a later one of the same kind.
        let other = KernelError::Internal("a point inside that is on no piece".into());
        assert_eq!(kept_refusal(Some(past()), &internal), Some(internal.clone()));
        assert_eq!(kept_refusal(Some(internal.clone()), &past()), Some(internal.clone()));
        assert_eq!(kept_refusal(Some(internal.clone()), &other), Some(internal.clone()));
        assert_eq!(kept_refusal(None, &past()), Some(past()));
        let first = KernelError::Invalid("the body already meets the surface".into());
        assert_eq!(kept_refusal(Some(first.clone()), &past()), Some(first));
        // Building a strip: an internal failure is noted (over a refusal of the stop), one that
        // can't be built near its fold is not; every refusal of the stop is.
        let near_fold = KernelError::Invalid("the strip's far edge shrinks to a point".into());
        let mut refused = None;
        assert_eq!(noted(&mut refused, near_fold.clone(), false), near_fold);
        assert_eq!(refused, None);
        noted(&mut refused, past(), true);
        assert_eq!(refused, Some(past()));
        noted(&mut refused, internal.clone(), false);
        assert_eq!(refused, Some(internal.clone()));
        assert_eq!(reached_body(Reach::Cut(7), refused), Err(internal));
    }

    /// Up to a whole body (a box from x = 13 to 20 covering the edge's whole length, z −5 to 5):
    /// the strip stops where it first runs into the box's faces as they are. At 0° that is the
    /// face x = 13, 100 + 10 × 3 = 130; at 30° the strip rises 3 tan 30° = 1.73 by then, still on
    /// that face (it reaches z = 5 only past it), 100 + 10 × 3 / cos 30°. The square stays whole.
    /// A box over only half the edge (y −5 to 5) leaves part of the strip that never meets it: the
    /// plane of the face it meets first, x = 13, extended, stops the rest (#31077), 130 again. A
    /// box beside the strip is refused. A natural extension whose sides run square to the
    /// edge (`neighbours: false`) stops at the same face, 130: its sides, from the square's
    /// corners, are no far end.
    #[test]
    fn a_law_extension_up_to_a_whole_body() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        let wall = crate::box_solid(Vec3::new(13.0, -5.0, -5.0), Vec3::new(20.0, 15.0, 5.0)).unwrap();
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(&wall))).unwrap();
        assert!(rel(area(&out), 130.0) < 1e-9, "{}", area(&out));
        let out = extend_surface(&s, &at, &law(30.0, ExtendLimit::UpToBody(&wall))).unwrap();
        let want = 100.0 + 10.0 * 3.0 / 30f64.to_radians().det_cos();
        assert!(rel(area(&out), want) < 1e-9, "{} vs {want}", area(&out));
        assert!(out.face_count() == 2 && measure(&out).unwrap().bbox.min.x.abs() < 1e-9, "{:?}", measure(&out));
        let half = crate::box_solid(Vec3::new(13.0, -5.0, -5.0), Vec3::new(20.0, 5.0, 5.0)).unwrap();
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(&half))).unwrap();
        assert!(rel(area(&out), 130.0) < 1e-9, "{}", area(&out));
        assert_eq!(out.face_count(), 2);
        let aside = crate::box_solid(Vec3::new(13.0, 15.0, -5.0), Vec3::new(20.0, 25.0, 5.0)).unwrap();
        let e = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(&aside))).unwrap_err();
        assert!(e.to_string().contains("never meets the body"), "{e}");
        let square_sides = with(ExtendMode::Natural, ExtendLimit::UpToBody(&wall), false);
        let out = extend_surface(&s, &at, &square_sides).unwrap();
        assert!(rel(area(&out), 130.0) < 1e-9, "{}", area(&out));
        // The tangent and curvature modes still refuse a whole body.
        let tangent = with(ExtendMode::Tangent, ExtendLimit::UpToBody(&wall), true);
        assert!(extend_surface(&s, &at, &tangent).unwrap_err().to_string().contains("not supported yet"));
        // Back to the bounds stays a natural extension's alone.
        let e = extend_surface(&s, &at, &law(0.0, ExtendLimit::Bounds)).unwrap_err();
        assert!(e.to_string().contains("only a natural extension goes back to the surface's bounds"), "{e}");
    }

    /// Up to a target the long strip would fold before or reach only far out: the cylinder strip's
    /// top arc leaning 60° in folds 10 / sin 60° = 11.547 out (its rulings meet on the axis); up
    /// to the plane z = 22 its rulings are 2 / cos 60° = 4 long, a quarter of the cone frustum from
    /// radius 10 to 10 − 4 sin 60° = 10 − 2√3 with slant 4, π/4 · (20 − 2√3) · 4 more: π (120 − 2√3).
    /// Up to z = 26 (rulings 12 long, past the fold) it is refused as a fold; so is a whole body
    /// there. The square at 0° up to
    /// the plane x = 500 (far out, but short of the long strip's end): 10 × 500 = 5000.
    #[test]
    fn a_law_extension_up_to_a_target_short_of_a_fold_or_far_out() {
        let c = cylinder_strip(FRAC_PI_2);
        let top = [Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0)];
        let plane = |o: Vec3, n: Vec3| SplitTool::Plane(Plane::from_normal(o, n).unwrap());
        let z22 = plane(Vec3::new(0.0, 0.0, 22.0), Vec3::Z);
        let out = extend_surface(&c, &top, &law(-60.0, ExtendLimit::UpTo(&z22))).unwrap();
        let want = PI * (120.0 - 2.0 * 3f64.sqrt());
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        assert!((measure(&out).unwrap().bbox.max.z - 22.0).abs() < 1e-6, "{:?}", measure(&out).unwrap().bbox);
        let z26 = plane(Vec3::new(0.0, 0.0, 26.0), Vec3::Z);
        let e = extend_surface(&c, &top, &law(-60.0, ExtendLimit::UpTo(&z26))).unwrap_err();
        assert!(e.to_string().contains("fold"), "{e}");
        // Up to a whole slab z 22…22.2 over the whole frustum (x, y −1…12): its underside stops
        // it, the same. Over x −1…3 only (part of the arc, #31077) the long strip folds and each
        // shorter one misses the slab in part: the underside's plane, extended, stops the rest at
        // a strip that was built short of the fold, the same again. A slab z 26…26.2 over
        // x −1…3 lies past the fold: refused as one.
        let slab = |x1: f64, z: f64| crate::box_solid(Vec3::new(-1.0, -1.0, z), Vec3::new(x1, 12.0, z + 0.2)).unwrap();
        for (x1, what) in [(12.0, "whole"), (3.0, "part")] {
            let out = extend_surface(&c, &top, &law(-60.0, ExtendLimit::UpToBody(&slab(x1, 22.0)))).unwrap();
            assert!(rel(area(&out), want) < 1e-3, "{what}: {} vs {want}", area(&out)); // (measured on meshes)
            assert!((measure(&out).unwrap().bbox.max.z - 22.0).abs() < 1e-6, "{what}: {:?}", measure(&out).unwrap().bbox);
        }
        let e = extend_surface(&c, &top, &law(-60.0, ExtendLimit::UpToBody(&slab(3.0, 26.0)))).unwrap_err();
        assert!(e.to_string().contains("fold"), "{e}");
        let s = square();
        let x500 = plane(Vec3::new(500.0, 0.0, 0.0), Vec3::X);
        let out = extend_surface(&s, &[Vec3::new(10.0, 5.0, 0.0)], &law(0.0, ExtendLimit::UpTo(&x500))).unwrap();
        assert!(rel(area(&out), 5000.0) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 500.0).abs() < 1e-9);
    }

    /// The square with the notch [2, 10] × (4, 6) cut out, its three notch edges extended at 30°
    /// into the notch: the strips' corners at (2, 4) and (2, 6) are mitred, and the strip on the
    /// short edge x = 2 (2 long) is cut away where its rulings reach 1 across, 1 / cos 30° = 1.155
    /// long (a strip 1.5 long is refused). Up to the plane z = 0.5 the rulings are 0.5 / sin 30°
    /// = 1 long, short of that, so the long strip (whose corners cut the short strip away) is
    /// shortened as a folding one is and the target is reached: each strip loses
    /// c = 1² cos 30° / 2 per mitred corner, 84 + 1 · (8 + 2 + 8) − 4c = 102 − 2 cos 30°. Up to
    /// z = 0.7 (rulings 1.4 long, past the corners meeting) it is refused as a fold.
    #[test]
    fn a_law_extension_up_to_a_target_short_of_its_corners_meeting() {
        let pts = [(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (2.0, 4.0), (2.0, 6.0), (10.0, 6.0), (10.0, 10.0), (0.0, 10.0)];
        let r = Region2 { outer: Loop2::polygon(&pts.map(|(x, y)| Vec2::new(x, y))), holes: vec![] };
        let notched = patch_region(&Plane::XY, &r).unwrap();
        let at = [Vec3::new(6.0, 4.0, 0.0), Vec3::new(2.0, 5.0, 0.0), Vec3::new(6.0, 6.0, 0.0)];
        let e = extend_surface(&notched, &at, &law(30.0, ExtendLimit::Distance(1.5))).unwrap_err();
        assert!(e.to_string().contains("cut a strip away"), "{e}");
        let plane = |z: f64| SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, z), Vec3::Z).unwrap());
        let out = extend_surface(&notched, &at, &law(30.0, ExtendLimit::UpTo(&plane(0.5)))).unwrap();
        let want = 102.0 - 2.0 * 30f64.to_radians().det_cos();
        assert!(rel(area(&out), want) < 1e-9, "{} vs {want}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.z - 0.5).abs() < 1e-9);
        let e = extend_surface(&notched, &at, &law(30.0, ExtendLimit::UpTo(&plane(0.7)))).unwrap_err();
        assert!(e.to_string().contains("fold"), "{e}");
    }

    /// Refused: an angle at or past ±90° or not finite; a strip folding over itself (the cylinder
    /// strip's top arc leaning 60° in, 15 long: 13 mm in at a radius of 10); a target the strip
    /// never reaches (behind the edge, or parallel to the strip); up to a whole body or back to the
    /// bounds; edges between two faces and hole edges, as the other modes.
    #[test]
    fn law_extensions_refused() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        for deg in [90.0, -90.0, 120.0, f64::NAN, f64::INFINITY] {
            assert!(extend_surface(&s, &at, &law(deg, ExtendLimit::Distance(5.0))).is_err(), "{deg}");
        }
        assert!(extend_surface(&s, &at, &law(89.0, ExtendLimit::Distance(5.0))).is_ok());
        let c = cylinder_strip(FRAC_PI_2);
        let top = [Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0)];
        let e = extend_surface(&c, &top, &law(-60.0, ExtendLimit::Distance(15.0))).unwrap_err();
        assert!(e.to_string().contains("fold"), "{e}");
        assert!(extend_surface(&c, &top, &law(-60.0, ExtendLimit::Distance(5.0))).is_ok());
        let behind = SplitTool::Plane(Plane::from_normal(Vec3::new(-5.0, 0.0, 0.0), Vec3::X).unwrap());
        let e = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&behind))).unwrap_err();
        assert!(e.to_string().contains("never reaches"), "{e}");
        let level = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 3.0), Vec3::Z).unwrap());
        let e = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&level))).unwrap_err();
        assert!(e.to_string().contains("never reaches"), "{e}");
        // Up to a whole body a law extension is taken now (the box from x = 20, past the edge's
        // whole length: 100 + 10 × 10); back to the bounds it is still refused.
        let b = crate::box_solid(Vec3::new(20.0, -5.0, -5.0), Vec3::new(30.0, 15.0, 5.0)).unwrap();
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(&b))).unwrap();
        assert!(rel(area(&out), 200.0) < 1e-9, "{}", area(&out));
        assert!(extend_surface(&s, &at, &law(0.0, ExtendLimit::Bounds)).is_err());
        let solid = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        assert!(extend_surface(&solid, &[Vec3::new(10.0, 5.0, 10.0)], &law(0.0, ExtendLimit::Distance(1.0))).is_err());
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![Loop2::circle(Vec2::new(10.0, 10.0), 3.0).reversed()],
        };
        let holed = patch_region(&Plane::XY, &r).unwrap();
        let e = extend_surface(&holed, &[Vec3::new(13.0, 10.0, 0.0)], &law(0.0, ExtendLimit::Distance(1.0))).unwrap_err();
        assert!(e.to_string().contains("hole"), "{e}");
    }

    /// Hostile and unsupported requests are refused, never panic.
    #[test]
    fn hostile_requests_are_refused() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        for d in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e9] {
            assert!(extend_surface(&s, &at, &natural(d)).is_err(), "{d}");
        }
        assert!(extend_surface(&s, &[], &natural(1.0)).is_err());
        assert!(extend_surface(&s, &[Vec3::new(f64::NAN, 0.0, 0.0)], &natural(1.0)).is_err());
        assert!(extend_surface(&s, &vec![Vec3::ZERO; MAX_PICKS + 1], &natural(1.0)).is_err());
        assert!(extend_surface(&s, &[Vec3::new(50.0, 50.0, 0.0)], &natural(1.0)).is_err());
        assert!(extend_surface(&s, &at, &with(ExtendMode::Tangent, ExtendLimit::Bounds, true)).is_err());
        // A solid's edges lie between two faces.
        let b = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        assert!(extend_surface(&b, &[Vec3::new(10.0, 5.0, 10.0)], &natural(1.0)).is_err());
        // A hole's edge.
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![Loop2::circle(Vec2::new(10.0, 10.0), 3.0).reversed()],
        };
        let holed = patch_region(&Plane::XY, &r).unwrap();
        let e = extend_surface(&holed, &[Vec3::new(13.0, 10.0, 0.0)], &with(ExtendMode::Tangent, ExtendLimit::Distance(1.0), true)).unwrap_err();
        assert!(e.to_string().contains("hole"), "{e}");
        // A target the extension never reaches (behind the edge).
        let behind = SplitTool::Plane(Plane::from_normal(Vec3::new(-5.0, 0.0, 0.0), Vec3::X).unwrap());
        assert!(extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&behind), true)).is_err());
    }
}
