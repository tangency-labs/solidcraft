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

use solidcraft_geom::prelude::*;
use solidcraft_values::{Plane, Vec3};

use crate::body::Body;
use crate::history::{BodyHistory, EdgeOrigin, FaceOrigin, History};
use crate::surfaces::use_faces;
use crate::{KernelError, Result, SplitTool, record};

/// The most cuts one body takes: two ends of each seam, a handful of seams.
const MOST_CUTS: usize = 64;

/// How far back past the square plane an edge must leave a seam's end to run on along the seam:
/// the cosine of its angle to the seam, below which the two are square to each other.
const RUNS_BACK: f64 = -1e-6;

/// A face that runs on past an end of a seam.
#[derive(Clone, Debug)]
pub(crate) struct RunsOn {
    /// The face's index in the record.
    pub(crate) face: usize,
    /// The plane through the seam's end, square to the seam there.
    pub(crate) square: Plane,
    /// The seam edge the face runs on past the end of.
    pub(crate) edge: usize,
}

/// The unit direction of the seam of two surfaces at a point where their normals are `a` and
/// `b`, either way along it; `None` where they touch (or a normal has no length).
pub(crate) fn seam_direction(a: Vec3, b: Vec3) -> Option<Vec3> {
    a.cross(b).normalized()
}

/// Whether the seam of a surface with normal `across` runs straight on from a face with normal
/// `from` into one with normal `into`, at a point of the edge between them: its directions in the
/// two ([`seam_direction`]) are within `angle` (radians) of each other. False where it has none.
pub(crate) fn seam_runs_straight_on(across: Vec3, from: Vec3, into: Vec3, angle: f64) -> bool {
    match (seam_direction(across, from), seam_direction(across, into)) {
        (Some(a), Some(b)) => solidcraft_math::vector::angle_between(a.into(), b.into(), 0.0).is_some_and(|x| x <= angle),
        _ => false,
    }
}

/// Whether `point` lies behind the plane through `foot` square to `normal`: on the inner side of
/// a face whose outward normal at `foot` that is. A point of the plane does not.
pub(crate) fn lies_behind(point: Vec3, foot: Vec3, normal: Vec3) -> bool {
    (point - foot).dot(normal) < 0.0
}

/// The unit direction in which edge `e` leaves its vertex `v`; `None` where the edge has no
/// curve to read or no length there.
fn leaving(body: &Body, e: usize, v: u32) -> Option<Vec3> {
    let curve = body.edge_curve(e)?;
    let [t0, t1] = curve.interval();
    let (t, sign) = if body.topology().edge_vertices(e)?[0] == v { (t0, 1.0) } else { (t1, -1.0) };
    (curve.tangent(t)? * sign).normalized()
}

/// Every place where a face beside one of the edges `seams` runs on past the seam's end. A
/// seam's end is a vertex only one seam edge has; the face runs on past it where its other edge
/// at that vertex is free (no face across it) and leaves the vertex back past the plane square
/// to the seam. A closed seam edge has no end.
fn faces_running_on(body: &Body, seams: &BTreeSet<usize>) -> Vec<RunsOn> {
    let ends = |e: usize| body.topology().edge_vertices(e);
    let mut found = Vec::new();
    for &e in seams {
        let Some([v0, v1]) = ends(e).filter(|[a, b]| a != b) else { continue };
        for v in [v0, v1] {
            if seams.iter().filter(|&&s| ends(s).is_some_and(|x| x.contains(&v))).count() != 1 {
                continue;
            }
            let (Some(along), Some(end)) = (leaving(body, e, v), body.vertex_point(v as usize)) else { continue };
            for f in use_faces(body, e) {
                let runs_on = (0..body.edge_count()).any(|g| {
                    g != e
                        && ends(g).is_some_and(|x| x.contains(&v))
                        && use_faces(body, g) == [f]
                        && leaving(body, g, v).is_some_and(|d| d.dot(along) < RUNS_BACK)
                });
                if runs_on && let Some(square) = Plane::from_normal(end, along) {
                    found.push(RunsOn { face: f, square, edge: e });
                }
            }
        }
    }
    found
}

/// `body` with the two faces across each of `edges` joined into one, its history over `[body]`;
/// an edge scx leaves between its faces stays. `None` where none was joined.
fn merge_across(body: &Body, edges: &[usize]) -> Result<Option<(Body, History)>> {
    let ids = edges.iter().map(|&e| body.edge_id(e)).collect::<Result<Vec<_>>>()?;
    let doc = scx_brep::Document::default();
    let held = body.scx_held()?;
    let mut draft = held.brep().edit();
    let mut merged = false;
    for e in ids {
        // An edge an earlier join took with it stays out.
        merged |= draft.merge_faces_across(e, &BTreeSet::new(), &doc).is_ok();
    }
    if !merged {
        return Ok(None);
    }
    let (out, changes) = draft.finish(&doc).map_err(|e| failed(format!("joining a split face again: {e:?}")))?;
    let made = Body::held(crate::scx::made(out, &changes, &[held])?);
    let history = match made.kernel_history(Some(&[body])) {
        Some(h) => h?,
        None => return Err(failed("joining a split face again left no history")),
    };
    Ok(Some((made, history)))
}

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

