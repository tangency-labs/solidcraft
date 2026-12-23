//! A seam of two sewn surfaces that ends partway along an edge of one of them: a wall standing on
//! a floor larger than it, where the floor's cut edge runs on past the wall's foot (#32433). The
//! blend of such a seam has no edge to end on where the floor runs on (its rail on the floor
//! never meets the floor's own edge there, which runs on along the seam), so the fillet
//! executive refuses it. [`seam_ends_set_apart`] splits each such face square to the seam at
//! that end and sets aside the pieces that hold no seam, so the seam ends as it does on a floor
//! that ends where the wall does, where the blend ends on the open edges. Where that split would
//! part another seam the same face carries (an arch standing on both its feet, one of them
//! ending short of the other), the face is split between the two seams first. The caller blends
//! what is kept, and [`seam_ends_rejoined`] sews the pieces back to the result and joins each
//! face split here into one again.

use std::collections::BTreeSet;

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::seam_ends::{RunsOn, faces_running_on, runs_on_across_a_join};
use solidcore_record::Plane;
use solidcraft_geom::prelude::*;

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

/// The faces on each side of record edge `e` (two for an edge between faces).
fn faces_of(r: &solidcore_record::brep::Brep, e: usize) -> Vec<usize> {
    r.edges.get(e).map(|edge| edge.uses.iter().map(|u| u.face as usize).collect()).unwrap_or_default()
}

/// The first face beside a seam (`seams`, the body's own edge numbers) that runs on past the
/// seam's end, with the plane through that end square to the seam ([`faces_running_on`]).
fn next_cut(body: &Body, seams: &BTreeSet<usize>) -> Option<RunsOn> {
    faces_running_on(body.record(), seams).into_iter().next()
}

/// The edges of `seams` joined to edge `e` through shared vertices, `e` among them: the one seam
/// it is of.
fn seam_of(r: &solidcore_record::brep::Brep, seams: &BTreeSet<usize>, e: usize) -> BTreeSet<usize> {
    let ends = |k: usize| r.edges.get(k).map(|x| x.vertices).unwrap_or_default();
    let mut seam = BTreeSet::from([e]);
    let mut next = vec![e];
    while let Some(k) = next.pop() {
        let at = ends(k);
        for &g in seams {
            if !seam.contains(&g) && ends(g).iter().any(|v| at.contains(v)) {
                seam.insert(g);
                next.push(g);
            }
        }
    }
    seam
}

/// How many even steps of an edge's own interval [`parted_by`] reads it at, its ends among them.
const STEPS: u32 = 8;

/// Whether `plane` parts edge `e` of `body`: points of the edge lie farther than `touch` from it
/// on both sides. An edge that only ends on the plane, or lies in it, is not parted.
fn parted_by(body: &Body, e: usize, plane: &Plane, touch: f64) -> bool {
    let Some(edge) = body.record().edges.get(e) else { return false };
    let Ok(curve) = ExactCurve::read(edge.parameters()) else { return false };
    let (mut above, mut below) = (false, false);
    for k in 0..=STEPS {
        let Some((p, _)) = curve.at(edge.interval, f64::from(k) / f64::from(STEPS)) else { continue };
        let off = plane.height(p);
        above = above || off > touch;
        below = below || off < -touch;
    }
    above && below
}

/// Where the cut `on` (square to a seam, at its end) would part another seam of the same face,
/// the plane midway between the two seams, square to the shortest way across from one to the
/// other: split there first, each seam is on a piece of its own, and the cut takes only its own.
/// `None` where the cut parts no other seam's edge.
fn between_seams(body: &Body, seams: &BTreeSet<usize>, on: &RunsOn) -> Result<Option<Between>> {
    let touch = body.size() * 1e-6 + 1e-9;
    let r = body.record();
    let own = seam_of(r, seams, on.edge);
    let beside = crate::surface_kind::face_edge_indices(body, on.face);
    let parted: Vec<usize> =
        beside.iter().copied().filter(|g| seams.contains(g) && !own.contains(g) && parted_by(body, *g, &on.square, touch)).collect();
    if parted.is_empty() {
        return Ok(None);
    }
    let own: Vec<usize> = own.into_iter().filter(|e| beside.contains(e)).collect();
    let across = crate::distance::edges_closest(body, &own, body, crate::distance::Members::Edges(&parted))?;
    let plane = across.filter(|c| c.distance > touch).and_then(|c| Plane::from_normal((c.from + c.to) * 0.5, c.to - c.from));
    Ok(Some(plane.map_or(Between::Touching, Between::Plane)))
}

/// Two seams of a face, one of which a cut at the other's end would part ([`between_seams`]).
enum Between {
    /// The plane midway between them.
    Plane(Plane),
    /// They touch: no plane lies between them.
    Touching,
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
/// end square to the seam there; where that would part another seam of the same face, the face is
/// split between the two first ([`between_seams`]).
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
        let Some(on) = next_cut(&body, &here) else { break };
        let (f, plane) = match between_seams(&body, &here, &on)? {
            None => (on.face, on.square),
            Some(Between::Plane(between)) => (on.face, between),
            Some(Between::Touching) => return Ok(None),
        };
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
    let kept_h = over(&kept, &h)?;
    let picked: Vec<(usize, bool)> = aside.iter().map(|&f| (f, false)).collect();
    let set = crate::surfaces::taken(&body, r, &picked)?;
    let set_h = over(&set, &h)?;
    Ok(Some(SeamEndsSetApart { kept: kept.with_history_counts(kept_h, &counts)?, aside: set.with_history_counts(set_h, &counts)?, split, counts }))
}

/// What a round or bevel of the seams of `sewn` is made on, and the edges of each seam there:
/// `sewn` as it is, or where a face runs on past a seam's end, what setting the ends apart keeps
/// ([`seam_ends_set_apart`]). `None` where a seam has no end a blend can be given: a cut there
/// would cross a seam again, or it ends on the join of two faces of which the far one's cut runs
/// on. Told from where the faces run on and what the cuts there part, before anything is blended.
///
/// # Errors
/// As [`seam_ends_set_apart`].
pub(crate) fn ready_to_blend(sewn: &Body) -> Result<Option<(Body, Vec<Vec<usize>>)>> {
    let seams = crate::sewn_seams(sewn)?;
    let (body, seams) = if faces_running_on(sewn.record(), &seams.iter().flatten().copied().collect()).is_empty() {
        (sewn.clone(), seams)
    } else {
        let Some(apart) = seam_ends_set_apart(sewn)? else { return Ok(None) };
        let h = apart.kept.history().ok_or_else(|| failed("the kept pieces have no history"))?;
        let kept: Vec<Vec<usize>> = seams.into_iter().map(|seam| edges_from(h, &seam.into_iter().collect()).into_iter().collect()).collect();
        (apart.kept.clone(), kept)
    };
    let all: BTreeSet<usize> = seams.iter().flatten().copied().collect();
    let ends = faces_running_on(body.record(), &all).is_empty() && !runs_on_across_a_join(body.record(), &all);
    Ok(ends.then_some((body, seams)))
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
