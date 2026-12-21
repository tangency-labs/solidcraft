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

use cad_geom::plane_geom::PlaneGeom;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_record::{Plane, Vec3};
use solidcraft_geom::Vec3Geom;

use crate::body::Body;
use crate::history::{BodyHistory, EdgeOrigin, FaceOrigin, History};
use crate::{KernelError, Result, SplitTool, record};

/// The most cuts one body takes: two ends of each seam, a handful of seams.
const MOST_CUTS: usize = 64;

/// A sewn body ([`seam_ends_set_apart`]) with each face that runs on past an end of a seam split
/// square to the seam there: the pieces along the seams (`kept`, to blend) and the pieces set
/// aside. Both have histories over `[sewn]`.
#[derive(Clone, Debug)]
pub struct SeamEndsSetApart {
    /// The sewn body less the pieces set aside: every seam ends on open edges.
    pub kept: Body,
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

/// The unit direction in which record edge `e` leaves its vertex `v`; `None` where the edge has
/// no curve to read or no length there.
fn leaving(r: &solidcore_record::brep::Brep, e: usize, v: u32) -> Option<Vec3> {
    let edge = r.edges.get(e)?;
    let c = ExactCurve::read(edge.parameters()).ok()?;
    let [t0, t1] = edge.interval;
    let (t, sign) = if edge.vertices[0] == v { (t0, 1.0) } else { (t1, -1.0) };
    let d = c.derivative(t)?;
    let d = Vec3::new(d[0], d[1], d[2]) * sign;
    let n = d.len();
    (n.is_finite() && n > 0.0).then(|| d * (1.0 / n))
}

/// The faces on each side of record edge `e` (two for an edge between faces).
fn faces_of(r: &solidcore_record::brep::Brep, e: usize) -> Vec<usize> {
    r.edges.get(e).map(|edge| edge.uses.iter().map(|u| u.face as usize).collect()).unwrap_or_default()
}

/// Every place in `body` (whose seam edges, by its own numbering, are `seams`) where a face beside
/// a seam runs on past the seam's end: the face, the end's point and the unit direction the seam
/// leaves it in. A seam's end is a vertex only one seam edge has; the face runs on past it where
/// its other edge at that vertex is free (no face across it) and leaves the vertex back past the
/// plane square to the seam, as a floor's cut edge running on beyond the wall standing on it does.
fn running_on(body: &Body, seams: &BTreeSet<usize>) -> Vec<(usize, Vec3, Vec3)> {
    let r = body.record();
    let mut found = Vec::new();
    for &e in seams {
        let Some(edge) = r.edges.get(e) else { continue };
        for v in edge.vertices {
            let at_v = seams.iter().filter(|&&s| r.edges.get(s).is_some_and(|x| x.vertices.contains(&v))).count();
            if at_v != 1 || edge.vertices[0] == edge.vertices[1] {
                continue;
            }
            let (Some(along), Some(p)) = (leaving(r, e, v), r.vertices.get(v as usize)) else { continue };
            for f in faces_of(r, e) {
                // The face's other edge at the vertex, free and leaving it back along the seam.
                let runs_on = r.edges.iter().enumerate().any(|(g, x)| {
                    g != e
                        && x.vertices.contains(&v)
                        && matches!(x.uses.as_slice(), [u] if u.face as usize == f)
                        && leaving(r, g, v).is_some_and(|d| d.dot(along) < -1e-6)
                });
                if runs_on {
                    found.push((f, Vec3::new(p.point[0], p.point[1], p.point[2]), along));
                }
            }
        }
    }
    found
}

/// The first place [`running_on`] finds: the face, and the plane through the seam's end square
/// to the seam there.
fn next_cut(body: &Body, seams: &BTreeSet<usize>) -> Option<(usize, Plane)> {
    running_on(body, seams).into_iter().find_map(|(f, p, along)| Some((f, Plane::from_normal(p, along)?)))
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
/// past a seam's end. Each split is by the plane through the end square to the seam there.
///
/// # Errors
/// The seams' reading ([`crate::sewn_seams`]), a split that fails, or a step that leaves no
/// history.
pub fn seam_ends_set_apart(sewn: &Body) -> Result<Option<SeamEndsSetApart>> {
    sewn.require_brep("setting a seam's ends apart")?;
    let seams = seam_edges(sewn)?;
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
    let r = body.record();
    let on_seam: BTreeSet<usize> = here.iter().flat_map(|&e| faces_of(r, e)).collect();
    let aside: Vec<usize> =
        (0..body.face_count()).filter(|&f| !on_seam.contains(&f) && face_from(&h, f).is_some_and(|o| split.contains(&o))).collect();
    if aside.is_empty() {
        return Ok(None);
    }
    let counts = record::counts(&[sewn]);
    let kept = crate::surfaces::faces_taken_away(&body, &aside)?;
    let kept_h = over(&kept, &h)?;
    let picked: Vec<(usize, bool)> = aside.iter().map(|&f| (f, false)).collect();
    let set = crate::surfaces::taken(&body, r, &picked)?;
    let set_h = over(&set, &h)?;
    Ok(Some(SeamEndsSetApart { kept: kept.with_history_counts(kept_h, &counts)?, aside: set.with_history_counts(set_h, &counts)?, split, counts }))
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
    let kept_h = apart.kept.history().ok_or_else(|| failed("the kept pieces have no history"))?;
    let aside_h = apart.aside.history().ok_or_else(|| failed("the pieces set aside have no history"))?;
    let blended_h = over(blended, kept_h)?;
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