/// The first face beside a seam (`seams`, the body's own edge numbers) that runs on past the
/// seam's end, with the plane through that end square to the seam ([`faces_running_on`]).
fn next_cut(body: &Body, seams: &BTreeSet<usize>) -> Option<RunsOn> {
    faces_running_on(body, seams).into_iter().next()
}

/// The edges of `seams` joined to edge `e` through shared vertices, `e` among them: the one seam
/// it is of.
fn seam_of(body: &Body, seams: &BTreeSet<usize>, e: usize) -> BTreeSet<usize> {
    let topology = body.topology();
    let ends = |k: usize| topology.edge_vertices(k);
    let mut seam = BTreeSet::from([e]);
    let mut next = vec![e];
    while let Some(k) = next.pop() {
        let Some(at) = ends(k) else { continue };
        for &g in seams {
            if !seam.contains(&g) && ends(g).is_some_and(|x| x.iter().any(|v| at.contains(v))) {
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
    let Some(curve) = body.edge_curve(e) else { return false };
    let [t0, t1] = curve.interval();
    let normal = plane.normal();
    let (mut above, mut below) = (false, false);
    for k in 0..=STEPS {
        let Some(p) = curve.point(t0 + (t1 - t0) * (f64::from(k) / f64::from(STEPS))) else { continue };
        let off = (p - plane.origin).dot(normal);
        above = above || off > touch;
        below = below || off < -touch;
    }
    above && below
}

/// Two seams of a face, one of which a cut at the other's end would part ([`between_seams`]).
enum Between {
    /// The plane midway between them.
    Plane(Plane),
    /// They touch: no plane lies between them.
    Touching,
}

/// Where the cut `on` (square to a seam, at its end) would part another seam of the same face,
/// the plane midway between the two seams, square to the shortest way across from one to the
/// other: split there first, each seam is on a piece of its own, and the cut takes only its own.
/// `None` where the cut parts no other seam's edge.
fn between_seams(body: &Body, seams: &BTreeSet<usize>, on: &RunsOn) -> Result<Option<Between>> {
    let touch = body.size() * 1e-6 + 1e-9;
    let own = seam_of(body, seams, on.edge);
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
    h.clone().substituted(0, inner).map_err(KernelError::from)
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
    let on_seam: BTreeSet<usize> = here.iter().flat_map(|&e| use_faces(&body, e)).collect();
    let aside: Vec<usize> =
        (0..body.face_count()).filter(|&f| !on_seam.contains(&f) && face_from(&h, f).is_some_and(|o| split.contains(&o))).collect();
    if aside.is_empty() {
        return Ok(None);
    }
    let counts = record::counts(&[sewn]);
    let staying: Vec<(usize, bool)> = (0..body.face_count()).filter(|f| !aside.contains(f)).map(|f| (f, false)).collect();
    let kept = crate::surfaces::taken(&body, &staying)?;
    let kept_from = over(&kept, &h)?;
    let mut by_surface = History { operands: 2, ..kept_from.clone() };
    for origin in by_surface.faces.iter_mut().flat_map(|f| f.origins.iter_mut()) {
        if let FaceOrigin::Face { operand, face } = origin {
            *operand = crate::blend::sewn_from(sewn, *face).map_or(0, |(surface, _)| surface);
        }
    }
    let kept = kept.with_history_counts(by_surface, &record::counts(&[sewn, sewn]))?;
    let picked: Vec<(usize, bool)> = aside.iter().map(|&f| (f, false)).collect();
    let set = crate::surfaces::taken(&body, &picked)?;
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
    let joined_h =
        joined.history().ok_or_else(|| failed("the stitch left no history"))?.clone().over(&[&blended_h, aside_h]).map_err(KernelError::from)?;
    let joined = joined.with_history_counts(joined_h.clone(), &apart.counts)?;
    // The edges between two pieces of one face this split.
    let eligible: Vec<usize> = (0..joined.edge_count())
        .filter(|&e| match use_faces(&joined, e)[..] {
            [a, b] if a != b => {
                let (fa, fb) = (face_from(&joined_h, a), face_from(&joined_h, b));
                fa.is_some() && fa == fb && fa.is_some_and(|f| apart.split.contains(&f))
            }
            _ => false,
        })
        .collect();
    if eligible.is_empty() {
        return Ok(joined);
    }
    let Some((merged, h)) = merge_across(&joined, &eligible)? else { return Ok(joined) };
    let h = h.substituted(0, &joined_h).map_err(KernelError::from)?;
    merged.with_history_counts(h, &apart.counts)
}
