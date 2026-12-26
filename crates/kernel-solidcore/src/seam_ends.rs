//! A seam of two sewn surfaces that ends partway along an edge of one of them: a wall standing on
//! a floor larger than it, where the floor's cut edge runs on past the wall's foot (#32433). The
//! blend of such a seam has no edge to end on where the floor runs on (its rail on the floor
//! never meets the floor's own edge there, which runs on along the seam), so the fillet
//! executive refuses it. [`seam_ends_set_apart`] splits each such face square to the seam at
//! that end and sets aside the pieces that hold no seam, so the seam ends as it does on a floor
//! that ends where the wall does, where the blend ends on the open edges. The caller blends
//! what is kept, and [`seam_ends_rejoined`] sews the pieces back to the result and joins each
//! face split here into one again.

use std::collections::BTreeSet;

use solidcore_ops::seam_ends::faces_running_on;
use solidcore_record::Plane;

use crate::body::Body;
use crate::history::{BodyHistory, EdgeOrigin, FaceOrigin, History};
use crate::{KernelError, Result, SplitTool, record};

/// The most cuts one body takes: two ends of each seam, a handful of seams.
const MOST_CUTS: usize = 64;

/// A sewn body ([`seam_ends_set_apart`]) with each face that runs on past an end of a seam split
/// square to the seam there: the pieces along the seams (`kept`, to blend) and the pieces set
/// aside, whose history is over `[sewn]`.
#[derive(Clone, Debug)]
pub struct SeamEndsSetApart {
    /// The sewn body less the pieces set aside: every seam ends on open edges. Its history is over
    /// the sewn body twice, once for each surface in it: a face's operand is the one the stitch
    /// had its surface as.
    pub kept: Body,
    /// The history of what is kept over the sewn body.
    kept_from: History,
    /// The pieces set aside, one surface body.
    aside: Body,
    /// The faces of the sewn body that were split.
    split: BTreeSet<usize>,
    /// The face and edge counts of the sewn body, which the histories are over.
    counts: Vec<(usize, usize)>,
}

fn failed(what: impl Into<String>) -> KernelError {
    KernelError::Failed(what.into())
}

/// The sewn body's seams' edges, as a set ([`crate::sewn_seams`]).
fn seam_edges(sewn: &Body) -> Result<BTreeSet<usize>> {
    Ok(crate::sewn_seams(sewn)?.into_iter().flatten().collect())
}

/// The faces on each side of record edge `e` (two for an edge between faces).
fn faces_of(r: &solidcore_record::brep::Brep, e: usize) -> Vec<usize> {
    r.edges.get(e).map(|edge| edge.uses.iter().map(|u| u.face as usize).collect()).unwrap_or_default()
}

/// The first face beside a seam (`seams`, the body's own edge numbers) that runs on past the
/// seam's end, and the plane through that end square to the seam ([`faces_running_on`]).
fn next_cut(body: &Body, seams: &BTreeSet<usize>) -> Option<(usize, Plane)> {
    faces_running_on(body.record(), seams).into_iter().next().map(|cut| (cut.face, cut.square))
}

/// The edges of a body whose history (`h`, over the sewn body) says they come from an edge of
/// `seams` (edges of the sewn body).
fn edges_from(h: &History, seams: &BTreeSet<usize>) -> BTreeSet<usize> {
    h.edges
        .iter()
        .enumerate()
        .filter(|(_, e)| e.origins.iter().any(|o| matches!(o, EdgeOrigin::Edge { operand: 0, edge } if seams.contains(edge))))
        .map(|(k, _)| k)
        .collect()
}

/// The one face of the sewn body face `f` comes from, by history `h` (over the sewn body).
fn face_from(h: &History, f: usize) -> Option<usize> {
    match h.faces.get(f)?.origins.as_slice() {
        [FaceOrigin::Face { operand: 0, face }] => Some(*face),
        _ => None,
    }
}

/// `body`'s history (over its one operand) composed with `inner` (that operand's, over the sewn
/// body): `body`'s history over the sewn body.
fn over(body: &Body, inner: &History) -> Result<History> {
    let h = body.history().ok_or_else(|| failed("a step of setting a seam's ends apart left no history"))?;
    h.clone().substituted(0, inner).map_err(crate::history::history_failed)
}

/// `sewn` (two surface bodies sewn by [`crate::stitch`], whose history it carries) with each face
/// beside a seam that runs on past an end of the seam (a floor's cut edge running on beyond the
/// foot of a wall standing on it, or the wall's running on past the floor's end) split square to
/// the seam at that end, and the pieces that hold no seam set aside: what is kept has every seam
/// ending on open edges, as on a floor that ends where the wall does. `None` where no face runs on
/// past a seam's end, and where a cut would cross a seam. Each split is by the plane through the
/// end square to the seam there.
///
/// # Errors
/// The seams' reading ([`crate::sewn_seams`]), a split that fails, or a step that leaves no
/// history.
pub fn seam_ends_set_apart(sewn: &Body) -> Result<Option<SeamEndsSetApart>> {
    sewn.require_brep("setting a seam's ends apart")?;
    let Some(mut apart) = set_apart(sewn, seam_edges(sewn)?)? else { return Ok(None) };
    let mut by_surface = History { operands: 2, ..apart.kept_from.clone() };
    for origin in by_surface.faces.iter_mut().flat_map(|f| f.origins.iter_mut()) {
        if let FaceOrigin::Face { operand, face } = origin {
            *operand = crate::blend::sewn_from(sewn, *face).map_or(0, |(surface, _)| surface);
        }
    }
    apart.kept = apart.kept.with_history_counts(by_surface, &record::counts(&[sewn, sewn]))?;
    Ok(Some(apart))
}

/// Separate the projecting part of a stepped planar crease. The normal
/// sections on either side of the step are constant, so both cuts can
/// be capped in the plane square to the crease.
pub(crate) fn stepped_wall_parts(body: &Body) -> Result<Option<[Body; 2]>> {
    if body.face_count() != 2 || (0..2).any(|f| body.planar_face(f).is_none()) {
        return Ok(None);
    }
    let r = body.record();
    let seams: BTreeSet<_> =
        r.edges.iter().enumerate().filter_map(|(i, e)| matches!(e.uses.as_slice(), [a,b] if a.face != b.face).then_some(i)).collect();
    let Some(axis) = seams.first().and_then(|&e| body.edge_line(e)) else { return Ok(None) };
    if !r.edges.iter().enumerate().all(|(i, _)| {
        body.edge_line(i).is_some_and(|line| cad_geom::vector::square_or_parallel_to_any(line.direction.into(), &[axis.direction.into()], 1e-12))
    }) {
        return Ok(None);
    }
    let Some(apart) = set_apart(body, seams)? else { return Ok(None) };
    Ok(Some([apart.kept.with_history_counts(apart.kept_from, &apart.counts)?, apart.aside]))
}

fn set_apart(sewn: &Body, seams: BTreeSet<usize>) -> Result<Option<SeamEndsSetApart>> {
    if seams.is_empty() {
        return Ok(None);
    }
    let mut body = sewn.clone();
    let mut h = History::identity(sewn);
    let mut split = BTreeSet::new();
    for _ in 0..MOST_CUTS {
        if crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("setting a seam's ends apart"));
        }
        let here = edges_from(&h, &seams);
        let Some((f, plane)) = next_cut(&body, &here) else { break };
        let Some((cut, _)) = crate::splitface::split_if_crossed(&body, &[f], &SplitTool::Plane(plane))? else { break };
        let ch = over(&cut, &h)?;
        if let Some(from) = face_from(&h, f) {
            split.insert(from);
        }
        body = cut;
        h = ch;
    }
    if split.is_empty() {
        return Ok(None);
    }
    // The pieces of the split faces that hold no seam edge are set aside.
    let here = edges_from(&h, &seams);
    // A cut that crosses a seam again (the foot of an arc wall over a half turn) parts one of its
    // edges, and a blend picked by the edges' middles would round only some of the parts.
    if here.len() != seams.len() {
        return Ok(None);
    }
    let r = body.record();
    let on_seam: BTreeSet<usize> = here.iter().flat_map(|&e| faces_of(r, e)).collect();
    let aside: Vec<usize> =
        (0..body.face_count()).filter(|&f| !on_seam.contains(&f) && face_from(&h, f).is_some_and(|o| split.contains(&o))).collect();
    if aside.is_empty() {
        return Ok(None);
    }
    let counts = record::counts(&[sewn]);
    let kept = crate::surfaces::faces_taken_away(&body, &aside)?;
    let kept_from = over(&kept, &h)?;
    let picked: Vec<(usize, bool)> = aside.iter().map(|&f| (f, false)).collect();
    let set = crate::surfaces::taken(&body, r, &picked)?;
    let set_h = over(&set, &h)?;
    Ok(Some(SeamEndsSetApart { kept, kept_from, aside: set.with_history_counts(set_h, &counts)?, split, counts }))
}

/// `blended` (what [`seam_ends_set_apart`] kept, blended along its seams, with its history over
/// that) sewn to the pieces set aside, and each face split there joined into one again (the
/// floor's pieces either side of the round's end into one floor again): one surface body, its
/// history over the sewn body. Where the joining can't name the edges to keep, the split faces
/// stay apart.
///
/// # Errors
/// The stitch, a step that leaves no history, or a history that does not compose.
pub fn seam_ends_rejoined(apart: &SeamEndsSetApart, blended: &Body) -> Result<Body> {
    let aside_h = apart.aside.history().ok_or_else(|| failed("the pieces set aside have no history"))?;
    let blended_h = over(blended, &apart.kept_from)?;
    let joined = crate::stitch(&[blended, &apart.aside], 0.0)?;
    let joined_h = joined
        .history()
        .ok_or_else(|| failed("the stitch left no history"))?
        .clone()
        .over(&[&blended_h, aside_h])
        .map_err(crate::history::history_failed)?;
    let joined = joined.with_history_counts(joined_h.clone(), &apart.counts)?;
    // The edges between two pieces of one face this split.
    let r = joined.record();
    let eligible: Vec<usize> = r
        .edges
        .iter()
        .enumerate()
        .filter(|(_, e)| match e.uses.as_slice() {
            [a, b] if a.face != b.face => {
                let (fa, fb) = (face_from(&joined_h, a.face as usize), face_from(&joined_h, b.face as usize));
                fa.is_some() && fa == fb && fa.is_some_and(|f| apart.split.contains(&f))
            }
            _ => false,
        })
        .map(|(k, _)| k)
        .collect();
    if eligible.is_empty() {
        return Ok(joined);
    }
    let Some((merged, h)) = crate::body::planar_regularize::merge_edges(&joined, &eligible)? else { return Ok(joined) };
    let h = h.substituted(0, &joined_h).map_err(crate::history::history_failed)?;
    merged.with_history_counts(h, &apart.counts)
}
