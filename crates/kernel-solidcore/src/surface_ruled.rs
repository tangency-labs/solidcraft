//! Ruled surfaces (Surface › Ruled): a strip hanging off a chain of a body's edges, a given
//! width out from them, as a new surface body. Each edge carries one strip, ruled by straight
//! lines from the edge in a direction set by the face beside it: along its normal, continuing
//! it, at an angle from a reference direction (a draft), or along a fixed vector.
//!
//! A strip is exact where the rulings move the edge by an affine map: a constant ruling direction
//! (a plane, or the ruled NURBS between the edge and its translate), or an arc whose rulings keep
//! their angle to its axis (a plane ring, or the ruled NURBS of a cylinder or a cone, exactly).
//! Rulings that turn any other way along the edge (a normal turning along a free-form face, a
//! tangent continuing a face round a free-form curve) end on an offset curve, which has no exact
//! NURBS form in general; such a strip's far edge is a curve of its own instead ([`followed`]: it
//! passes the rulings' ends as closely as asked, its handles movable; [`far_curves`]: smoother, and
//! off them, where a strip that follows them would fold), and the strip is exactly the ruled
//! surface between the edge and it. Strips share their side edges
//! where their rulings agree; at a sharp corner of the chain they are mitred (each extended along
//! its far edge until the two meet, or cut back where they overlap) or rounded (a planar or
//! conical sector SMLib revolves from one ruling to the other; an inside corner is always cut
//! back: straight far edges where they meet, any other strips where their rulings' ends do
//! ([`reaches`]) or, too far off there, where their faces do ([`cut_back`])).
//!
//! Every strip and corner face is built on its own on the record (each edge a NURBS curve, the
//! edge's own curve as a NURBS where it stands on the body), and the faces are stitched by SMLib
//! along the side edges they share.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::collections::HashMap;

use solidcore_ops::eval_surface::ExactSurface;
use solidcore_record::Vec3;
use solidcore_record::brep::{self as b, Brep};
use solidcraft_geom::bspline::{CurveN, HPoint, NurbsSurface};

use crate::body::Body;
use crate::history::{FaceOrigin, FaceProv};
use crate::surface_trim::TrimKeep;
use crate::surfaces::{Parts, nearest_face, picked_rim_chain, sheet_of, spline_curve, spline_surface, uv_line};
use crate::{KernelError, Result, record};

/// Samples along an edge when classifying its strip.
const SAMPLES: usize = 16;
/// Rulings closer than this (as unit vectors) agree: their strips share a side edge.
const SAME_RULING: f64 = 1e-7;

pub use solidcraft_kernel_api::op_values::{Ruled, RuledCorners, RuledMode, RuledNote};

/// A ruled surface hanging off the chain of `body`'s edges picked by the points `at` (open or
/// closed), as one surface body. The history is over `[body]`: each strip is made in place of
/// the edge it stands on, a corner face in place of the two edges meeting there. A strip whose
/// rulings turn freely along its edge gets the default far curve ([`planned`]).
pub fn ruled_surface(body: &Body, at: &[Vec3], r: &Ruled) -> Result<Body> {
    ruled_surface_with(body, at, r, &[])
}

/// The interior control points of each strip's far curve, in chain order: `None` for a strip that
/// is exact (its far edge is its edge's image), else the default curve's, of the strips
/// [`ruled_surface`] builds: the handles a caller may move and give back to
/// [`ruled_surface_with`], which makes the same surface of them unmoved.
pub fn ruled_far_handles(body: &Body, at: &[Vec3], r: &Ruled) -> Result<Vec<Option<Vec<Vec3>>>> {
    Ok(chosen(body, at, r, &[])?.handles)
}

/// A list of far-curve handles per chain edge, as [`ruled_far_handles`] lists them.
type Handles = Vec<Option<Vec<Vec3>>>;

/// The interior control points of `plan`'s free strips' far curves.
fn handles_of(plan: &Plan) -> Handles {
    plan.strips
        .iter()
        .zip(&plan.free)
        .map(|(s, free)| {
            free.then(|| {
                s.top.ctrl.iter().skip(1).take(s.top.ctrl.len().saturating_sub(2)).map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])).collect()
            })
        })
        .collect()
}

/// How the free strips without handles run to their rulings' ends ([`planned`]).
#[derive(Clone, Copy, PartialEq)]
enum Follow {
    /// As closely as they can ([`followed`]); one that would fold is on a smoother far curve.
    OrSmoother,
    /// Within this tolerance; one that can't, or would fold, is refused.
    Within(f64),
    /// Each has the smoother far curve of [`far_curves`].
    Smoother,
}

/// The strips and chain of a ruled surface, before its joints.
struct Plan {
    chain: Vec<(usize, bool)>,
    closed: bool,
    mode: RuledMode,
    eps: f64,
    strips: Vec<Strip>,
    /// Whether each strip's far edge is a curve of our own (its rulings turn freely).
    free: Vec<bool>,
    /// Whether a default far curve follows its rulings' ends ([`followed`]).
    follows: bool,
    /// The strips that fold or run into themselves ([`Rulings::note`]), of those that don't
    /// follow their rulings' ends.
    notes: Vec<RuledNote>,
}

/// [`ruled_surface`] with the interior control points of free strips' far curves given (in chain
/// order, as [`ruled_far_handles`] lists them; `None` or missing: the default curve). A handle
/// list of the wrong length, or one for an exact strip, is refused.
///
/// Which far curves the other strips get is [`chosen`]'s.
pub fn ruled_surface_with(body: &Body, at: &[Vec3], r: &Ruled, handles: &[Option<Vec<Vec3>>]) -> Result<Body> {
    ruled_surface_noted(body, at, r, handles).map(|(out, _)| out)
}

/// [`ruled_surface_with`], with what the caller may want to say about the strips: each one that
/// can't be `r`'s distance out from its edge all along, because the edge bends tighter than that
/// or the strip runs into itself ([`RuledNote`]). It is built all the same, on the smoother far
/// curve [`chosen`] gives it. A strip that follows its rulings' ends is as wide as asked, and one
/// whose handles are given is as its caller shaped it: neither is noted.
pub fn ruled_surface_noted(body: &Body, at: &[Vec3], r: &Ruled, handles: &[Option<Vec<Vec3>>]) -> Result<(Body, Vec<RuledNote>)> {
    let Chosen { surface, notes, .. } = chosen(body, at, r, handles)?;
    Ok((surface?, notes))
}

/// What [`chosen`] settles on.
struct Chosen {
    /// The handles of the strips built ([`handles_of`]).
    handles: Handles,
    /// The surface made of them, or why none is.
    surface: Result<Body>,
    /// What to say of them ([`Plan::notes`]).
    notes: Vec<RuledNote>,
}

/// The strips built and the surface made of them, or why none is.
///
/// Strips that follow their rulings' ends may still make no valid surface: a flat strip whose far
/// edge crosses itself, where its edge bends round towards itself (which the kernel's check lets
/// pass), or corners that cut a strip away. The surface is then the one on the smoother far curves
/// of [`far_curves`], where that one is valid. Not for an inside corner that can't be cut back
/// ([`cut_back`]): there the smoother strips are as wide as nobody asked (#40960), and the corner is
/// refused. Either way a strip that runs into itself is noted.
///
/// Where walls that lean alike come first ([`planned`]) and nothing can be made of them, as off a
/// cone that has no normal at its tip, the faces closest in normal are taken instead (#45482).
fn chosen(body: &Body, at: &[Vec3], r: &Ruled, handles: &[Option<Vec<Vec3>>]) -> Result<Chosen> {
    let first = chosen_from(body, at, r, handles, true);
    let refused = match &first {
        Ok(made) => made.surface.as_ref().err(),
        Err(why) => Some(why),
    };
    if refused.is_some_and(|why| !matches!(why, KernelError::Stopped(_))) {
        match chosen_from(body, at, r, handles, false) {
            Ok(other) if other.surface.is_ok() => return Ok(other),
            Err(stop @ KernelError::Stopped(_)) | Ok(Chosen { surface: Err(stop @ KernelError::Stopped(_)), .. }) => return Err(stop),
            _ => {}
        }
    }
    first
}

/// [`chosen`] with the faces taken as [`planned`] takes them with `walls` or without.
fn chosen_from(body: &Body, at: &[Vec3], r: &Ruled, handles: &[Option<Vec<Vec3>>], walls: bool) -> Result<Chosen> {
    let made = |follow: Follow| -> Result<(bool, Chosen)> {
        let mut plan = planned(body, at, r, handles, follow, walls)?;
        let side = chain_side_state(body, &plan.chain, r.chain_side);
        let (follows, mut notes, handles) = (plan.follows, std::mem::take(&mut plan.notes), handles_of(&plan));
        if let ChainSideState::NotFound(at) = side {
            notes.push(RuledNote::SideNotFound { at });
        }
        Ok((follows, Chosen { handles, surface: built_sheet(body, r, plan, matches!(side, ChainSideState::Flip)), notes }))
    };
    let valid = |made: &Result<Body>| made.as_ref().is_ok_and(|b| b.crossed_face_loops().is_ok_and(|n| n == 0));
    let (follows, mut first) = made(Follow::OrSmoother)?;
    let corner = matches!(&first.surface, Err(KernelError::Invalid(why)) if why.contains(CANT_CUT));
    if follows
        && !corner
        && !valid(&first.surface)
        && let Ok((_, smoother)) = made(Follow::Smoother)
    {
        if valid(&smoother.surface) {
            return Ok(smoother);
        }
        first.notes = smoother.notes;
    }
    Ok(first)
}

/// [`ruled_surface`] whose free strips' far curves pass within `tol` of their rulings' ends
/// ([`followed`]): a strip that can't be made to, or that folds over itself, is refused
/// ([`planned`]) where Ruled Surface falls back on a smoother far curve. The law extension's strip
/// (Surface › Extend).
pub(crate) fn ruled_surface_close(body: &Body, at: &[Vec3], r: &Ruled, tol: f64) -> Result<Body> {
    built(body, r, planned(body, at, r, &[], Follow::Within(tol), true)?)
}

/// The ruled surface of `plan` (strips, joints and corner faces) as one surface body.
fn built(body: &Body, r: &Ruled, plan: Plan) -> Result<Body> {
    let flip_sheet = matches!(chain_side_state(body, &plan.chain, r.chain_side), ChainSideState::Flip);
    built_sheet(body, r, plan, flip_sheet)
}

/// [`built`] with `flip_sheet` already decided from [`chain_side_state`].
fn built_sheet(body: &Body, r: &Ruled, plan: Plan, flip_sheet: bool) -> Result<Body> {
    let Plan { chain, closed, mode, eps, strips, .. } = plan;
    let n = chain.len();
    let rec = body.record();
    // Joints at the chain's vertices: joint j is where strip j starts (and strip j - 1 ends); an
    // open chain has one more, at its far end.
    let joints = (0..n + usize::from(!closed))
        .map(|j| {
            let incoming = if j > 0 {
                strips.get(j - 1)
            } else if closed {
                strips.last()
            } else {
                None
            };
            let outgoing = strips.get(j).filter(|_| closed || j < n);
            Joint::new(incoming, outgoing, &mode, r.corners, eps)
        })
        .collect::<Result<Vec<_>>>()?;
    let tolerance = (eps * 1e3).max(rec.tolerance);
    let mut pieces = Vec::new();
    for (j, s) in strips.iter().enumerate() {
        let start = joints.get(j).ok_or_else(|| KernelError::Failed("ruled surface: a joint".into()))?;
        let end = joints.get(if closed { (j + 1) % n } else { j + 1 }).ok_or_else(|| KernelError::Failed("ruled surface: a joint".into()))?;
        let (up_start, top_start) = start.side(Side::Out, s);
        let (up_end, top_end) = end.side(Side::In, s);
        if s.line && solidcore_ops::ruled_strip::cut_away(a3(top_end - top_start), a3(s.start.tangent), eps) {
            return Err(KernelError::Invalid("the corners cut a strip away entirely: try a shorter distance".into()));
        }
        let edge = chain.get(j).map_or(0, |(e, _)| *e);
        let face = s.face(&up_start, &up_end, top_start, top_end, tolerance)?;
        let h = vec![record::generated(vec![FaceOrigin::Edge { operand: 0, edge }]); face.faces.len()];
        pieces.push((face, h));
    }
    cut_back(&mut pieces, &strips, &joints, body, tolerance)?;
    // Corner faces are made in place of the two edges meeting at the corner.
    for (j, jt) in joints.iter().enumerate() {
        let before = if j > 0 {
            Some(j - 1)
        } else if closed {
            n.checked_sub(1)
        } else {
            None
        };
        let near: Vec<FaceOrigin> = [before, (j < n).then_some(j)]
            .into_iter()
            .flatten()
            .filter_map(|k| chain.get(k))
            .map(|(e, _)| FaceOrigin::Edge { operand: 0, edge: *e })
            .collect();
        for f in jt.corner_faces(tolerance)? {
            let h = vec![record::generated(near.clone()); f.faces.len()];
            pieces.push((f, h));
        }
    }
    let sheet = sheet_of(pieces, true, &[body])?;
    if !flip_sheet {
        return Ok(sheet);
    }
    let srec = sheet.record();
    let turn: Vec<(usize, bool)> = (0..srec.faces.len()).map(|f| (f, true)).collect();
    let flipped = crate::surfaces::taken(&sheet, srec, &turn)?;
    let history = sheet.history().and_then(|before| flipped.history().and_then(|after| after.clone().substituted(0, before).ok()));
    Ok(flipped.with_checked_history(history, &record::counts(&[body])))
}

/// Tangent of edge `edge` oriented along `forward` at the parameter closest to `anchor` (or its
/// midpoint if closest-point drops fail).
fn chain_edge_tangent_at(rec: &Brep, edge: usize, forward: bool, anchor: Vec3, reach: f64) -> Option<Vec3> {
    let e = rec.edges.get(edge)?;
    let base = base_curve(rec, edge, forward).ok()?;
    let [t0, t1] = e.interval;
    let frac = if (t1 - t0).abs() > 1e-30
        && let Ok(Some(c)) = solidcore_ops::curve::closest_point_over(e.parameters(), e.interval, anchor.into(), reach)
    {
        ((c.parameter - t0) / (t1 - t0)).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let f = if forward { frac } else { 1.0 - frac };
    point_tangent(&base, f).map(|(_, der)| der)
}

/// How `chain` compares with a saved `(point, tangent)` anchor on one of its edges
/// ([`Ruled::chain_side`], #43662).
enum ChainSideState {
    /// No saved anchor, or the chain runs the saved way along the anchored edge.
    Keep,
    /// The anchored edge lies on the chain and runs opposite to the saved direction: turn the
    /// stitched sheet over.
    Flip,
    /// A saved anchor was given, but its point could not be matched to an edge of the built chain
    /// (or its tangent could not be read), so the sheet fell back to its natural side.
    NotFound(Vec3),
}

/// Compares `chain` against a saved `(point, tangent)` anchor (`Ruled::chain_side`, #43662).
fn chain_side_state(body: &Body, chain: &[(usize, bool)], chain_side: Option<(Vec3, Vec3)>) -> ChainSideState {
    let Some((anchor_p, anchor_tan)) = chain_side else { return ChainSideState::Keep };
    let rec = body.record();
    let reach = body.size() * 0.05 + 1e-6;
    let Some((_, edge)) = crate::surfaces::nearest_rim_edge(rec, anchor_p, reach) else {
        return ChainSideState::NotFound(anchor_p);
    };
    let Some(&(_, forward)) = chain.iter().find(|&&(e, _)| e == edge) else {
        return ChainSideState::NotFound(anchor_p);
    };
    let Some(der) = chain_edge_tangent_at(rec, edge, forward, anchor_p, reach) else {
        return ChainSideState::NotFound(anchor_p);
    };
    if solidcore_ops::ruled_strip::unit_tangent(a3(der)).is_none() || solidcore_ops::ruled_strip::unit_tangent(a3(anchor_tan)).is_none() {
        return ChainSideState::NotFound(anchor_p);
    }
    if solidcore_ops::ruled_strip::chain_tangent_reverses(a3(der), a3(anchor_tan)) { ChainSideState::Flip } else { ChainSideState::Keep }
}

/// One staying edge's own pick and effective chain traversal direction before an edit changes a
/// Ruled Surface's `edges` from `old_edges` (with `old_chain_side`) to `new_edges`, in `body`'s
/// frame (#43662). Saving the staying edge's own pick (rather than its midpoint) ensures the
/// anchor is still found whenever the edge pick itself survives a later resize. Returns `None` if
/// no edge from the old chain is present in `new_edges` or the old chain cannot be read.
pub fn ruled_chain_edge_direction(
    body: &Body,
    old_edges: &[Vec3],
    old_chain_side: Option<(Vec3, Vec3)>,
    new_edges: &[Vec3],
) -> Result<Option<(Vec3, Vec3)>> {
    if body.require_brep("ruled surface").is_err() {
        return Ok(None);
    }
    let Ok((old_chain, _)) = picked_rim_chain(body, old_edges) else { return Ok(None) };
    let rec = body.record();
    let reach = body.size() * 0.05 + 1e-6;
    let old_edge_ids: Vec<usize> = old_edges.iter().filter_map(|p| crate::surfaces::nearest_rim_edge(rec, *p, reach).map(|(_, e)| e)).collect();
    let new_edge_picks: Vec<(Vec3, usize)> =
        new_edges.iter().filter_map(|&p| crate::surfaces::nearest_rim_edge(rec, p, reach).map(|(_, e)| (p, e))).collect();
    let new_edge_ids: Vec<usize> = new_edge_picks.iter().map(|&(_, e)| e).collect();
    if old_edge_ids == new_edge_ids && old_chain_side.is_none() {
        return Ok(None);
    }
    let Some((edge, forward, pick)) =
        old_chain.iter().find_map(|&(e, forward)| new_edge_picks.iter().find(|&&(_, ne)| ne == e).map(|&(p, _)| (e, forward, p)))
    else {
        return Ok(None);
    };
    let flipped = matches!(chain_side_state(body, &old_chain, old_chain_side), ChainSideState::Flip);
    let Some(der) = chain_edge_tangent_at(rec, edge, forward ^ flipped, pick, reach) else { return Ok(None) };
    let Some([ux, uy, uz]) = solidcore_ops::ruled_strip::unit_tangent(a3(der)) else { return Ok(None) };
    Ok(Some((pick, Vec3::new(ux, uy, uz))))
}

/// What [`cut_back`] says of a corner it refuses, and [`chosen`] knows the refusal by.
const CANT_CUT: &str = "can't be cut back there";

/// Why the inside corner at `at` is refused.
fn cant_cut(at: Vec3) -> KernelError {
    KernelError::Invalid(format!("the strips overlap at the corner at {at} and {CANT_CUT}: try a shorter distance"))
}

/// The strips' faces (`pieces`, one for each of `strips`) cut back at the inside corners where two of
/// them overlap and don't both end where their far edges meet already ([`Joint::Cut`], see
/// [`reaches`]): each loses what lies past the other, so that they share the curve from the corner to
/// where their far edges meet. A strip is cut by the other one as it is, before it was cut itself.
/// Where the two don't part each other so, or a strip between two corners has nothing of its far
/// edge left, the corner is refused.
fn cut_back(pieces: &mut [(Brep, Vec<FaceProv>)], strips: &[Strip], joints: &[Joint], body: &Body, tolerance: f64) -> Result<()> {
    let n = strips.len();
    let corners: Vec<(usize, usize, Vec3)> = joints
        .iter()
        .enumerate()
        .filter_map(|(j, joint)| if let Joint::Cut { at, .. } = joint { Some((j.checked_sub(1).unwrap_or(n - 1), j, *at)) } else { None })
        .collect();
    if corners.is_empty() {
        return Ok(());
    }
    let whole: Vec<Body> = pieces.iter().map(|p| sheet_of(vec![p.clone()], false, &[body])).collect::<Result<_>>()?;
    let mut cut = whole.clone();
    let mut by = std::collections::BTreeSet::new();
    for &(a, b, at) in &corners {
        let (Some(sa), Some(sb)) = (strips.get(a), strips.get(b)) else { return Err(KernelError::Failed("ruled surface: a corner".into())) };
        for (k, other, strip) in [(a, b, sa), (b, a, sb)] {
            // Two strips that meet at both of their ends are cut there by one another at once.
            if !by.insert((k, other)) {
                continue;
            }
            let (Some(own), Some(sheet), Some(keep)) = (cut.get_mut(k), whole.get(other), point(&strip.base, 0.5)) else {
                return Err(KernelError::Failed("ruled surface: a corner".into()));
            };
            if k == other {
                return Err(cant_cut(at));
            }
            *own = crate::surface_trim::trim_sheet_keep(own, sheet, TrimKeep::Regions(&[keep])).map_err(|e| match e {
                KernelError::Stopped(_) => e,
                _ => cant_cut(at),
            })?;
        }
    }
    // Each strip is still one face, without its own corner past every cut and with those it keeps;
    // the two at a corner have the end of their cut in common, and a strip cut at both of its ends
    // has two such ends, with what is left of its far edge between them.
    let vertices = |s: &Body| s.record().vertices.iter().map(|v| Vec3::new(v.point[0], v.point[1], v.point[2])).collect::<Vec<_>>();
    let near = |all: &[Vec3], p: Vec3| all.iter().any(|q| q.dist(p) <= tolerance);
    let has = |s: &Body, p: Vec3| near(&vertices(s), p);
    let ends_of_cuts: Vec<Vec<Vec3>> = cut
        .iter()
        .zip(&whole)
        .map(|(cut, whole)| {
            let before = vertices(whole);
            vertices(cut).into_iter().filter(|p| !near(&before, *p)).collect()
        })
        .collect();
    let new_ends = |k: usize| ends_of_cuts.get(k).map_or(&[][..], Vec::as_slice);
    for &(a, b, at) in &corners {
        let between = corners.iter().filter(|c| (c.0, c.1) == (a, b) || (c.0, c.1) == (b, a)).count();
        let common = new_ends(a).iter().filter(|p| near(new_ends(b), **p)).count();
        let whole_edges = [a, b].iter().all(|k| new_ends(*k).len() >= corners.iter().filter(|c| c.0 == *k || c.1 == *k).count());
        if common < between || !whole_edges {
            return Err(cant_cut(at));
        }
        for k in [a, b] {
            let (Some(strip), Some(own), Some(piece)) = (strips.get(k), cut.get(k), pieces.get_mut(k)) else { continue };
            let ends = [(k, strip.start), ((k + 1) % n, strip.end)];
            let cut_at = |j: usize| corners.iter().any(|c| c.1 == j);
            let right = |(j, end): &(usize, End)| has(own, end.at) && has(own, end.top) != cut_at(*j);
            if own.face_count() != 1 || !ends.iter().all(right) {
                return Err(cant_cut(at));
            }
            piece.0 = own.record().clone();
        }
    }
    Ok(())
}

/// Which of its rulings' ends a strip's far edge runs over, from the parameter `over[0]` to
/// `over[1]`, and where it starts and ends: all of them, from corner to corner, but at an inside
/// corner where the strip ends together with its neighbour (`met`).
#[derive(Clone, Copy)]
struct Reach {
    over: [f64; 2],
    ends: [Vec3; 2],
    met: bool,
}

impl Reach {
    fn whole(s: &Sampled, d: f64) -> Reach {
        Reach { over: [0.0, 1.0], ends: s.corners(d), met: false }
    }

    /// The parameter of the ruling's end that the far edge passes a fraction `f` of its way.
    fn along(&self, f: f64) -> f64 {
        let [from, to] = self.over;
        from + (to - from) * f
    }
}

/// How far each strip's far edge reaches ([`Reach`]): where two strips overlap at an inside corner
/// ([`solidcore_ops::ruled_strip::overlap`]), not both under straight edges (which are mitred), both
/// end where their rulings' ends meet ([`solidcore_ops::ruled_strip::meeting`]).
///
/// Two strips in one plane are then exactly what is left of them past one another. Any others lean
/// a little from their rulings, most at the corner; they do so only where that takes them no farther
/// than half of `tol` off the strips their rulings sweep
/// ([`solidcore_ops::ruled_strip::tilt`]; the other half is their far edges' to use, [`followed`]).
/// Where it would take one farther, the corner that moves its far edge's end most is left to
/// [`cut_back`] instead, as are corners where the ends don't meet. A strip between two corners with nothing of its far edge left is refused.
fn reaches(rulings: &[Rulings], sampled: &[Sampled], closed: bool, d: f64, tol: f64) -> Result<Vec<Reach>> {
    use solidcore_ops::ruled_strip as strip;
    let n = rulings.len();
    let mut corners: Vec<(usize, usize, bool, [f64; 2], Vec3)> = Vec::new();
    for a in 0..if closed { n } else { n.saturating_sub(1) } {
        let b = (a + 1) % n;
        let (Some(ra), Some(rb), Some(sa), Some(sb)) = (rulings.get(a), rulings.get(b), sampled.get(a), sampled.get(b)) else { continue };
        let (end, start) = (&sa.last, &sb.first);
        let overlap = strip::overlap(a3(end.1), a3(end.3), a3(start.1), a3(start.3));
        if a == b || !overlap || (sa.line(ra.base) && sb.line(rb.base)) {
            continue;
        }
        let ends = |r: &Rulings, f: f64| r.end_at(f).ok().map(a3);
        let Some((over, [x, y, z])) = strip::meeting(|f| ends(ra, f), |f| ends(rb, f)) else { continue };
        let flat = sa.planar && sb.planar && strip::in_one_plane([end.1, end.3, start.1, start.3].map(a3));
        corners.push((a, b, flat, over, Vec3::new(x, y, z)));
    }
    loop {
        let mut out: Vec<Reach> = sampled.iter().map(|s| Reach::whole(s, d)).collect();
        for (a, b, _, [to, from], p) in &corners {
            if let Some(r) = out.get_mut(*a) {
                (r.over[1], r.ends[1], r.met) = (*to, *p, true);
            }
            if let Some(r) = out.get_mut(*b) {
                (r.over[0], r.ends[0], r.met) = (*from, *p, true);
            }
        }
        for (a, b, ..) in &corners {
            for k in [a, b] {
                if out.get(*k).is_some_and(|r| r.over[0] >= r.over[1]) {
                    return Err(cant_cut(sampled.get(*b).map_or(Vec3::ZERO, |s| s.first.0)));
                }
            }
        }
        // Of the first strip that leans too far, the corner that moves its far edge's end most.
        let far_off = |k: usize| {
            let (Some(r), Some(ru)) = (out.get(k), rulings.get(k)) else { return false };
            let at = |f: f64| Some((a3(point(ru.base, f)?), a3(ru.end_at(f).ok()?)));
            !strip::tilt(at, r.over, r.ends.map(a3)).is_some_and(|far| far <= 0.5 * tol)
        };
        let moved = |k: usize, (a, _, _, [to, from], _): &(usize, usize, bool, [f64; 2], Vec3)| if *a == k { 1.0 - to } else { *from };
        let worst = (0..n).find_map(|k| {
            let own = corners.iter().enumerate().filter(|(_, (a, b, flat, ..))| (*a == k || *b == k) && !flat);
            let (i, _) = own.max_by(|x, y| moved(k, x.1).total_cmp(&moved(k, y.1)))?;
            far_off(k).then_some(i)
        });
        let Some(i) = worst else { return Ok(out) };
        corners.remove(i);
    }
}

/// The chain picked by `at`, each edge's rulings read, and its strips with their far edges (the
/// free ones on the `handles` given; see [`ruled_surface_with`]).
///
/// A free strip with no handles follows its rulings' ends ([`followed`]), as wide as asked all
/// along its edge: within [`solidcore_ops::ruled_strip::far_tolerance`], or as `follow` says. Where
/// it would fold over itself, `follow` says whether it is refused or its far curve is the smoother
/// one of [`far_curves`], solved together with the others of its kind.
///
/// With `walls`, a wall that leans as the neighbour's does comes before the face closest to it in
/// normal where the strips' faces are carried on round a corner.
fn planned(body: &Body, at: &[Vec3], r: &Ruled, handles: &[Option<Vec<Vec3>>], follow: Follow, walls: bool) -> Result<Plan> {
    body.require_brep("ruled surface")?;
    let d = r.distance;
    if !(d.is_finite() && d > 0.0 && d < 1e6) {
        return Err(KernelError::Invalid("the ruled surface distance must be positive and finite".into()));
    }
    if at.is_empty() || at.len() > 10_000 {
        return Err(KernelError::Invalid("pick the edges of a chain".into()));
    }
    let unit =
        |v: Vec3, what: &str| v.normalized().filter(|u| u.is_finite()).ok_or_else(|| KernelError::Invalid(format!("the {what} has no length")));
    let mode = match r.mode {
        RuledMode::Angle { angle, reference } => {
            if !(angle.is_finite() && angle.abs() <= std::f64::consts::TAU) {
                return Err(KernelError::Invalid("the ruled surface angle must be finite, a full turn at most".into()));
            }
            RuledMode::Angle { angle, reference: reference.map(|v| unit(v, "reference direction")).transpose()? }
        }
        RuledMode::Direction(v) => RuledMode::Direction(unit(v, "direction")?),
        m => m,
    };
    let picked_face = r.face.map(|p| nearest_face(body, p)).transpose()?;
    if handles.len() > 10_000 || handles.iter().flatten().any(|h| h.len() > 100_000 || h.iter().any(|p| !p.is_finite())) {
        return Err(KernelError::Invalid("a ruled surface's far-curve handles must be finite points, a list per edge".into()));
    }
    let eps = 1e-9 * (1.0 + body.size() + d);
    let rec = body.record();
    let (chain, closed) = picked_rim_chain(body, at)?;
    let n = chain.len();
    // The faces beside each chain edge: each use's face and whether that face's loop runs the
    // edge the way the chain does.
    let around: Vec<Vec<(usize, bool)>> = chain
        .iter()
        .map(|&(e, forward)| {
            let edge = rec.edges.get(e).ok_or_else(|| KernelError::Invalid("an edge reference".into()))?;
            Ok(edge
                .uses
                .iter()
                .filter_map(|u| {
                    let face = rec.faces.get(u.face as usize)?;
                    let b::Loop::Edges { edges } = face.loops.get(u.r#loop as usize)? else { return None };
                    Some((u.face as usize, edges.get(u.position as usize)?.forward == forward))
                })
                .collect())
        })
        .collect::<Result<_>>()?;
    let mut count: HashMap<usize, usize> = HashMap::new();
    for list in &around {
        for (i, _) in list {
            *count.entry(*i).or_default() += 1;
        }
    }
    let surfaces: Vec<Option<ExactSurface>> = rec.faces.iter().map(|f| ExactSurface::new(f.parameters()).ok()).collect();
    let normal = |face: usize, p: Vec3| normal_at(surfaces.get(face)?.as_ref()?, body.face_forward(face), p);
    // The face each edge takes its directions from: the picked face where it borders the edge,
    // carried on along the chain to the faces meeting it smoothly (a cylinder's halves); with no
    // picked face beside the chain, the face beside the most edges.
    let mut chosen: Vec<Option<usize>> = around.iter().map(|list| list.iter().position(|(i, _)| Some(*i) == picked_face)).collect();
    if chosen.iter().all(Option::is_none) {
        chosen = around
            .iter()
            .map(|list| {
                (0..list.len()).max_by(|a, b| {
                    let key = |k: &usize| list.get(*k).map(|(i, _)| (count.get(i).copied().unwrap_or(0), std::cmp::Reverse(*i)));
                    key(a).cmp(&key(b))
                })
            })
            .collect();
    }
    let bases: Vec<CurveN<4>> = chain.iter().map(|&(e, forward)| base_curve(rec, e, forward)).collect::<Result<_>>()?;
    let ends = |k: usize| -> Option<(Vec3, Vec3)> { Some((point(bases.get(k)?, 0.0)?, point(bases.get(k)?, 1.0)?)) };
    let heading = |k: usize, f: f64| -> Option<Vec3> { Some(point_tangent(bases.get(k)?, f)?.1) };
    // Carried on from a chosen neighbour across the vertex they share: to a face that runs on
    // smoothly from the neighbour's there, else to the one whose normal is closest to that one's.
    // Before the second, where the chain turns a corner, comes a wall like the neighbour's: one that
    // leans as much, and to the same side, from the other face at its edge as the neighbour's does from
    // the same face, or from one it runs on into. Strips off two such walls lean alike, and round a
    // prism the walls' normals can turn by so much that the flat top beside every edge is closer than
    // the next wall (#45482). Off walls that lean differently, as a chamfer and the wall beside it, or
    // one going down from a step and one going up, the closest normal counts.
    for _ in 0..n {
        let mut changed = false;
        for j in 0..n {
            if chosen.get(j).copied().flatten().is_some() {
                continue;
            }
            let Some((start, end)) = ends(j) else { continue };
            // The neighbour, the shared vertex, and which end of this edge and of the neighbour it is.
            let neighbours = [
                (j.checked_sub(1).or(closed.then(|| n - 1)), start, [0.0, 1.0]),
                ((j + 1 < n).then_some(j + 1).or(closed.then_some(0)), end, [1.0, 0.0]),
            ];
            let pick = neighbours.iter().find_map(|(k, p, [here, there])| {
                let k = (*k)?;
                let beside = around.get(k)?;
                let own = chosen.get(k).copied().flatten()?;
                let want = normal(beside.get(own)?.0, *p)?;
                let list = around.get(j)?;
                let corner = heading(j, *here).zip(heading(k, *there)).filter(|(a, b)| walls && cad_geom::facing::turns_a_corner(*a, *b, 1e-3));
                // The other faces at an edge: their normals, and whether each lies left of it.
                let others = |faces: &[(usize, bool)], but: usize| -> Vec<(Vec3, bool)> {
                    let other = faces.iter().enumerate().filter(|(k, _)| *k != but);
                    other.filter_map(|(_, &(i, along))| Some((normal(i, *p)?, along == body.face_forward(i)))).collect()
                };
                let smooth = (1e-3f64).det_cos();
                let before = others(beside, own);
                let alike = |k: usize, nn: Vec3| {
                    corner.is_some_and(|(along, from)| {
                        let wall = cad_geom::facing::Wall { normal: nn, along, beside: &others(list, k) };
                        cad_geom::facing::lean_alike(wall, cad_geom::facing::Wall { normal: want, along: from, beside: &before }, smooth, 1e-6)
                    })
                };
                (0..list.len()).max_by(|a, b| {
                    let key = |k: &usize| {
                        let Some(nn) = list.get(*k).and_then(|(i, _)| normal(*i, *p)) else { return (0, f64::NEG_INFINITY) };
                        let dot = nn.dot(want);
                        (if dot > smooth { 2 } else { u8::from(alike(*k, nn)) }, dot)
                    };
                    let (a, b) = (key(a), key(b));
                    a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
                })
            });
            if let (Some(k), Some(slot)) = (pick, chosen.get_mut(j)) {
                *slot = Some(k);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let field = Field { mode, flip: r.flip, distance: d };
    // Each edge's face beside it (its surface, whether it is used along its natural normal,
    // whether it lies left of the edge: the strip's tangent direction points away from it).
    let mut sides = Vec::with_capacity(n);
    for (j, k) in chosen.iter().enumerate() {
        let (face, along) =
            k.and_then(|k| around.get(j)?.get(k).copied()).ok_or_else(|| KernelError::Invalid("a picked edge has no face beside it".into()))?;
        let surface = surfaces.get(face).and_then(Option::as_ref).ok_or_else(|| KernelError::Failed("ruled surface: a face's surface".into()))?;
        let forward = body.face_forward(face);
        sides.push((surface, forward, along == forward));
    }
    fn rulings_on<'a>(bases: &'a [CurveN<4>], sides: &[(&'a ExactSurface, bool, bool)], field: &'a Field) -> Vec<Rulings<'a>> {
        bases.iter().zip(sides).map(|(base, &(face, forward, face_left))| Rulings { base, face, forward, face_left, field }).collect()
    }
    let sampled: Vec<Sampled> = rulings_on(&bases, &sides, &field).iter().map(|r| Sampled::of(r, eps)).collect::<Result<_>>()?;
    // A free strip's far curve lies in its edge's spline space: a straight edge's (one linear
    // span) holds only the chord between the strip's corners, so its rulings' ends would not count.
    // Such an edge is taken as the cubic it is too (exact degree elevation, the same points at the
    // same parameters), the lowest degree whose interior control points set each end's tangent
    // and let the curve pass near the rulings' ends.
    //
    // An edge's curve may also repeat a knot to its degree where it runs on smoothly (a loft's run
    // does at every section). A far curve on those knots is free to turn a corner there, which its
    // edge does not, and a strip with a corner inside it is no valid face. So a free strip's edge
    // is taken on the knots it needs ([`without_smooth_joints`]): the same curve, and a far curve
    // as smooth as it. Handles given for the edge's own knots (a design saved before) keep them,
    // and handles given for its spans halved (as a followed strip's are listed) get those.
    let mut bases: Vec<CurveN<4>> = bases
        .into_iter()
        .zip(&sampled)
        .enumerate()
        .map(|(k, (c, s))| {
            if s.affine.is_some() {
                return c;
            }
            let c = cubic_if_straight(c);
            let given = handles.get(k).and_then(Option::as_ref).map(Vec::len);
            if given.is_some_and(|g| g + 2 == c.ctrl.len()) {
                return c;
            }
            let c = without_smooth_joints(c, eps);
            given.and_then(|g| halved_to(&c, g + 2)).unwrap_or(c)
        })
        .collect();
    // Smooth shared joints: the chain runs on (its tangents agree) and the rulings agree.
    let smooth: Vec<bool> = (0..n)
        .map(|k| {
            let next = (k + 1) % n;
            (closed || k + 1 < n)
                && sampled
                    .get(k)
                    .zip(sampled.get(next))
                    .is_some_and(|(a, b)| a.last.1.dot(b.first.1) > (1e-3f64).det_cos() && (a.last.3 - b.first.3).len() <= SAME_RULING)
        })
        .collect();
    // Exact strips' far edges are their edges' images.
    let mut known: Vec<Option<CurveN<4>>> =
        sampled.iter().zip(&bases).map(|(s, base)| s.affine.as_ref().map(|m| mapped(base, |p| m.apply(p)))).collect();
    // The free strips that follow their rulings' ends, each on its own.
    let tol = if let Follow::Within(tol) = follow { tol } else { solidcore_ops::ruled_strip::far_tolerance(body.size(), d) };
    let reaches = reaches(&rulings_on(&bases, &sides, &field), &sampled, closed, d, tol)?;
    let mut follows = false;
    for (k, ((s, side), reach)) in sampled.iter().zip(&sides).zip(&reaches).enumerate() {
        let (Some(base), Some(top)) = (bases.get_mut(k), known.get_mut(k)) else { continue };
        // An exact strip that ends together with its neighbour isn't its edge's image any more.
        let ended = s.affine.is_some() && reach.met && !s.line(base);
        if ended {
            *top = None;
        } else if follow == Follow::Smoother || s.affine.is_some() || handles.get(k).is_some_and(Option::is_some) {
            continue;
        }
        let strip = match (followed(base, *side, &field, reach, if reach.met { 0.5 * tol } else { tol }), follow) {
            (Ok((_, _, false)), Follow::Within(_)) => {
                return Err(KernelError::Invalid(format!(
                    "the strip's far edge can't be made to follow its rulings within {tol} mm: try a shorter distance or a smaller angle"
                )));
            }
            (Err(e), Follow::Within(_)) => return Err(e),
            (Ok((base, top, _)), Follow::Within(_)) => Some((base, top)),
            (strip, _) => strip.ok().map(|(base, top, _)| (base, top)).filter(|(base, top)| folds(base, top) == Some(false)),
        };
        if let Some((halved, curve)) = strip {
            (*base, *top, follows) = (halved, Some(curve), true);
        }
    }
    // The rest, on handles or smoother, are solved together along the chain.
    let mut index = 0;
    let mut fars = Vec::with_capacity(n);
    for (k, ((ru, s), reach)) in rulings_on(&bases, &sides, &field).into_iter().zip(&sampled).zip(&reaches).enumerate() {
        let given = handles.get(k).cloned().flatten();
        if s.affine.is_some() && given.is_some() {
            return Err(KernelError::Invalid(format!("edge {} of the chain has an exact strip: it takes no far-curve handles", k + 1)));
        }
        if known.get(k).is_some_and(Option::is_some) {
            fars.push(None);
            continue;
        }
        let count = ru.base.ctrl.len();
        if given.as_ref().is_some_and(|g| g.len() + 2 != count) {
            return Err(KernelError::Invalid(format!("edge {} of the chain takes {} far-curve handles", k + 1, count.saturating_sub(2))));
        }
        let start = index;
        if given.is_none() {
            index += count.saturating_sub(2);
        }
        fars.push(Some(Far { rulings: ru, reach: *reach, given, index: start }));
    }
    let tops = far_curves(&fars, &known, &smooth, false)?;
    // A close strip that folds is refused, one on handles is its caller's, and one that follows
    // its rulings' ends is as wide as asked: the others are noted.
    let notes = if matches!(follow, Follow::Within(_)) {
        Vec::new()
    } else {
        let shaped = |k: usize| handles.get(k).is_some_and(Option::is_some) || known.get(k).is_some_and(Option::is_some);
        let rulings = rulings_on(&bases, &sides, &field);
        let left = rulings.iter().zip(&sampled).enumerate().filter(|(k, (_, s))| s.affine.is_some() || !shaped(*k));
        left.filter_map(|(_, (ru, s))| ru.note(s, eps)).collect()
    };
    let mut strips = Vec::with_capacity(n);
    let mut free = Vec::with_capacity(n);
    for (k, (s, reach)) in sampled.iter().zip(&reaches).enumerate() {
        let base = bases.get(k).cloned().ok_or_else(|| KernelError::Failed("ruled surface: an edge".into()))?;
        let top = known
            .get(k)
            .cloned()
            .flatten()
            .or_else(|| tops.get(k).cloned().flatten())
            .ok_or_else(|| KernelError::Failed("ruled surface: a far edge".into()))?;
        // A close strip (the law extension's) that folds over itself is refused: where its far
        // edge runs against its edge (or stands still), the rulings between have crossed and the
        // strip overlaps itself there (an arc's rulings leaning in past its axis, a curve's past
        // its centre of curvature). Far edge and edge share their parameter, so the kernel
        // compares their tangents at the same parameters ([`solidcore_ops::ruled_strip::strip_folds`]).
        if let Follow::Within(_) = follow {
            match folds(&base, &top) {
                None => return Err(KernelError::Invalid("a strip's edge can't be evaluated".into())),
                Some(true) => {
                    return Err(KernelError::Invalid(
                        "the strip would fold over itself (its rulings cross before they end): use a shorter distance or a smaller angle".into(),
                    ));
                }
                Some(false) => {}
            }
        }
        if matches!(s.affine, Some(Affine::Translate(_))) && turns_back(&base, s.first.3, eps * 1e3)? {
            return Err(KernelError::Invalid(
                "the strip would fold back over itself, however narrow: its edge turns round beside the direction the strip runs in. Use another direction".into(),
            ));
        }
        free.push(s.affine.is_none());
        strips.push(Strip::new(base, top, s, reach));
    }
    Ok(Plan { chain, closed, mode, eps, strips, free, follows, notes })
}

/// Whether the flat strip on `base` with all its rulings along `direction` lies on itself because
/// its edge turns back by more than `tol` ([`solidcore_ops::ruled_strip::turns_back`]).
fn turns_back(base: &CurveN<4>, direction: Vec3, tol: f64) -> Result<bool> {
    let turn = solidcore_ops::ruled_strip::turns_back(&base.knots, &base.ctrl, range(base), a3(direction), tol);
    turn.ok_or_else(|| KernelError::Invalid("a strip's edge can't be evaluated".into()))
}

/// Whether the strip between `base` and its far edge `top` folds over itself
/// ([`solidcore_ops::ruled_strip::strip_folds`]); `None` where one of them can't be evaluated.
fn folds(base: &CurveN<4>, top: &CurveN<4>) -> Option<bool> {
    solidcore_ops::ruled_strip::strip_folds(|f| Some((a3(point_tangent(base, f)?.1), a3(point_tangent(top, f)?.1))))
}

/// The free strip on `base` (beside `side`'s face) that follows its rulings' ends, those `reach` says: `base` with its spans halved (exact knot insertion, the same curve) until the far
/// curve fitted to those ends on its knots ([`far_curves`], close) passes within `tol` of them as
/// the kernel measures it ([`solidcore_ops::ruled_strip::strays`]); that far curve; and whether it
/// does. Not where [`solidcore_ops::ruled_strip::MAX_HALVINGS`] rounds, or [`MAX_FREE`] control
/// points, are too few, as beside a joint where the edge's curvature jumps: the far curve is then
/// the closest of the rounds, a small part of the strip's width off.
fn followed(
    base: &CurveN<4>,
    (face, forward, face_left): (&ExactSurface, bool, bool),
    field: &Field,
    reach: &Reach,
    tol: f64,
) -> Result<(CurveN<4>, CurveN<4>, bool)> {
    let fail = || KernelError::Failed("ruled surface: a far curve".into());
    let mut base = base.clone();
    let mut round = 0;
    loop {
        let far = [Some(Far { rulings: Rulings { base: &base, face, forward, face_left, field }, reach: *reach, given: None, index: 0 })];
        let top = far_curves(&far, &[None], &[false], true)?.pop().flatten().ok_or_else(fail)?;
        let ends = |f: f64| Some((a3(point(&top, f)?), a3(far.iter().flatten().next()?.end_at(f).ok()?)));
        let near = !solidcore_ops::ruled_strip::strays(tol, ends).ok_or_else(fail)?;
        if near || round >= solidcore_ops::ruled_strip::MAX_HALVINGS || 2 * base.ctrl.len() > MAX_FREE {
            return Ok((base, top, near));
        }
        base = halved(&base)?;
        round += 1;
    }
}

/// The unit normal of a face (its surface, used along its natural normal when `forward`) at its
/// surface's point nearest `p`.
fn normal_at(surface: &ExactSurface, forward: bool, p: Vec3) -> Option<Vec3> {
    let [u, v] = surface.project(p, None, f64::INFINITY)?;
    let (_, su, sv) = surface.derivs(u, v)?;
    let n = su.cross(sv).normalized()?;
    Some(if forward { n } else { n * -1.0 })
}

/// The edge `e` of `r` as a NURBS curve with homogeneous control points, run the way the chain
/// runs along it (`forward`), its parameter the curve's own (an arc's rational quadratic form,
/// one span per quarter turn or less).
fn base_curve(r: &Brep, e: usize, forward: bool) -> Result<CurveN<4>> {
    let edge = r.edges.get(e).ok_or_else(|| KernelError::Invalid("an edge reference".into()))?;
    // On the curve itself: a conic's angles (its NURBS form, if any, is parameterised otherwise).
    let [t0, t1] =
        solidcore_ops::label::edge_curve_interval(edge).ok_or_else(|| KernelError::Invalid("an edge's NURBS form cannot be evaluated".into()))?;
    let c = match &edge.curve {
        b::Curve::Line { start, end } => {
            let at = |t: f64| [start[0] + (end[0] - start[0]) * t, start[1] + (end[1] - start[1]) * t, start[2] + (end[2] - start[2]) * t, 1.0];
            CurveN { degree: 1, knots: vec![t0, t0, t1, t1], ctrl: vec![at(t0), at(t1)] }
        }
        b::Curve::Circle { frame, radius } => conic(frame, [*radius, *radius], [t0, t1]),
        b::Curve::Ellipse { frame, radii } => conic(frame, *radii, [t0, t1]),
        b::Curve::Polyline { points } => {
            let n = points.len();
            let mut knots = vec![0.0];
            knots.extend((0..n).map(|i| i as f64));
            knots.push(n.saturating_sub(1) as f64);
            CurveN { degree: 1, knots, ctrl: points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect() }
        }
        b::Curve::Spline { knots, points } => {
            CurveN { degree: degree(knots, points.len())?, knots: knots.clone(), ctrl: points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect() }
        }
        b::Curve::RationalSpline { knots, homogeneous } => {
            CurveN { degree: degree(knots, homogeneous.len())?, knots: knots.clone(), ctrl: homogeneous.clone() }
        }
        b::Curve::SurfaceIntersection { .. } => {
            return Err(KernelError::Invalid("not supported yet: a ruled surface on a traced intersection edge".into()));
        }
    };
    Ok(if forward { c } else { reversed(&c) })
}

/// A straight edge's NURBS (degree 1, one span: its two ends) as the cubic Bézier it also is,
/// by exact degree elevation (control points at thirds of the way, weights kept equal); any other
/// curve as it is.
fn cubic_if_straight(c: CurveN<4>) -> CurveN<4> {
    let ([p0, p1], [t0, t1]) = match (c.degree, c.ctrl.as_slice(), c.knots.as_slice()) {
        (1, [p0, p1], [a, _, _, z]) => ([*p0, *p1], [*a, *z]),
        _ => return c,
    };
    let mix = |s: f64| std::array::from_fn::<f64, 4, _>(|i| p0[i] * (1.0 - s) + p1[i] * s);
    CurveN { degree: 3, knots: vec![t0, t0, t0, t0, t1, t1, t1, t1], ctrl: vec![p0, mix(1.0 / 3.0), mix(2.0 / 3.0), p1] }
}

/// `c` without the joints it does not need: at each knot inside it that it repeats to its degree
/// (where a curve on its knots may turn a corner, [`solidcore_ops::curve_knots::joints`]), one
/// copy of the knot removed by the kernel, when its certified bound of the curve's move stays
/// within `tol` ([`solidcore_ops::curve_knots::remove_knot`]). Where `c` runs on smoothly the
/// removal is exact but for rounding: what is left is the same curve, and the curves on its
/// knots are those on `c`'s knots that have one tangent at that knot. One copy is all a corner
/// needs gone; the rest stay, and with them the far curve's freedom to follow the rulings' ends.
/// A real corner, a rational curve (whose bound the kernel does not certify yet) and a curve the
/// kernel refuses are left as they are.
fn without_smooth_joints(c: CurveN<4>, tol: f64) -> CurveN<4> {
    let Ok((mut curve, interval)) = spline_curve(&hpoints(&c), c.knots.clone()) else { return c };
    let Ok(joints) = solidcore_ops::curve_knots::joints(&curve, interval) else { return c };
    let mut removed = false;
    for t in joints {
        if let Ok((next, _)) = solidcore_ops::curve_knots::remove_knot(&curve, t, tol) {
            curve = next;
            removed = true;
        }
    }
    match curve {
        b::Curve::Spline { knots, points } if removed => {
            CurveN { degree: c.degree, knots, ctrl: points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect() }
        }
        _ => c,
    }
}

/// `c` with a knot inserted at the middle of each of its spans by the kernel
/// ([`solidcore_ops::curve_knots::halve_spans`]: the same curve, twice the spans), so a far curve
/// on its knots has twice the freedom.
fn halved(c: &CurveN<4>) -> Result<CurveN<4>> {
    let refining = |e: &dyn std::fmt::Display| KernelError::Failed(format!("ruled surface: refining an edge: {e}"));
    let (curve, _) = spline_curve(&hpoints(c), c.knots.clone())?;
    match solidcore_ops::curve_knots::halve_spans(&curve).map_err(|e| refining(&e))? {
        b::Curve::Spline { knots, points } => Ok(CurveN { degree: c.degree, knots, ctrl: points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect() }),
        b::Curve::RationalSpline { knots, homogeneous } => Ok(CurveN { degree: c.degree, knots, ctrl: homogeneous }),
        _ => Err(refining(&"not a spline")),
    }
}

/// `c` with its spans halved as often as makes it `count` control points; `None` where no number of
/// halvings [`followed`] takes does.
fn halved_to(c: &CurveN<4>, count: usize) -> Option<CurveN<4>> {
    let mut c = c.clone();
    for _ in 0..solidcore_ops::ruled_strip::MAX_HALVINGS {
        if c.ctrl.len() >= count {
            break;
        }
        c = halved(&c).ok()?;
    }
    (c.ctrl.len() == count).then_some(c)
}

fn degree(knots: &[f64], n: usize) -> Result<usize> {
    knots.len().checked_sub(n + 1).filter(|d| *d >= 1).ok_or_else(|| KernelError::Invalid("a spline's knots".into()))
}

/// The arc of a circle or ellipse (its frame and radii) from angle `t0` to `t1` as a rational
/// quadratic on [t0, t1]: the same points, not the same parameterisation.
fn conic(frame: &b::Frame, radii: [f64; 2], [t0, t1]: [f64; 2]) -> CurveN<4> {
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let (o, x, y) = (v(frame.origin), v(frame.x_axis), v(frame.y_axis));
    let m = ((t1 - t0) / std::f64::consts::FRAC_PI_2 - 1e-9).ceil().max(1.0) as usize;
    let step = (t1 - t0) / m as f64;
    let w = (step / 2.0).det_cos();
    let at = |a: f64, s: f64| o + x * (radii[0] * a.det_cos() * s) + y * (radii[1] * a.det_sin() * s);
    let h = |p: Vec3, w: f64| [p.x * w, p.y * w, p.z * w, w];
    let (mut ctrl, mut knots) = (vec![h(at(t0, 1.0), 1.0)], vec![t0; 3]);
    for j in 0..m {
        let a0 = t0 + step * j as f64;
        ctrl.push(h(at(a0 + step / 2.0, 1.0 / w), w));
        ctrl.push(h(at(a0 + step, 1.0), 1.0));
        let u = t0 + step * (j + 1) as f64;
        if j + 1 < m {
            knots.extend([u, u]);
        } else {
            knots.extend([t1; 3]);
        }
    }
    CurveN { degree: 2, knots, ctrl }
}

/// `c` run the other way: the same points, its parameter t taken to (first + last knot) − t.
fn reversed(c: &CurveN<4>) -> CurveN<4> {
    let (a, z) = (c.knots.first().copied().unwrap_or(0.0), c.knots.last().copied().unwrap_or(1.0));
    CurveN { degree: c.degree, knots: c.knots.iter().rev().map(|k| a + z - k).collect(), ctrl: c.ctrl.iter().rev().copied().collect() }
}

/// A curve's parameter range.
fn range(c: &CurveN<4>) -> [f64; 2] {
    [c.knots.get(c.degree).copied().unwrap_or(0.0), c.knots.get(c.ctrl.len()).copied().unwrap_or(1.0)]
}

/// The point `f` (0…1) of the way along a curve's parameter range.
fn point(c: &CurveN<4>, f: f64) -> Option<Vec3> {
    point_tangent(c, f).map(|(p, _)| p)
}

/// The point `f` of the way along a curve's range and its derivative there (by the parameter).
fn point_tangent(c: &CurveN<4>, f: f64) -> Option<(Vec3, Vec3)> {
    let [t0, t1] = range(c);
    let ([x, y, z, w], [dx, dy, dz, dw]) = c.eval(t0 + (t1 - t0) * f)?;
    if !(w.abs() > 1e-300) {
        return None;
    }
    let p = Vec3::new(x / w, y / w, z / w);
    Some((p, (Vec3::new(dx, dy, dz) - p * dw) * (1.0 / w)))
}

/// `c` with its control points (Cartesian) moved by `f`, its weights kept: the exact image of the
/// curve under an affine `f`.
fn mapped(c: &CurveN<4>, f: impl Fn(Vec3) -> Vec3) -> CurveN<4> {
    let ctrl = c
        .ctrl
        .iter()
        .map(|h| {
            let q = f(Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]));
            [q.x * h[3], q.y * h[3], q.z * h[3], h[3]]
        })
        .collect();
    CurveN { degree: c.degree, knots: c.knots.clone(), ctrl }
}

/// A point or vector as the array solidcore's ops take.
fn a3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn hpoints(c: &CurveN<4>) -> Vec<HPoint> {
    c.ctrl.iter().map(|h| HPoint { x: h[0], y: h[1], z: h[2], w: h[3] }).collect()
}

/// A point of an edge with the rulings read there: the point, the edge's unit tangent (chain
/// direction), the face's normal and the unit ruling.
type Reading = (Vec3, Vec3, Vec3, Vec3);

/// How the rulings are read along one chain edge: its NURBS, the face beside it (its surface,
/// whether it is used along its natural normal, whether it lies left of the edge) and the field.
struct Rulings<'a> {
    base: &'a CurveN<4>,
    face: &'a ExactSurface,
    forward: bool,
    face_left: bool,
    field: &'a Field,
}

impl Rulings<'_> {
    /// The reading a fraction `f` of the way along the edge's parameter.
    fn at(&self, f: f64) -> Result<Reading> {
        let (p, der) = point_tangent(self.base, f).ok_or_else(|| KernelError::Invalid("a picked edge can't be evaluated".into()))?;
        let tan = der.normalized().ok_or_else(|| KernelError::Invalid("a picked edge has a point with no direction".into()))?;
        let n = normal_at(self.face, self.forward, p)
            .ok_or_else(|| KernelError::Invalid("the face beside an edge has a point with no normal there: not supported yet".into()))?;
        let out = if self.face_left { tan.cross(n) } else { n.cross(tan) };
        let out = out.normalized().ok_or_else(|| KernelError::Invalid("the face beside an edge runs along it".into()))?;
        Ok((p, tan, n, self.field.ruling(tan, n, out)?))
    }

    /// Where the ruling at a fraction `f` of the way along the edge ends.
    fn end_at(&self, f: f64) -> Result<Vec3> {
        let (p, _, _, r) = self.at(f)?;
        Ok(p + r * self.field.distance)
    }
}

/// How much wider than its edge's tightest bend, in parts of it, a strip is before it is said to
/// fold: one exactly as wide ends in a point, and the bend is measured by differences.
const FOLD_ROOM: f64 = 1e-6;
/// Points along an edge, about, where a flat strip's outline is taken to see whether it crosses
/// itself, and the fewest and most in one span.
const OUTLINE_POINTS: usize = 256;
const OUTLINE_PER_SPAN: [usize; 2] = [4, 32];

impl Rulings<'_> {
    /// What to say of the strip on this edge, as its rulings have it and whatever far curve it is
    /// built to: that it folds ([`solidcore_ops::ruled_strip::fold_limit`]), or, a flat one, that
    /// it runs into itself ([`solidcore_ops::ruled_strip::flat_strip_crosses`]). Nothing where the
    /// rulings can't be read.
    fn note(&self, sampled: &Sampled, eps: f64) -> Option<RuledNote> {
        let d = self.field.distance;
        let [t0, t1] = range(self.base);
        let part = |t: f64| ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
        let spans: Vec<(f64, f64)> = self.base.knots.windows(2).filter(|w| w[1] > w[0] && w[0] >= t0 && w[1] <= t1).map(|w| (w[0], w[1])).collect();
        let along = |t: f64| Some(a3(point_tangent(self.base, part(t))?.1));
        // Rulings all one way are the first one: where the edge runs along them they can't be read
        // (at 90 degrees on an arc from 0 to 120, along x), and the strip turns back just there.
        let one_way = matches!(sampled.affine, Some(Affine::Translate(_))).then_some(sampled.first.3);
        let ruling = |t: f64| Some(a3(one_way.or_else(|| self.at(part(t)).ok().map(|r| r.3))?));
        let (up_to, t) = solidcore_ops::ruled_strip::fold_limit(&spans, along, ruling)?;
        if d > up_to * (1.0 + FOLD_ROOM) {
            return Some(RuledNote::Folds { at: point(self.base, part(t))?, up_to });
        }
        if !sampled.planar || spans.is_empty() {
            return None;
        }
        let [fewest, most] = OUTLINE_PER_SPAN;
        let per_span = (OUTLINE_POINTS / spans.len()).clamp(fewest, most);
        let params = spans.iter().flat_map(|&(a, z)| (0..per_span).map(move |i| a + (z - a) * i as f64 / per_span as f64)).chain([t1]);
        let (edge, across_edge): (Vec<_>, Vec<_>) =
            params.map(|t| Some((a3(point(self.base, part(t))?), ruling(t)?))).collect::<Option<Vec<_>>>()?.into_iter().unzip();
        let (_, along, _, across) = sampled.first;
        solidcore_ops::ruled_strip::flat_strip_crosses(&edge, &across_edge, d, a3(along), a3(across), eps)
            .then(|| point(self.base, 0.5))
            .flatten()
            .map(|at| RuledNote::CrossesItself { at })
    }
}

/// What reading the rulings along an edge found: the first and last readings, whether the edge
/// and the rulings' ends lie in one plane, and the affine map the rulings make of the edge, if
/// any (the strip is then exact: its far edge is the edge's image).
struct Sampled {
    first: Reading,
    last: Reading,
    planar: bool,
    affine: Option<Affine>,
}

impl Sampled {
    fn of(rulings: &Rulings, eps: f64) -> Result<Sampled> {
        let d = rulings.field.distance;
        let samples: Vec<Reading> = (0..SAMPLES).map(|k| rulings.at(k as f64 / (SAMPLES - 1) as f64)).collect::<Result<_>>()?;
        let (Some(first), Some(last)) = (samples.first().copied(), samples.last().copied()) else {
            return Err(KernelError::Failed("ruled surface: samples".into()));
        };
        let tops: Vec<Vec3> = samples.iter().map(|(p, _, _, r)| *p + *r * d).collect();
        // A plane through the edge and its rulings, when everything lies in one.
        let plane_normal = first.1.cross(first.3).normalized();
        let planar =
            plane_normal.is_some_and(|nn| samples.iter().map(|s| s.0).chain(tops.iter().copied()).all(|q| (q - first.0).dot(nn).abs() <= eps));
        Ok(Sampled { first, last, planar, affine: affine(&samples, d, eps) })
    }

    /// Whether the strip on `base` is the plane under a straight edge.
    fn line(&self, base: &CurveN<4>) -> bool {
        self.planar && self.affine.is_some() && base.degree == 1 && base.ctrl.len() == 2
    }

    /// Where the first and the last ruling end, `d` long: the far corners of the strip.
    fn corners(&self, d: f64) -> [Vec3; 2] {
        [self.first, self.last].map(|(p, _, _, r)| p + r * d)
    }
}

// ---- The far curve of a strip whose rulings turn freely ----------------------------------------
//
// Rulings that turn along a free-form edge end on an offset curve, which has no exact NURBS form.
// Such a strip's far edge is a curve this module defines instead, and the strip is exactly the
// ruled surface between the edge and it: a B-spline on the edge's own degree, knots and weights
// (less the joints the edge does not need, [`without_smooth_joints`]; a straight edge's taken as
// its cubic, `cubic_if_straight`; only its control points are free), from the strip's start corner to its end corner (where the
// rulings at the edge's ends reach). Its interior control points are given (the doc's handles)
// or, by default, fitted to the rulings' ends alone, on the edge's spans halved until the curve
// passes within a tolerance of them ([`followed`]).
//
// A strip that would fold over itself that way (its rulings cross before they end: the edge bends
// tighter than the strip is wide) gets a smoother curve, which keeps clear of the fold and in
// return strays from the rulings' ends: the least-squares solution of these weighted terms, the
// construction's parameters. The fairness and end tangents pull the far curve itself straight, by
// as much however narrow the strip is, so a strip that can follow its rulings is never given them
// (#40675: a strip 0.001 wide off a wavy edge came out 2.9 mm off).
// - closeness [`W_CLOSE`]: at each Greville abscissa of the edge, the curve on the ruling's end;
// - fairness [`W_FAIR`]: the integral of the squared second derivative by the edge's arc length,
//   made dimensionless by the edge's length;
// - end tangents [`W_TANGENT`]: each end leaving along the chord to the curve's other end
//   ([`end_directions`]);
// - joints [`W_JOIN`]: at a joint where the chain runs on smoothly and the strips share their
//   side, the first and second derivatives (by the edges' arc length) the same on both sides, in
//   one solve along the chain: the neighbour's far edge is matched in tangent and curvature.

/// Weight of the curve passing the rulings' ends.
const W_CLOSE: f64 = 1.0;
/// Weight of the fairness (bending) term.
const W_FAIR: f64 = 1e-2;
/// Weight of each end leaving along the chord.
const W_TANGENT: f64 = 1e-2;
/// Weight of matching a smooth neighbour's tangent and curvature at a shared joint.
const W_JOIN: f64 = 1e3;
/// Fairness samples per knot span.
const FAIR_PER_SPAN: usize = 4;
/// Most free control points one solve takes (a dense system).
const MAX_FREE: usize = 1200;

/// Where each end of a far curve from `a` to `b` starts leaving: along the chord to its other end
/// (a unit direction at each end, the way the curve runs).
fn end_directions(a: Vec3, b: Vec3) -> Option<(Vec3, Vec3)> {
    let chord = (b - a).normalized()?;
    Some((chord, chord))
}

/// The rational basis of a curve with `c`'s knots and weights at `t`, and its first two
/// derivatives: the coefficients of each control point in the curve's point, first and second
/// derivative there (by its parameter), as (control point index, [R, R', R'']).
fn rational_basis(c: &CurveN<4>, t: f64) -> Option<Vec<(usize, [f64; 3])>> {
    let [t0, t1] = range(c);
    let (first, n) = solidcraft_geom::bspline::basis_derivatives(&c.knots, c.degree, c.ctrl.len(), t.clamp(t0, t1), 2)?;
    let w: Vec<f64> = (0..=c.degree).map(|j| c.ctrl.get(first + j).map_or(1.0, |h| h[3])).collect();
    let nd = |j: usize, k: usize| n.get(j).and_then(|d| d.get(k)).copied().unwrap_or(0.0);
    let weight = |k: usize| (0..=c.degree).map(|j| nd(j, k) * w[j]).sum::<f64>();
    let (w0, w1, w2) = (weight(0), weight(1), weight(2));
    if !(w0.abs() > 1e-300) {
        return None;
    }
    Some(
        (0..=c.degree)
            .map(|j| {
                let r = nd(j, 0) * w[j] / w0;
                let r1 = (nd(j, 1) * w[j] - r * w1) / w0;
                let r2 = (nd(j, 2) * w[j] - 2.0 * r1 * w1 - r * w2) / w0;
                (first + j, [r, r1, r2])
            })
            .collect(),
    )
}

/// One strip's far curve in the solve: its edge's NURBS and readings, its reach, and its interior
/// control points: given (fixed) or unknowns starting at `index` in the solve's vector.
struct Far<'a> {
    rulings: Rulings<'a>,
    reach: Reach,
    given: Option<Vec<Vec3>>,
    index: usize,
}

impl Far<'_> {
    fn count(&self) -> usize {
        self.rulings.base.ctrl.len()
    }

    /// Control point `i` as an unknown's index, or its fixed position.
    fn slot(&self, i: usize) -> Result<std::result::Result<usize, Vec3>> {
        let n = self.count();
        Ok(if i == 0 {
            Err(self.reach.ends[0])
        } else if i + 1 == n {
            Err(self.reach.ends[1])
        } else if let Some(g) = &self.given {
            Err(*g.get(i - 1).ok_or_else(|| KernelError::Invalid("a ruled surface's far-curve handles are fewer than its control points".into()))?)
        } else {
            Ok(self.index + i - 1)
        })
    }

    /// Where the far curve should be a fraction `f` of its way.
    fn end_at(&self, f: f64) -> Result<Vec3> {
        self.rulings.end_at(self.reach.along(f))
    }

    /// The edge's speed (by its parameter) a fraction `f` of the way along.
    fn speed(&self, f: f64) -> f64 {
        point_tangent(self.rulings.base, f).map_or(1.0, |(_, d)| d.len().max(1e-12))
    }

    fn param(&self, f: f64) -> f64 {
        let [t0, t1] = range(self.rulings.base);
        t0 + (t1 - t0) * f
    }
}

/// A least-squares system over `m` unknown points: the normal equations, built row by row.
struct Normal {
    m: usize,
    a: Vec<f64>,
    b: Vec<[f64; 3]>,
}

impl Normal {
    fn new(m: usize) -> Normal {
        Normal { m, a: vec![0.0; m * m], b: vec![[0.0; 3]; m] }
    }

    /// The row `Σ coefficient × point = target`, with weight `w` (its residual squared, times w):
    /// fixed points move to the target's side.
    fn row(&mut self, terms: &[(std::result::Result<usize, Vec3>, f64)], target: Vec3, w: f64) {
        let mut rhs = target;
        let mut unknown: Vec<(usize, f64)> = Vec::with_capacity(terms.len());
        for (slot, c) in terms {
            match slot {
                Ok(i) => unknown.push((*i, *c)),
                Err(p) => rhs -= *p * *c,
            }
        }
        for &(i, ci) in &unknown {
            for &(j, cj) in &unknown {
                if let Some(x) = self.a.get_mut(i * self.m + j) {
                    *x += w * ci * cj;
                }
            }
            if let Some(x) = self.b.get_mut(i) {
                x[0] += w * ci * rhs.x;
                x[1] += w * ci * rhs.y;
                x[2] += w * ci * rhs.z;
            }
        }
    }

    /// The unknowns (Gaussian elimination with partial pivoting).
    fn solve(mut self) -> Result<Vec<Vec3>> {
        let m = self.m;
        let fail = || KernelError::Failed("ruled surface: the far curve's system is singular".into());
        for c in 0..m {
            let pivot = (c..m).max_by(|&i, &j| self.a[i * m + c].abs().total_cmp(&self.a[j * m + c].abs())).ok_or_else(fail)?;
            if !(self.a[pivot * m + c].abs() > 1e-300) {
                return Err(fail());
            }
            if pivot != c {
                for k in 0..m {
                    self.a.swap(c * m + k, pivot * m + k);
                }
                self.b.swap(c, pivot);
            }
            let d = self.a[c * m + c];
            for r in c + 1..m {
                let f = self.a[r * m + c] / d;
                if f == 0.0 {
                    continue;
                }
                for k in c..m {
                    self.a[r * m + k] -= f * self.a[c * m + k];
                }
                let bc = self.b[c];
                for (x, y) in self.b[r].iter_mut().zip(bc) {
                    *x -= f * y;
                }
            }
        }
        let mut x = vec![[0.0; 3]; m];
        for r in (0..m).rev() {
            let mut s = self.b[r];
            for (k, xk) in x.iter().enumerate().skip(r + 1) {
                for (sv, xv) in s.iter_mut().zip(xk) {
                    *sv -= self.a[r * m + k] * xv;
                }
            }
            x[r] = s.map(|v| v / self.a[r * m + r]);
        }
        x.into_iter().map(|[a, b, c]| Vec3::new(a, b, c)).map(|p| if p.is_finite() { Ok(p) } else { Err(fail()) }).collect()
    }
}

/// The far curves of the chain's free strips (`None` for an exact strip, whose far edge is its
/// edge's image), solved together along the chain (see the notes above): `fars[k]` the free
/// strip on chain edge k; `smooth[k]` whether the chain runs on smoothly with shared sides from
/// edge k to the next (round a closed chain, the last to the first); `exact[k]` the far edge of a
/// strip solved already (an exact one, or one that follows its rulings), matched by its free
/// neighbours.
///
/// With `close` ([`followed`]) each far curve instead
/// follows its rulings' ends as closely as its edge's spline space allows: from corner to corner,
/// its interior control points the least-squares fit of the rulings' ends at the Greville
/// abscissae and at [`CLOSE_PER_SPAN`] parameters in each span, with no bending, end-tangent or
/// joint terms. With spans enough ([`followed`] halves them) it runs as near the ends as asked.
fn far_curves(fars: &[Option<Far>], exact: &[Option<CurveN<4>>], smooth: &[bool], close: bool) -> Result<Vec<Option<CurveN<4>>>> {
    let m = fars.iter().flatten().filter(|f| f.given.is_none()).map(|f| f.count().saturating_sub(2)).sum::<usize>();
    if m > MAX_FREE {
        return Err(KernelError::TooLarge(format!("a ruled surface's free far curves have more than {MAX_FREE} control points")));
    }
    let mut sys = Normal::new(m);
    let n = fars.len();
    for far in fars.iter().flatten() {
        let c = far.rulings.base;
        let count = far.count();
        let length = (0..32).filter_map(|k| Some(point(c, k as f64 / 32.0)?.dist(point(c, (k + 1) as f64 / 32.0)?))).sum::<f64>().max(1e-12);
        let terms = |t: f64, k: usize, scale: f64| -> Result<Vec<(std::result::Result<usize, Vec3>, f64)>> {
            rational_basis(c, t)
                .ok_or_else(|| KernelError::Failed("ruled surface: the far curve's basis".into()))?
                .into_iter()
                .map(|(i, r)| Ok((far.slot(i)?, r[k] * scale)))
                .collect()
        };
        let [t0, t1] = range(c);
        // Closeness at the Greville abscissae.
        for i in 0..count {
            let g = c.knots.iter().skip(i + 1).take(c.degree).sum::<f64>() / c.degree.max(1) as f64;
            let f = ((g - t0) / (t1 - t0)).clamp(0.0, 1.0);
            sys.row(&terms(g, 0, 1.0)?, far.end_at(f)?, W_CLOSE);
        }
        let spans: Vec<(f64, f64)> = c.knots.windows(2).filter(|w| w[1] > w[0] && w[0] >= t0 && w[1] <= t1).map(|w| (w[0], w[1])).collect();
        if close {
            // Closeness inside each span too, and nothing else.
            for (a, z) in spans {
                for q in 0..CLOSE_PER_SPAN {
                    let t = a + (z - a) * (q as f64 + 0.5) / CLOSE_PER_SPAN as f64;
                    sys.row(&terms(t, 0, 1.0)?, far.end_at(((t - t0) / (t1 - t0)).clamp(0.0, 1.0))?, W_CLOSE);
                }
            }
            continue;
        }
        // Fairness: |F''|² by arc length, over each span, times length³ (dimensionless).
        for (a, z) in spans {
            for q in 0..FAIR_PER_SPAN {
                let t = a + (z - a) * (q as f64 + 0.5) / FAIR_PER_SPAN as f64;
                let f = (t - t0) / (t1 - t0);
                let s = far.speed(f);
                let w = W_FAIR * length.det_powi(3) * s * (z - a) / FAIR_PER_SPAN as f64;
                sys.row(&terms(t, 2, 1.0 / (s * s))?, Vec3::ZERO, w);
            }
        }
        // Each end leaving along the chord, at the edge's speed there.
        if let Some((d0, d1)) = end_directions(far.reach.ends[0], far.reach.ends[1]) {
            let (s0, s1) = (far.speed(0.0), far.speed(1.0));
            let reach = far.reach.ends[0].dist(far.reach.ends[1]) / length;
            sys.row(&terms(t0, 1, 1.0)?, d0 * (s0 * reach), W_TANGENT * length * length);
            sys.row(&terms(t1, 1, 1.0)?, d1 * (s1 * reach), W_TANGENT * length * length);
        }
    }
    // Joints: the first and second derivatives by arc length agree across a smooth shared joint.
    for k in 0..n {
        if close || !smooth.get(k).copied().unwrap_or(false) {
            continue;
        }
        let next = (k + 1) % n;
        let (left, right) = (fars.get(k).and_then(Option::as_ref), fars.get(next).and_then(Option::as_ref));
        if left.is_none() && right.is_none() {
            continue;
        }
        for order in 1..=2usize {
            let mut row: Vec<(std::result::Result<usize, Vec3>, f64)> = Vec::new();
            let mut target = Vec3::ZERO;
            // The left side at its end (+), the right side at its start (−).
            for (side, sign) in [(k, 1.0), (next, -1.0)] {
                let at_end = sign > 0.0;
                match (fars.get(side).and_then(Option::as_ref), exact.get(side).and_then(Option::as_ref)) {
                    (Some(far), _) => {
                        let f = if at_end { 1.0 } else { 0.0 };
                        let scale = sign / far.speed(f).det_powi(order as i32);
                        let basis =
                            rational_basis(far.rulings.base, far.param(f)).ok_or_else(|| KernelError::Failed("ruled surface: a joint".into()))?;
                        for (i, r) in basis {
                            row.push((far.slot(i)?, r[order] * scale));
                        }
                    }
                    (None, Some(top)) => {
                        let f = if at_end { 1.0 } else { 0.0 };
                        let [t0, t1] = range(top);
                        let t = t0 + (t1 - t0) * f;
                        let basis = rational_basis(top, t).ok_or_else(|| KernelError::Failed("ruled surface: a joint".into()))?;
                        let speed = point_tangent(top, f).map_or(1.0, |(_, d)| d.len().max(1e-12));
                        let mut known = Vec3::ZERO;
                        for (i, r) in basis {
                            let h = top.ctrl.get(i).copied().unwrap_or([0.0, 0.0, 0.0, 1.0]);
                            known += Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]) * r[order];
                        }
                        target -= known * (sign / speed.det_powi(order as i32));
                    }
                    (None, None) => {}
                }
            }
            sys.row(&row, target, W_JOIN);
        }
    }
    let x = if m == 0 { Vec::new() } else { sys.solve()? };
    fars.iter()
        .map(|far| {
            let Some(far) = far else { return Ok(None) };
            let pts = (0..far.count())
                .map(|i| match far.slot(i)? {
                    Ok(j) => x.get(j).copied().ok_or_else(|| KernelError::Failed("ruled surface: the far curve".into())),
                    Err(p) => Ok(p),
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(Some(with_points(far.rulings.base, &pts)))
        })
        .collect()
}

/// Samples per knot span where [`far_curves`] fits a close far curve.
const CLOSE_PER_SPAN: usize = 6;

/// `c` with the control points `pts` (Cartesian), its knots and weights kept.
fn with_points(c: &CurveN<4>, pts: &[Vec3]) -> CurveN<4> {
    let ctrl = pts.iter().zip(&c.ctrl).map(|(p, h)| [p.x * h[3], p.y * h[3], p.z * h[3], h[3]]).collect();
    CurveN { degree: c.degree, knots: c.knots.clone(), ctrl }
}

/// How the rulings are set at a point of an edge.
struct Field {
    mode: RuledMode,
    flip: bool,
    distance: f64,
}

impl Field {
    /// The unit ruling at a point where the edge runs along `t` (unit, chain direction), the
    /// face's normal is `n` and `out` (unit) points away from the face, square to the edge.
    fn ruling(&self, t: Vec3, n: Vec3, out: Vec3) -> Result<Vec3> {
        let dir = match self.mode {
            RuledMode::Normal => n,
            RuledMode::Tangent => out,
            RuledMode::Angle { angle, reference } => {
                let r = reference.unwrap_or(n);
                let r = (r - t * r.dot(t)).normalized().ok_or_else(|| KernelError::Invalid("the reference direction runs along an edge".into()))?;
                // Square to the reference and the edge, turned away from the face.
                let mut w = t.cross(r);
                if w.dot(out + n) < 0.0 {
                    w = w * -1.0;
                }
                r * angle.det_cos() + w * angle.det_sin()
            }
            RuledMode::Direction(v) => v,
        };
        let dir = if self.flip { dir * -1.0 } else { dir };
        if dir.cross(t).len() < 1e-6 {
            return Err(KernelError::Invalid("the strip would run along an edge: pick another direction".into()));
        }
        Ok(dir)
    }
}

/// One end of a strip, in the chain's direction.
#[derive(Clone, Copy)]
struct End {
    /// The edge's end point, the unit ruling there and where the ruling ends.
    at: Vec3,
    ruling: Vec3,
    top: Vec3,
    /// The unit tangent of the edge, that of the strip's far edge, and the face's normal there.
    along: Vec3,
    tangent: Vec3,
    normal: Vec3,
}

/// What a strip's surface is.
enum Kind {
    /// The plane through a point spanned by the edge's direction and the ruling (normal t × r).
    Plane { o: Vec3, t: Vec3, r: Vec3 },
    /// The ruled NURBS surface from the base curve (v = 0) to its image, the top (v = 1), on
    /// their shared knots and weights.
    Ruled,
}

/// The strip on one edge.
struct Strip {
    /// The edge as a NURBS curve run along the chain.
    base: CurveN<4>,
    /// The far edge's curve (from the start's ruling end to the end's): the base's image.
    top: CurveN<4>,
    kind: Kind,
    /// A plane through a straight edge: its far edge is the line between its corners.
    line: bool,
    /// The strip lies in a plane.
    planar: bool,
    /// The axis (a point on it, its direction) of a strip that is a piece of a cone: the edge an
    /// arc, its rulings keeping their angle to the arc's axis, leaning in or out.
    cone: Option<(Vec3, Vec3)>,
    start: End,
    end: End,
}

impl Strip {
    /// The strip on `base` from its far curve `top` (on the base's knots and weights), as `sampled`
    /// read the rulings along it and `reach` says where that curve ends.
    fn new(base: CurveN<4>, top: CurveN<4>, sampled: &Sampled, reach: &Reach) -> Strip {
        let (first, last) = (sampled.first, sampled.last);
        let kind = if sampled.planar { Kind::Plane { o: first.0, t: first.1, r: first.3 } } else { Kind::Ruled };
        let line = sampled.line(&base);
        let tangent = |f: f64| point_tangent(&top, f).and_then(|(_, t)| t.normalized()).unwrap_or(first.1);
        let end = |(p, t, n, r): Reading, top: Vec3, tan: Vec3| End { at: p, ruling: r, top, along: t, tangent: tan, normal: n };
        let cone = match sampled.affine {
            Some(Affine::Radial { c, a, scale, .. }) if !sampled.planar && !reach.met && (scale - 1.0).abs() > 1e-12 => Some((c, a)),
            _ => None,
        };
        let [from, to] = reach.ends;
        Strip { start: end(first, from, tangent(0.0)), end: end(last, to, tangent(1.0)), base, top, kind, line, planar: sampled.planar, cone }
    }

    /// The strip's face on its own: the base edge, up the end side (`up_end`, points from the
    /// edge's end to `top_end`), back along the far edge, down the start side (`up_start`, from
    /// the edge's start to `top_start`).
    fn face(&self, up_start: &[Vec3], up_end: &[Vec3], top_start: Vec3, top_end: Vec3, tolerance: f64) -> Result<Brep> {
        // A piece of a cone between straight rulings is the ruling at the start turned about the
        // cone's axis through the arc's angle, by SMLib's revolve: a cone face, as a cone, where
        // the ruled B-spline between the arc and its image is the same surface on no analytic.
        if let (Some((c, axis)), [_, _], [_, _]) = (self.cone, up_start, up_end)
            && let Some(f) = self.revolved(c, axis, top_start)?
        {
            return Ok(f);
        }
        let fail = || KernelError::Failed("ruled surface: a strip".into());
        let mut parts = Parts { tolerance, ..Parts::default() };
        let vertex = |p: Vec3, parts: &mut Parts| -> Result<u32> {
            let i = u32::try_from(parts.vertices.len()).map_err(|_| fail())?;
            parts.vertices.push(b::Vertex { point: [p.x, p.y, p.z], tolerance });
            Ok(i)
        };
        let [u0, u1] = range(&self.base);
        // The loop's corners and the curves between them, counter-clockwise about the strip's
        // natural normal (t × r).
        let (bs, be) = (point(&self.base, 0.0).ok_or_else(fail)?, point(&self.base, 1.0).ok_or_else(fail)?);
        let corners: Vec<u32> = [bs, be].into_iter().map(|p| vertex(p, &mut parts)).collect::<Result<_>>()?;
        let (base, base_iv) = spline_curve(&hpoints(&self.base), self.base.knots.clone())?;
        let mut uses: Vec<(b::Curve, [f64; 2], [u32; 2], bool, Option<Curve2Pair>)> = Vec::new();
        let ruled = matches!(self.kind, Kind::Ruled);
        uses.push((base, base_iv, [corners[0], corners[1]], true, ruled.then_some(([u0, 0.0], [u1, 0.0]))));
        let chain_up = |pts: &[Vec3], from: u32, u: f64, parts: &mut Parts, uses: &mut Vec<_>| -> Result<u32> {
            let mut at = from;
            for w in pts.windows(2) {
                let next = vertex(w[1], parts)?;
                let pc = ruled.then_some(([u, 0.0], [u, 1.0]));
                uses.push((b::Curve::Line { start: [w[0].x, w[0].y, w[0].z], end: [w[1].x, w[1].y, w[1].z] }, [0.0, 1.0], [at, next], true, pc));
                at = next;
            }
            Ok(at)
        };
        let end_top = chain_up(up_end, corners[1], u1, &mut parts, &mut uses)?;
        // Down the start side, made from the bottom up and walked backwards.
        let mut start_side = Vec::new();
        let start_top = chain_up(up_start, corners[0], u0, &mut parts, &mut start_side)?;
        let (top, top_iv) = if self.line {
            (b::Curve::Line { start: [top_start.x, top_start.y, top_start.z], end: [top_end.x, top_end.y, top_end.z] }, [0.0, 1.0])
        } else {
            spline_curve(&hpoints(&self.top), self.top.knots.clone())?
        };
        uses.push((top, top_iv, [start_top, end_top], false, ruled.then_some(([u0, 1.0], [u1, 1.0]))));
        for (curve, iv, ends, _, pc) in start_side.into_iter().rev() {
            uses.push((curve, iv, ends, false, pc));
        }
        let surface = match self.kind {
            Kind::Plane { o, t, r } => b::Surface::PlaneThrough {
                origin: [o.x, o.y, o.z],
                u_point: [o.x + t.x, o.y + t.y, o.z + t.z],
                v_point: [o.x + r.x, o.y + r.y, o.z + r.z],
            },
            Kind::Ruled => {
                let mut ctrl = hpoints(&self.base);
                ctrl.extend(hpoints(&self.top));
                // u along the edge (fastest), v across: the base row, then the top row.
                spline_surface(
                    &NurbsSurface::from_homogeneous([self.base.degree, 1], [self.base.knots.clone(), vec![0.0, 0.0, 1.0, 1.0]], ctrl)
                        .map_err(|e| KernelError::Failed(format!("ruled surface: {e}")))?,
                )
            }
        };
        face_of(parts, surface, uses)
    }

    /// [`Strip::face`] of a strip on a cone (`c`, `axis` its axis) bounded by straight rulings:
    /// the start's ruling (from the edge's start to `top_start`) turned through the arc's angle,
    /// right-handed about `axis` the way the edge runs; `None` where the edge's turn can't be read.
    fn revolved(&self, c: Vec3, axis: Vec3, top_start: Vec3) -> Result<Option<Brep>> {
        let (Some(bs), Some(be), Some((pm, _))) = (point(&self.base, 0.0), point(&self.base, 1.0), point_tangent(&self.base, 0.5)) else {
            return Ok(None);
        };
        let flat = |p: Vec3| {
            let q = p - c;
            q - axis * q.dot(axis)
        };
        let angle_to = |p: Vec3| {
            let (a, b) = (flat(bs), flat(p));
            a.cross(b).dot(axis).det_atan2(a.dot(b))
        };
        // The turn to the end, the way the edge runs (through its middle); a closed arc is a turn.
        let half = angle_to(pm);
        let mut turn = angle_to(be);
        if bs.dist(be) <= 1e-9 * (1.0 + flat(bs).len()) {
            turn = std::f64::consts::TAU.copysign(half);
        } else if half > 0.0 && turn < 0.0 {
            turn += std::f64::consts::TAU;
        } else if half < 0.0 && turn > 0.0 {
            turn -= std::f64::consts::TAU;
        }
        let side = top_start - bs;
        let Some(x) = side.normalized() else { return Ok(None) };
        let Some(y) = (flat(bs) - x * flat(bs).dot(x)).normalized().or_else(|| (axis - x * axis.dot(x)).normalized()) else { return Ok(None) };
        let plane = solidcore_record::Plane { origin: bs, x, y };
        let line = solidcore_record::Seg2::Line { a: solidcore_record::Vec2::ZERO, b: solidcore_record::Vec2::new(side.len(), 0.0) };
        // SMLib turns right-handed about the axis it is given.
        let (axis, turn) = if turn < 0.0 { (axis * -1.0, -turn) } else { (axis, turn) };
        Ok(Some(crate::surfaces::revolved_record(&plane, &[line], c, axis, turn)?))
    }
}

/// A pcurve given as a straight line between two (u, v) points over its edge's interval.
type Curve2Pair = ([f64; 2], [f64; 2]);

/// One face of the record `parts` (whose vertices are in place) on `surface`, bounded by one loop
/// of `uses`: each edge's curve, interval, vertices, whether the loop runs along it, and its
/// straight pcurve where known (else the shared pcurve routine's, exact for lines and splines on
/// a plane).
fn face_of(mut parts: Parts, surface: b::Surface, uses: Vec<(b::Curve, [f64; 2], [u32; 2], bool, Option<Curve2Pair>)>) -> Result<Brep> {
    let tolerance = parts.tolerance;
    let mut given = Vec::with_capacity(uses.len());
    for (curve, interval, vertices, forward, pc) in uses {
        parts.edges.push(b::Edge { nurbs: None, curve, interval, vertices, tolerance, uses: Vec::new() });
        given.push((forward, pc.map(|(a, z)| uv_line(a, z, interval))));
    }
    let loop_uses = parts
        .edges
        .iter()
        .zip(&given)
        .enumerate()
        .map(|(i, (e, (forward, pc)))| {
            let edge = u32::try_from(i).map_err(|_| KernelError::Failed("ruled surface: an edge".into()))?;
            Ok(solidcore_ops::pcurve::EdgeUse { edge, curve: e.parameters(), interval: e.interval, forward: *forward, tolerance, given: pc.as_ref() })
        })
        .collect::<Result<Vec<_>>>()?;
    let pcurves =
        solidcore_ops::pcurve::pcurves(&surface, &[loop_uses], tolerance).map_err(|e| KernelError::Failed(format!("ruled surface: {e}")))?;
    let edges = given
        .iter()
        .zip(pcurves.into_iter().flatten())
        .enumerate()
        .map(|(i, ((forward, _), pcurve))| {
            Ok(b::OrientedEdge {
                edge: u32::try_from(i).map_err(|_| KernelError::Failed("ruled surface: an edge".into()))?,
                forward: *forward,
                pcurve: pcurve.into(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let loops = vec![b::Loop::Edges { edges }];
    let domain = match &surface {
        b::Surface::Spline { u_knots, v_knots, points } => [natural(u_knots, points.len()), natural(v_knots, points.first().map_or(0, Vec::len))],
        b::Surface::RationalSpline { u_knots, v_knots, homogeneous } => {
            [natural(u_knots, homogeneous.len()), natural(v_knots, homogeneous.first().map_or(0, Vec::len))]
        }
        _ => uv_bounds(&loops).ok_or_else(|| KernelError::Invalid("a ruled face encloses no area".into()))?,
    };
    parts.faces.push((b::Face { nurbs: None, surface, domain, loops }, true));
    Ok(parts.canonical()?.brep)
}

/// A spline direction's knot domain.
fn natural(knots: &[f64], count: usize) -> [f64; 2] {
    let p = knots.len().saturating_sub(count + 1);
    [knots.get(p).copied().unwrap_or(0.0), knots.get(count).copied().unwrap_or(1.0)]
}

/// The box of a face's pcurves' control points.
fn uv_bounds(loops: &[b::Loop]) -> Option<[[f64; 2]; 2]> {
    let mut bx = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    for l in loops {
        let b::Loop::Edges { edges } = l else { continue };
        for u in edges {
            let pts: Vec<[f64; 2]> = match &*u.pcurve {
                b::Curve2::Spline { points, .. } => points.clone(),
                b::Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().map(|h| [h[0] / h[2], h[1] / h[2]]).collect(),
            };
            for p in pts {
                for (d, x) in bx.iter_mut().zip(p) {
                    d[0] = d[0].min(x);
                    d[1] = d[1].max(x);
                }
            }
        }
    }
    bx.iter().all(|d| d[0].is_finite() && d[1] > d[0]).then_some(bx)
}

/// A flat polygon face through `pts` (three or more, in order), on the plane through its first
/// three points (its normal (b − a) × (c − a)).
fn polygon(pts: &[Vec3], tolerance: f64) -> Result<Brep> {
    let (Some(a), Some(bb), Some(c)) = (pts.first(), pts.get(1), pts.get(2)) else {
        return Err(KernelError::Failed("ruled surface: a corner".into()));
    };
    let mut parts = Parts { tolerance, ..Parts::default() };
    parts.vertices = pts.iter().map(|p| b::Vertex { point: [p.x, p.y, p.z], tolerance }).collect();
    let n = pts.len();
    let uses = (0..n)
        .map(|i| {
            let (p, q) = (pts[i], pts[(i + 1) % n]);
            let ends = [u32::try_from(i).unwrap_or(0), u32::try_from((i + 1) % n).unwrap_or(0)];
            (b::Curve::Line { start: [p.x, p.y, p.z], end: [q.x, q.y, q.z] }, [0.0, 1.0], ends, true, None)
        })
        .collect();
    let surface = b::Surface::PlaneThrough { origin: [a.x, a.y, a.z], u_point: [bb.x, bb.y, bb.z], v_point: [c.x, c.y, c.z] };
    face_of(parts, surface, uses)
}

/// An affine map taking each point of an edge to the end of its ruling.
enum Affine {
    Translate(Vec3),
    /// Points scaled by `scale` about the axis through `c` along `a` (in its square plane), then
    /// moved by `shift`.
    Radial {
        c: Vec3,
        a: Vec3,
        scale: f64,
        shift: Vec3,
    },
}

impl Affine {
    fn apply(&self, p: Vec3) -> Vec3 {
        match *self {
            Affine::Translate(v) => p + v,
            Affine::Radial { c, a, scale, shift } => {
                let q = p - c;
                let along = q.dot(a);
                c + (q - a * along) * scale + a * along + shift
            }
        }
    }
}

/// The affine map the rulings (scaled by `d`) make of the sampled edge, when there is one: a
/// constant ruling translates; on a circular arc, rulings keeping their radial and axial parts
/// (and none along the arc) scale about its axis and shift along it.
fn affine(samples: &[(Vec3, Vec3, Vec3, Vec3)], d: f64, eps: f64) -> Option<Affine> {
    let first = samples.first()?;
    if samples.iter().all(|s| (s.3 - first.3).len() * d <= eps) {
        return Some(Affine::Translate(first.3 * d));
    }
    let k = samples.len();
    let (a, b, c) = (samples.get(k / 6)?.0, samples.get(k / 2)?.0, samples.get(k - 1 - k / 6)?.0);
    let (u, v) = (b - a, c - a);
    let w = u.cross(v);
    let ww = w.dot(w);
    if !(ww > 1e-24) {
        return None;
    }
    let centre = a + (v.cross(w) * u.dot(u) + w.cross(u) * v.dot(v)) * (1.0 / (2.0 * ww));
    let axis = w.normalized()?;
    let radius = (a - centre).len();
    let (mut radial, mut along) = (None, None);
    for (p, t, _, r) in samples {
        let q = *p - centre;
        if q.dot(axis).abs() > eps || (q.len() - radius).abs() > eps {
            return None;
        }
        let rho = q.normalized()?;
        let (x, y) = (r.dot(rho) * d, r.dot(axis) * d);
        if (r.dot(*t) * d).abs() > eps || radial.is_some_and(|x0: f64| (x - x0).abs() > eps) || along.is_some_and(|y0: f64| (y - y0).abs() > eps) {
            return None;
        }
        radial.get_or_insert(x);
        along.get_or_insert(y);
    }
    Some(Affine::Radial { c: centre, a: axis, scale: 1.0 + radial? / radius, shift: axis * along? })
}

/// Which strip of a joint: the one ending there or the one starting there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    In,
    Out,
}

/// How the strips meet at a vertex of the chain (or end at a free end of it).
enum Joint {
    /// One side edge from the vertex up the ruling to `top`: the strips' rulings agree, or a free
    /// end.
    Shared { at: Vec3, top: Vec3 },
    /// Mitred: the edge from the vertex to where the strips' far edges meet (`m`); a curved strip
    /// keeps its own side edge and gets a triangle up to `m` (its own side's top given).
    Mitre { at: Vec3, m: Vec3, incoming: Option<Vec3>, outgoing: Option<Vec3> },
    /// Cut back: strips that overlap at an inside corner, aren't both planes under straight edges
    /// and don't end together already ([`reaches`]), each made to its own side edge (to `incoming`, `outgoing`) and then cut where the two
    /// meet ([`cut_back`]).
    Cut { at: Vec3, incoming: Vec3, outgoing: Vec3 },
    /// Rounded: each strip's own side edge (to `incoming`, `outgoing`), and the sector SMLib
    /// revolves from one into the other about `axis` through the vertex by `turn`.
    Round { at: Vec3, incoming: Vec3, outgoing: Vec3, axis: Vec3, turn: f64 },
}

impl Joint {
    fn new(a: Option<&Strip>, b: Option<&Strip>, mode: &RuledMode, corners: RuledCorners, eps: f64) -> Result<Joint> {
        let (a, b) = match (a, b) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) => return Ok(Joint::Shared { at: a.end.at, top: a.end.top }),
            (None, Some(b)) => return Ok(Joint::Shared { at: b.start.at, top: b.start.top }),
            (None, None) => return Err(KernelError::Failed("ruled surface: an empty joint".into())),
        };
        let (ea, eb) = (&a.end, &b.start);
        let vertex = ea.at;
        if (ea.ruling - eb.ruling).len() <= SAME_RULING {
            return Ok(Joint::Shared { at: vertex, top: (ea.top + eb.top) * 0.5 });
        }
        // Where the far edges, carried on straight, meet: λ along the incoming one past its end,
        // μ along the outgoing one past its start.
        let meet = || -> Option<(Vec3, f64, f64)> {
            let (p, q, u, v) = (ea.top, eb.top, ea.tangent, eb.tangent);
            let w = p - q;
            let (uu, uv, vv, uw, vw) = (u.dot(u), u.dot(v), v.dot(v), u.dot(w), v.dot(w));
            let den = uu * vv - uv * uv;
            if den < 1e-12 {
                return None;
            }
            let (lam, mu) = ((uv * vw - vv * uw) / den, (uu * vw - uv * uw) / den);
            let (x, y) = (p + u * lam, q + v * mu);
            (x.dist(y) <= eps * 100.0 && lam.abs() < 1e3 * (1.0 + ea.at.dist(ea.top))).then_some(((x + y) * 0.5, lam, mu))
        };
        // An inside corner (the strips overlap) is cut back: where the far edges meet if both are
        // straight, else where the strips do. Whether it is inside is read from the edges at the
        // corner: a far edge fitted to its rulings' ends has its tangent only to the fit's
        // tolerance, and a smoother one may point anywhere (#40960).
        let inside = solidcore_ops::ruled_strip::overlap(a3(ea.along), a3(ea.ruling), a3(eb.along), a3(eb.ruling));
        if inside && !(a.line && b.line) {
            // Both end where their far edges meet already ([`reaches`]), or the corner is so blunt
            // that they end within the strips' tolerance of each other.
            if ea.top.dist(eb.top) <= eps * 1e3 {
                return Ok(Joint::Shared { at: vertex, top: (ea.top + eb.top) * 0.5 });
            }
            return Ok(Joint::Cut { at: vertex, incoming: ea.top, outgoing: eb.top });
        }
        let refuse = |what: &str| KernelError::Invalid(format!("{what} at the corner at {vertex}"));
        if corners == RuledCorners::Mitre || inside {
            let (m, lam, mu) = meet().ok_or_else(|| refuse("the strips' far edges don't meet: try round corners,"))?;
            let convex = lam > 0.0 && mu < 0.0;
            let concave = lam < 0.0 && mu > 0.0;
            if !(convex || concave) {
                return Err(refuse("the strips cross"));
            }
            // A strip that isn't a plane keeps its side edge and gets a triangle up to the mitre.
            let own = |s: &Strip, e: &End| (!s.planar).then_some(e.top);
            return Ok(Joint::Mitre { at: vertex, m, incoming: own(a, ea), outgoing: own(b, eb) });
        }
        // Rounded: the incoming ruling turned into the outgoing one about an axis both keep the
        // same angle to (the reference direction, the direction square to the normals of two
        // different faces, or the faces' normal: a cone), else about the axis square to both (a
        // flat sector). Not about one that takes a half turn to bring the one to the other, whatever the
        // corner: the normals of two faces about their own bisector, as the rulings of flat strips
        // off two walls are.
        let mut axes: Vec<Vec3> = Vec::new();
        if let RuledMode::Angle { reference: Some(r), .. } = mode {
            axes.push(*r);
        }
        let corner = |e: &End| [e.normal, e.ruling].map(a3);
        if let Some([x, y, z]) = solidcore_ops::ruled_strip::corner_axis(corner(ea), corner(eb)) {
            axes.push(Vec3::new(x, y, z));
        }
        if let Some(n) = (ea.normal + eb.normal).normalized() {
            axes.push(n);
        }
        let flat = |x: Vec3, ax: Vec3| x - ax * x.dot(ax);
        let axis = axes
            .into_iter()
            .find(|ax| {
                let (pa, pb) = (flat(ea.ruling, *ax), flat(eb.ruling, *ax));
                (ea.ruling.dot(*ax) - eb.ruling.dot(*ax)).abs() <= 1e-9 && pa.len() > 1e-6 && pb.len() > 1e-6 && (pa + pb).len() > 1e-6
            })
            .or_else(|| ea.ruling.cross(eb.ruling).normalized())
            .ok_or_else(|| refuse("the strips turn back on each other"))?;
        let (pa, pb) = (flat(ea.ruling, axis), flat(eb.ruling, axis));
        let turn = pa.cross(pb).dot(axis).det_atan2(pa.dot(pb));
        let (axis, turn) = if turn < 0.0 { (axis * -1.0, -turn) } else { (axis, turn) };
        if !(turn > 1e-9 && turn < std::f64::consts::PI - 1e-6) {
            return Err(refuse("the strips turn back on each other"));
        }
        Ok(Joint::Round { at: vertex, incoming: ea.top, outgoing: eb.top, axis, turn })
    }

    /// The points a strip's side runs through from the joint's vertex up (its edges are the lines
    /// between them), and the point its far edge starts or ends at.
    fn side(&self, which: Side, s: &Strip) -> (Vec<Vec3>, Vec3) {
        match *self {
            Joint::Shared { at, top } => (vec![at, top], top),
            Joint::Round { at, incoming, outgoing, .. } | Joint::Cut { at, incoming, outgoing } => {
                let top = if which == Side::In { incoming } else { outgoing };
                (vec![at, top], top)
            }
            Joint::Mitre { at, m, incoming, outgoing } => {
                if let Some(top) = if which == Side::In { incoming } else { outgoing } {
                    return (vec![at, top], top);
                }
                if s.line {
                    return (vec![at, m], m);
                }
                // A plane under a curved far edge: on along the mitre's far edge to it.
                let top = if which == Side::In { s.end.top } else { s.start.top };
                (vec![at, m, top], top)
            }
        }
    }

    /// The joint's own faces: a round corner's sector, a mitre's triangles.
    fn corner_faces(&self, tolerance: f64) -> Result<Vec<Brep>> {
        match *self {
            Joint::Shared { .. } | Joint::Cut { .. } => Ok(Vec::new()),
            Joint::Mitre { at, m, incoming, outgoing } => {
                let mut out = Vec::new();
                if let Some(top) = incoming {
                    out.push(polygon(&[at, m, top], tolerance)?);
                }
                if let Some(top) = outgoing {
                    out.push(polygon(&[at, top, m], tolerance)?);
                }
                Ok(out)
            }
            Joint::Round { at, incoming, axis, turn, .. } => {
                // The incoming side as a line in the plane it spans with the axis, turned about the
                // axis through the vertex (a cone with its apex there, or a flat sector).
                let side = incoming - at;
                let x = side.normalized().ok_or_else(|| KernelError::Failed("ruled surface: a round corner".into()))?;
                let y = (axis - x * axis.dot(x)).normalized().ok_or_else(|| KernelError::Failed("ruled surface: a round corner".into()))?;
                let plane = solidcore_record::Plane { origin: at, x, y };
                let line = solidcore_record::Seg2::Line { a: solidcore_record::Vec2::ZERO, b: solidcore_record::Vec2::new(side.len(), 0.0) };
                Ok(vec![crate::surfaces::revolved_record(&plane, &[line], at, axis, turn)?])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use std::collections::HashMap;
    use std::f64::consts::{FRAC_1_SQRT_2, PI};

    use solidcore_record::{Loop2, Plane, Region2, Vec2};

    use super::*;
    use crate::history::FaceOrigin;
    use crate::{FaceSurface, box_solid, cylinder, face_surface, measure};

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }
    fn ruled(mode: RuledMode, distance: f64, face: Vec3) -> Ruled {
        Ruled { distance, mode, flip: false, corners: RuledCorners::Mitre, face: Some(face), chain_side: None }
    }
    fn area(b: &Body) -> f64 {
        measure(b).unwrap().area
    }
    /// How many faces use each edge of a body.
    fn uses(b: &Body) -> HashMap<usize, usize> {
        b.record().edges.iter().enumerate().map(|(i, e)| (i, e.uses.len())).collect()
    }
    /// The edges of `s` that lie along a straight edge of `b` (their middles on it). Straight is an
    /// edge whose curve stays on the line between its ends, in whatever form it is kept: a drafted
    /// extrusion's straight edges are splines of degree 1.
    fn on_edges_of(s: &Body, b: &Body) -> usize {
        let at = |e: &solidcore_record::brep::Edge, f: f64| {
            let c = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).unwrap();
            c.point(e.interval[0] + f * (e.interval[1] - e.interval[0])).unwrap()
        };
        let straight: Vec<(Vec3, Vec3)> = b
            .record()
            .edges
            .iter()
            .filter_map(|e| {
                let (a, z) = (at(e, 0.0), at(e, 1.0));
                (1..8u8).all(|k| at(e, f64::from(k) / 8.0).dist_to_segment(a, z) < 1e-9).then_some((a, z))
            })
            .collect();
        s.record().edges.iter().filter(|e| straight.iter().any(|(a, z)| at(e, 0.5).dist_to_segment(*a, *z) < 1e-6)).count()
    }
    fn shared(b: &Body) -> usize {
        uses(b).values().filter(|n| **n == 2).count()
    }

    /// A straight edge (a box's top front edge, 10 long) with a strip 4 wide in every mode: a
    /// 10 × 4 plane each time, leaving the edge the way the mode says.
    #[test]
    fn a_straight_edge_in_every_mode() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let (edge, top, front) = ([Vec3::new(5.0, 0.0, 10.0)], Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 0.0, 5.0));
        let (s30, c30) = (30f64.to_radians().det_sin(), 30f64.to_radians().det_cos());
        let (s10, c10) = (10f64.to_radians().det_sin(), 10f64.to_radians().det_cos());
        let cases: [(Ruled, Vec3, Vec3); 7] = [
            // Up the top's normal.
            (ruled(RuledMode::Normal, 4.0, top), Vec3::new(0.0, 0.0, 10.0), Vec3::new(10.0, 0.0, 14.0)),
            // Out across the top's edge, continuing it.
            (ruled(RuledMode::Tangent, 4.0, top), Vec3::new(0.0, -4.0, 10.0), Vec3::new(10.0, 0.0, 10.0)),
            // 30° from the top's normal, leaning away from it.
            (
                ruled(RuledMode::Angle { angle: 30f64.to_radians(), reference: None }, 4.0, top),
                Vec3::new(0.0, -4.0 * s30, 10.0),
                Vec3::new(10.0, 0.0, 10.0 + 4.0 * c30),
            ),
            // A 10° draft from the pull direction (+Z) off the front face's top edge: out from
            // the part.
            (
                ruled(RuledMode::Angle { angle: 10f64.to_radians(), reference: Some(Vec3::Z) }, 4.0, front),
                Vec3::new(0.0, -4.0 * s10, 10.0),
                Vec3::new(10.0, 0.0, 10.0 + 4.0 * c10),
            ),
            // Along a fixed vector (not a unit one).
            (
                ruled(RuledMode::Direction(Vec3::new(0.0, -3.0, 3.0)), 4.0, top),
                Vec3::new(0.0, -4.0 * FRAC_1_SQRT_2, 10.0),
                Vec3::new(10.0, 0.0, 10.0 + 4.0 * FRAC_1_SQRT_2),
            ),
            // The front face's normal (-Y), and flipped: down the top's normal.
            (ruled(RuledMode::Normal, 4.0, front), Vec3::new(0.0, -4.0, 10.0), Vec3::new(10.0, 0.0, 10.0)),
            (Ruled { flip: true, ..ruled(RuledMode::Normal, 4.0, top) }, Vec3::new(0.0, 0.0, 6.0), Vec3::new(10.0, 0.0, 10.0)),
        ];
        for (r, lo, hi) in cases {
            let s = ruled_surface(&b, &edge, &r).unwrap();
            let m = measure(&s).unwrap();
            assert!(s.is_surface() && s.face_count() == 1, "{r:?}");
            assert!(rel(m.area, 40.0) < 1e-9, "{r:?}: {}", m.area);
            assert!(m.bbox.min.dist(lo) < 1e-9 && m.bbox.max.dist(hi) < 1e-9, "{r:?}: {:?}", m.bbox);
            assert!(matches!(face_surface(&s, 0), Some(FaceSurface::Plane { .. })), "{r:?}");
        }
    }

    /// A circle (a cylinder's top rim, radius 10, picked all round) with a strip 4 wide in every
    /// mode, from the top face: a cylinder 2π·10·4 up its normal, a ring π(14² − 10²) across
    /// it, a cone π·4·(2·10 + 4 sin 30°) at 30°, and the cylinder again along +Z. From the side
    /// face instead, its normal makes the ring and its tangent the cylinder.
    #[test]
    fn a_circle_in_every_mode() {
        let c = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let rim = [Vec3::new(10.0, 0.0, 20.0), Vec3::new(0.0, 10.0, 20.0), Vec3::new(-10.0, 0.0, 20.0), Vec3::new(0.0, -10.0, 20.0)];
        let (top, side) = (Vec3::new(0.0, 0.0, 20.0), Vec3::new(10.0, 0.0, 10.0));
        let cylinder_area = 2.0 * PI * 10.0 * 4.0;
        let ring = PI * (14.0 * 14.0 - 100.0);
        let cases = [
            (ruled(RuledMode::Normal, 4.0, top), cylinder_area, "cylinder"),
            (ruled(RuledMode::Tangent, 4.0, top), ring, "plane"),
            (ruled(RuledMode::Angle { angle: 30f64.to_radians(), reference: None }, 4.0, top), PI * 4.0 * 22.0, "cone"),
            (ruled(RuledMode::Direction(Vec3::new(0.0, 0.0, 2.0)), 4.0, top), cylinder_area, "cylinder"),
            (ruled(RuledMode::Normal, 4.0, side), ring, "plane"),
            (ruled(RuledMode::Tangent, 4.0, side), cylinder_area, "cylinder"),
        ];
        for (r, want, kind) in cases {
            let s = ruled_surface(&c, &rim, &r).unwrap();
            assert!(rel(area(&s), want) < 2e-3, "{r:?}: {} vs {want}", area(&s)); // (measured on meshes)
            for i in 0..s.face_count() {
                let got = face_surface(&s, i);
                let ok = match kind {
                    "cylinder" => matches!(got, Some(FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-6),
                    "cone" => matches!(got, Some(FaceSurface::Cone { half_angle, .. }) if (half_angle - 30f64.to_radians()).abs() < 1e-6),
                    _ => matches!(got, Some(FaceSurface::Plane { .. })),
                };
                assert!(ok, "{r:?}: {got:?}");
            }
            // The strips of the rim's arcs share their side edges: the strip closes round.
            assert_eq!(shared(&s), s.face_count(), "{r:?}");
        }
    }

    /// A closed chain round a box top (10 × 10), 2 wide: corners join with no gap or overlap.
    /// Up the normal the strips share their corner edges (area 4·10·2). Across the top, mitred
    /// they make a 14 × 14 frame less the top; rounded, 4·10·2 plus a quarter disc at each
    /// corner. At 45° mitred, four trapezoids 2·(10 + √2); rounded, quarter cones π·√2·2.
    /// Stitching the result sews nothing more: every join is already shared.
    #[test]
    fn a_closed_chain_round_a_box_top() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let rim = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0), Vec3::new(5.0, 10.0, 10.0), Vec3::new(0.0, 5.0, 10.0)];
        let top = Vec3::new(5.0, 5.0, 10.0);
        let round = |m: RuledMode| Ruled { corners: RuledCorners::Round, ..ruled(m, 2.0, top) };
        let angle = RuledMode::Angle { angle: PI / 4.0, reference: None };
        let h = 2.0 * FRAC_1_SQRT_2;
        let cases = [
            (ruled(RuledMode::Normal, 2.0, top), 80.0, 4, 4),
            (ruled(RuledMode::Tangent, 2.0, top), 14.0 * 14.0 - 100.0, 4, 4),
            // Each round corner is one face, SMLib's revolve of a quarter turn (truck's cone
            // builder split it in two): four strips and four sectors, each sharing its two sides.
            (round(RuledMode::Tangent), 80.0 + PI * 4.0, 8, 8),
            (ruled(angle, 2.0, top), 80.0 + 4.0 * 2.0 * h, 4, 4),
            (round(angle), 80.0 + PI * h * 2.0, 8, 8),
        ];
        for (r, want, faces, joins) in cases {
            let s = ruled_surface(&b, &rim, &r).unwrap();
            assert!(rel(area(&s), want) < 2e-3, "{r:?}: {} vs {want}", area(&s)); // (measured on meshes)
            assert_eq!((s.face_count(), shared(&s)), (faces, joins), "{r:?}");
            // The strips stand on the box's own edges.
            assert_eq!(on_edges_of(&s, &b), 4);
            let sewn = crate::stitch(&[&s], 0.0).unwrap();
            assert_eq!((sewn.face_count(), shared(&sewn), uses(&sewn).len()), (faces, joins, uses(&s).len()), "{r:?}");
        }
    }

    /// A strip `width` wide with a round corner, leaning by `lean` degrees from the walls' normal, off
    /// the level top edges (at z = 20, each `len` long) of two walls of a prism that turn by `turn`
    /// degrees at the origin.
    fn round_a_wall_corner(turn: f64, len: f64, width: f64, lean: f64) -> Body {
        let (s, c) = turn.to_radians().det_sin_cos();
        let outer = Loop2::polygon(&[Vec2::new(-len, 0.0), Vec2::ZERO, Vec2::new(len * c, len * s), Vec2::new(-len, 2.0 * len)]);
        let prism = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let rim = [Vec3::new(-0.5 * len, 0.0, 20.0), Vec3::new(0.5 * len * c, 0.5 * len * s, 20.0)];
        let mode = RuledMode::Angle { angle: lean.to_radians(), reference: None };
        let r = Ruled { corners: RuledCorners::Round, ..ruled(mode, width, Vec3::new(-0.5 * len, 0.0, 10.0)) };
        ruled_surface(&prism, &rim, &r).unwrap_or_else(|e| panic!("{turn}° at {lean}°: {e}"))
    }

    /// Strips off two upright walls, leaning by α from the walls' normal, with a round corner
    /// (#41463): it leans by α all the way round, a cone about the upright, so it is
    /// w² / 2 · cos α · T for walls that turn by T, a flat fan where α is 0, and no point of the
    /// strip rises more than w · sin α over the edges. Walls 10 long that turn by 50°, 1 wide, and
    /// 12 long, 60°, 2 wide; it was 0.647 mm² instead of 0.436 in the first at 1°, and 0.42 mm
    /// over the strips.
    #[test]
    fn a_round_corner_between_two_walls_leans_as_its_strips_do() {
        for (turn, len, width) in [(50.0, 10.0, 1.0), (60.0, 12.0, 2.0), (80.0, 10.0, 1.0)] {
            for lean in [0.0, 0.1, 1.0, 3.0, 5.0, 20.0, 54.3, 60.0, 80.0] {
                let s = round_a_wall_corner(turn, len, width, lean);
                let told = format!("{turn}° at {lean}°");
                let (up, out) = f64::to_radians(lean).det_sin_cos();
                let corner = width * width / 2.0 * out * f64::to_radians(turn);
                let want = 2.0 * len * width + corner;
                assert!((area(&s) - want).abs() < 0.05 * corner, "{told}: {} vs {want}", area(&s)); // (measured on meshes)
                assert_eq!((s.face_count(), shared(&s)), (3, 2), "{told}");
                let bb = measure(&s).unwrap().bbox;
                assert!((bb.max.z - 20.0 - width * up).abs() < 1e-4 && (bb.min.z - 20.0).abs() < 1e-6, "{told}: {bb:?}");
                let cone = (0..s.face_count()).any(|i| match face_surface(&s, i) {
                    Some(FaceSurface::Cone { half_angle, .. }) => (half_angle - (90.0 - lean).to_radians()).abs() < 1e-6,
                    _ => false,
                });
                assert!(cone || lean == 0.0, "{told}: a cone of the strips' lean");
            }
        }
    }

    /// Across a flat top the corner still turns about the top's normal, and with a pull direction
    /// about that: a box's top edges, 10 long, 2 wide, at 30° from the top's normal or from up,
    /// so each corner is a quarter cone of π / 4 · 2 · (2 · sin 30°).
    #[test]
    fn a_round_corner_on_one_face_turns_about_its_normal() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let rim = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0)];
        let (top, front) = (Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 0.0, 5.0));
        let lean = 30f64.to_radians();
        for (reference, face) in [(None, top), (Some(Vec3::Z), top), (Some(Vec3::Z), front)] {
            let r = Ruled { corners: RuledCorners::Round, ..ruled(RuledMode::Angle { angle: lean, reference }, 2.0, face) };
            let s = ruled_surface(&b, &rim, &r).unwrap();
            let want = 40.0 + PI / 4.0 * 2.0 * 2.0 * lean.det_sin();
            assert!((area(&s) - want).abs() < 0.01, "{r:?}: {} vs {want}", area(&s)); // (measured on meshes)
        }
    }

    /// An inside corner (an L-shaped prism's top: 20 × 10 and 10 × 10) is cut back, mitred or
    /// rounded: across the top 2 wide, the mitred frame is 24 × 24 less a 10 × 10 notch less
    /// the L (476 − 300); rounded, the five outside corners are quarter discs and the inside
    /// one stays mitred (80·2 − 2² + 5·π·2²/4).
    #[test]
    fn an_inside_corner_is_cut_back() {
        let outer = Loop2::polygon(&[
            Vec2::ZERO,
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(10.0, 20.0),
            Vec2::new(0.0, 20.0),
        ]);
        let ell = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap();
        let rim: Vec<Vec3> =
            [(10.0, 0.0), (20.0, 5.0), (15.0, 10.0), (10.0, 15.0), (5.0, 20.0), (0.0, 10.0)].iter().map(|(x, y)| Vec3::new(*x, *y, 10.0)).collect();
        let top = Vec3::new(5.0, 5.0, 10.0);
        let mitre = ruled_surface(&ell, &rim, &ruled(RuledMode::Tangent, 2.0, top)).unwrap();
        assert!(rel(area(&mitre), 176.0) < 1e-9, "{}", area(&mitre));
        let round = ruled_surface(&ell, &rim, &Ruled { corners: RuledCorners::Round, ..ruled(RuledMode::Tangent, 2.0, top) }).unwrap();
        let want = 156.0 + 5.0 * PI;
        assert!(rel(area(&round), want) < 2e-3, "{} vs {want}", area(&round)); // (measured on meshes)
    }

    /// The top edges of prisms with 3 to 6 sides, corners 20 from the middle, with a wall picked:
    /// every strip, 2 wide at 20°, leans out from its own wall and rises 2 · sin 20° (#45482).
    /// Mitred, a strip is as long as its edge and grows by its reach · tan(π / sides) at each end.
    /// With 3 sides the walls turn by 120°, and strips stood up from the flat top.
    #[test]
    fn strips_keep_to_the_walls_round_every_prism() {
        let (up, out) = 20f64.to_radians().det_sin_cos();
        for sides in 3..=6u8 {
            let half = PI / f64::from(sides);
            let corners: Vec<Vec2> = (0..sides)
                .map(|k| {
                    let (s, c) = (2.0 * half * f64::from(k)).det_sin_cos();
                    Vec2::new(20.0 * c, 20.0 * s)
                })
                .collect();
            let region = Region2 { outer: Loop2::polygon(&corners), holes: vec![] };
            let prism = crate::extrude(&Plane::XY, &[region], 0.0, 10.0).unwrap().pop().unwrap();
            let middles: Vec<Vec2> = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(a, b)| (*a + *b) * 0.5).collect();
            let rim: Vec<Vec3> = middles.iter().map(|m| Vec3::new(m.x, m.y, 10.0)).collect();
            let angle = RuledMode::Angle { angle: 20f64.to_radians(), reference: None };
            // Each wall picked, and all edges of the top or two of them.
            for wall in &middles {
                for edges in [rim.as_slice(), &rim[..2]] {
                    let told = format!("{sides} sides, wall {wall:?}, {} edges", edges.len());
                    let face = Vec3::new(wall.x, wall.y, 5.0);
                    let s = ruled_surface(&prism, edges, &ruled(angle, 2.0, face)).unwrap_or_else(|e| panic!("{told}: {e}"));
                    // Two edges with neither beside the picked wall are ruled off the face beside both: the top.
                    let off_top = edges.len() == 2 && middles.iter().take(2).all(|m| m != wall);
                    let rise = 2.0 * if off_top { out } else { up };
                    let bb = measure(&s).unwrap().bbox;
                    assert!((bb.max.z - 10.0 - rise).abs() < 1e-6 && (bb.min.z - 10.0).abs() < 1e-6, "{told}: {bb:?}");
                    assert_eq!((s.face_count(), on_edges_of(&s, &prism)), (edges.len(), edges.len()), "{told}");
                    if edges.len() > 2 {
                        let edge = 40.0 * half.det_sin();
                        let want = 2.0 * f64::from(sides) * (edge + 2.0 * out * half.det_tan());
                        assert!(rel(area(&s), want) < 1e-9, "{told}: {} vs {want}", area(&s));
                        // Round, each strip ends square and the corners between are sectors of a cone as high
                        // as the strips, 2 along its side: together once round it, π · (2 · cos 20°) · 2.
                        let r = Ruled { corners: RuledCorners::Round, ..ruled(angle, 2.0, face) };
                        let s = ruled_surface(&prism, edges, &r).unwrap_or_else(|e| panic!("{told}, round: {e}"));
                        let bb = measure(&s).unwrap().bbox;
                        assert!((bb.max.z - 10.0 - rise).abs() < 1e-4 && (bb.min.z - 10.0).abs() < 1e-6, "{told}, round: {bb:?}");
                        assert_eq!((s.face_count(), on_edges_of(&s, &prism)), (2 * edges.len(), edges.len()), "{told}, round");
                        let want = 2.0 * f64::from(sides) * edge + 4.0 * PI * out;
                        assert!(rel(area(&s), want) < 2e-3, "{told}, round: {} vs {want}", area(&s)); // (measured on meshes)
                    }
                }
            }
        }
    }

    /// Walls that lean in by 45°, 20 square at the foot and 10 at the top, 5 up: each wall's normal
    /// is closer to the top's (45°) than to the next wall's (60°), at corners of 90°. Along the
    /// walls' normals every strip, 2 wide, still rises 2 · sin 45° (#45482).
    #[test]
    fn strips_keep_to_leaning_walls_round_a_square_corner() {
        let foot = [Vec2::new(-10.0, -10.0), Vec2::new(10.0, -10.0), Vec2::new(10.0, 10.0), Vec2::new(-10.0, 10.0)];
        let region = Region2 { outer: Loop2::polygon(&foot), holes: vec![] };
        let stump = crate::extrude_tapered(&Plane::XY, &region, 5.0, 1.0, -PI / 4.0, crate::DraftCorner::default()).unwrap();
        let rim = [Vec3::new(0.0, -5.0, 5.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(0.0, 5.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)];
        let s = ruled_surface(&stump, &rim, &ruled(RuledMode::Normal, 2.0, Vec3::new(0.0, -7.5, 2.5))).unwrap();
        let bb = measure(&s).unwrap().bbox;
        assert!((bb.max.z - 5.0 - 2.0 * FRAC_1_SQRT_2).abs() < 1e-6 && (bb.min.z - 5.0).abs() < 1e-6, "{bb:?}");
        // 10 long at the edge, and out by 2 · sin 45° there, longer by as much at each mitred end.
        assert!(rel(area(&s), 4.0 * 2.0 * (10.0 + 2.0 * FRAC_1_SQRT_2)) < 1e-9, "{}", area(&s));
        assert_eq!((s.face_count(), on_edges_of(&s, &stump)), (4, 4));
    }

    /// A box's top split at x = 4, one half picked, along the split and on round the other half's
    /// front edge, a corner of 90°: the other half runs on from the picked one, so both strips, 10 and 6
    /// long and 2 wide, stand straight up, and neither leaves through the front wall.
    #[test]
    fn strips_run_on_over_a_split_top_round_a_corner() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let top = nearest_face(&b, Vec3::new(5.0, 5.0, 10.0)).unwrap();
        let cut = crate::SplitTool::Plane(Plane { origin: Vec3::new(4.0, 0.0, 0.0), ..Plane::YZ });
        let b = crate::split_faces(&b, &[top], &cut).unwrap();
        let rim = [Vec3::new(4.0, 5.0, 10.0), Vec3::new(7.0, 0.0, 10.0)];
        let s = ruled_surface(&b, &rim, &ruled(RuledMode::Normal, 2.0, Vec3::new(2.0, 5.0, 10.0))).unwrap();
        let bb = measure(&s).unwrap().bbox;
        assert!((bb.max.z - 12.0).abs() < 1e-6 && bb.min.y.abs() < 1e-6, "{bb:?}");
        assert!(rel(area(&s), 32.0) < 1e-9 && s.face_count() == 2, "{}", area(&s));
    }

    /// A prism's top split from one corner to the middle of the side across, and the two edges at that
    /// corner, which turns by 127°: the face beside each is its own half of the top, and the strips still
    /// stay on the walls. Along the walls' normals both lie flat, 2 wide, mitred 2 · 2 past the corner.
    #[test]
    fn strips_keep_to_the_walls_under_a_split_top() {
        let corners = [Vec2::new(-10.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(0.0, 20.0)];
        let region = Region2 { outer: Loop2::polygon(&corners), holes: vec![] };
        let b = crate::extrude(&Plane::XY, &[region], 0.0, 10.0).unwrap().pop().unwrap();
        let top = nearest_face(&b, Vec3::new(0.0, 5.0, 10.0)).unwrap();
        let b = crate::split_faces(&b, &[top], &crate::SplitTool::Plane(Plane::YZ)).unwrap();
        let rim = [Vec3::new(5.0, 10.0, 10.0), Vec3::new(-5.0, 10.0, 10.0)];
        for wall in [Vec3::new(5.0, 10.0, 5.0), Vec3::new(-5.0, 10.0, 5.0)] {
            let s = ruled_surface(&b, &rim, &ruled(RuledMode::Normal, 2.0, wall)).unwrap();
            let bb = measure(&s).unwrap().bbox;
            assert!((bb.max.z - 10.0).abs() < 1e-6 && (bb.min.z - 10.0).abs() < 1e-6, "{wall:?}: {bb:?}");
            // Each strip is as long as its edge, √500, and 4 longer at its far edge.
            assert!(rel(area(&s), 2.0 * 2.0 * (500f64.sqrt() + 2.0)) < 1e-9 && s.face_count() == 2, "{wall:?}: {}", area(&s));
        }
    }

    /// The top of a box with a 45° chamfer along its front edge, ruled off the chamfer at 22.5°: the
    /// chamfer's strip and those off the top all stand 67.5° up, so they meet. The side walls lean
    /// otherwise from the top than the chamfer does, and strips off them would not meet it.
    #[test]
    fn strips_off_a_chamfer_go_on_round_the_top() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let b = crate::chamfer(&b, &[Vec3::new(5.0, 0.0, 10.0)], 2.0).unwrap();
        let rim = [Vec3::new(5.0, 2.0, 10.0), Vec3::new(10.0, 6.0, 10.0), Vec3::new(5.0, 10.0, 10.0), Vec3::new(0.0, 6.0, 10.0)];
        let angle = RuledMode::Angle { angle: 22.5f64.to_radians(), reference: None };
        for edges in [&rim[..], &rim[..2]] {
            let s = ruled_surface(&b, edges, &ruled(angle, 2.0, Vec3::new(5.0, 1.0, 9.0))).unwrap();
            let bb = measure(&s).unwrap().bbox;
            let (up, out) = 67.5f64.to_radians().det_sin_cos();
            assert!((bb.max.z - 10.0 - 2.0 * up).abs() < 1e-6 && (bb.min.z - 10.0).abs() < 1e-6, "{} edges: {bb:?}", edges.len());
            assert_eq!(s.face_count(), edges.len());
            if edges.len() == 4 {
                assert!(rel(area(&s), 2.0 * (36.0 + 4.0 * 2.0 * out)) < 1e-9, "{}", area(&s));
            }
        }
    }

    /// A quarter of a cone: its axis edge and the straight edge at its foot-to-tip side, with the flat
    /// side beyond the axis picked. They meet at the tip, where the cone has no normal, so the other flat
    /// side counts there. Both strips, 10 and √200 long, run 2 straight out of it.
    #[test]
    fn a_strip_past_a_cones_tip_is_ruled_off_the_flat_side() {
        let half = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let region = Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0)]), holes: vec![] };
        let cone = crate::revolve(&half, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::FRAC_PI_2).unwrap().pop().unwrap();
        // The side of y = 0 the quarter turns to.
        let bb = measure(&cone).unwrap().bbox;
        let side = (bb.min.y + bb.max.y).signum();
        let rim = [Vec3::new(0.0, 0.0, 5.0), Vec3::new(5.0, 0.0, 5.0)];
        let r = ruled(RuledMode::Direction(Vec3::Y * -side), 2.0, Vec3::new(0.0, 3.0 * side, 3.0));
        let s = ruled_surface(&cone, &rim, &r).unwrap();
        assert!(rel(area(&s), 2.0 * (10.0 + 200f64.sqrt())) < 1e-9 && s.face_count() == 2, "{}", area(&s));
    }

    /// The same cone from its foot, with the disc under it picked and its foot's edge on the flat side
    /// first: the cone stands on that side as the disc does, but has no normal at the tip, so the strip up
    /// the other edge is ruled off the flat side.
    #[test]
    fn a_strip_up_to_a_cones_tip_is_ruled_off_the_flat_side() {
        let half = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let region = Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0)]), holes: vec![] };
        let cone = crate::revolve(&half, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::FRAC_PI_2).unwrap().pop().unwrap();
        let bb = measure(&cone).unwrap().bbox;
        let side = (bb.min.y + bb.max.y).signum();
        let rim = [Vec3::new(5.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 5.0)];
        let r = ruled(RuledMode::Direction(Vec3::Y * -side), 2.0, Vec3::new(3.0, 3.0 * side, 0.0));
        let s = ruled_surface(&cone, &rim, &r).unwrap();
        assert!(rel(area(&s), 2.0 * (10.0 + 200f64.sqrt())) < 1e-9 && s.face_count() == 2, "{}", area(&s));
    }

    /// A step: a box 5 high with a block on one corner of it, and the two edges of the step where the box
    /// ends and where the block rises, ruled at 10° from Z with the box's wall picked. That wall goes down
    /// from the step and the block's goes up, so the second strip is ruled off the step, and both lean
    /// away from it, mitred and with a round corner: 2 · cos 10° high.
    #[test]
    fn strips_round_a_step_keep_to_the_step() {
        let low = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 5.0)).unwrap();
        let corner = Region2 { outer: Loop2::polygon(&[Vec2::new(10.0, 5.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]), holes: vec![] };
        let block = crate::extrude(&Plane::XY, &[corner], 0.0, 10.0).unwrap().pop().unwrap();
        let b = crate::boolean(&low, &block, crate::BoolOp::Union).unwrap().unwrap();
        let rim = [Vec3::new(10.0, 2.5, 5.0), Vec3::new(5.0, 7.5, 5.0)];
        let angle = RuledMode::Angle { angle: 10f64.to_radians(), reference: Some(Vec3::Z) };
        for corners in [RuledCorners::Mitre, RuledCorners::Round] {
            let r = Ruled { corners, ..ruled(angle, 2.0, Vec3::new(10.0, 2.5, 2.0)) };
            let s = ruled_surface(&b, &rim, &r).unwrap_or_else(|e| panic!("{corners:?}: {e}"));
            let bb = measure(&s).unwrap().bbox;
            let (out, up) = 10f64.to_radians().det_sin_cos();
            assert!((bb.max.z - 5.0 - 2.0 * up).abs() < 1e-4 && (bb.min.z - 5.0).abs() < 1e-6, "{corners:?}: {bb:?}");
            // The first strip leans out past the box, and the second into the block, not back over the step.
            assert!((bb.max.x - 10.0 - 2.0 * out).abs() < 1e-4, "{corners:?}: {bb:?}");
            let foot = Vec3::new(5.0, 7.5, 5.0) + Vec3::new(out / 5f64.sqrt(), 2.0 * out / 5f64.sqrt(), up);
            assert!(s.nearest_distances(&[foot])[0] < 1e-6, "{corners:?}: the second strip's middle");
        }
    }

    /// A curved edge a cut left (a box side cut by a cylinder of radius 40: an arc of it on the
    /// side face, 2·40·asin(14/40) long), with strips 3 wide out of that face and continuing
    /// the cut: 3 times its length each.
    #[test]
    fn an_edge_a_cut_left() {
        let b = box_solid(Vec3::new(-14.0, -14.0, 0.0), Vec3::new(14.0, 14.0, 20.0)).unwrap();
        let tool = cylinder(Vec3::new(0.0, -60.0, 50.0), Vec3::Y, 40.0, 120.0).unwrap();
        let cup = crate::boolean(&b, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let z = 50.0 - (1600.0f64 - 0.0).sqrt();
        let (rim, side, cut) = ([Vec3::new(0.0, -14.0, z)], Vec3::new(0.0, -14.0, 5.0), Vec3::new(0.0, 0.0, z));
        let want = 3.0 * 80.0 * (14.0f64 / 40.0).det_asin();
        for r in [ruled(RuledMode::Normal, 3.0, side), ruled(RuledMode::Tangent, 3.0, cut)] {
            let s = ruled_surface(&cup, &rim, &r).unwrap();
            assert!(rel(area(&s), want) < 2e-3, "{r:?}: {} vs {want}", area(&s)); // (measured on meshes)
            let bb = measure(&s).unwrap().bbox;
            assert!((bb.min.y + 17.0).abs() < 1e-6 && (bb.max.y + 14.0).abs() < 1e-6, "{r:?}: {bb:?}");
        }
    }

    /// Off a doubly curved face (a saddle patch over a cup's rim) its normal turns along a
    /// straight edge: the strip is ruled to a far curve of its own, from corner to corner, which
    /// its handles move. Lifting every handle (the far curve's interior control points) 1 mm in z
    /// gives the far curve those control points and the same corners, so it rises by
    /// 1 − R₀ − Rₙ (its end basis functions) inside and not at all at the corners; the strip built
    /// with them has that curve for its far edge, away from where the default strip's runs.
    #[test]
    fn a_strip_off_a_curved_face_is_ruled_to_its_far_curve() {
        let b = box_solid(Vec3::new(-14.0, -14.0, 0.0), Vec3::new(14.0, 14.0, 20.0)).unwrap();
        let tool = cylinder(Vec3::new(0.0, -60.0, 50.0), Vec3::Y, 40.0, 120.0).unwrap();
        let cup = crate::boolean(&b, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let z = |x: f64| 50.0 - (1600.0 - x * x).sqrt();
        let rim = [Vec3::new(14.0, 0.0, z(14.0)), Vec3::new(0.0, 14.0, z(0.0)), Vec3::new(-14.0, 0.0, z(-14.0)), Vec3::new(0.0, -14.0, z(0.0))];
        let cover = crate::patch_edges(&cup, &rim).unwrap();
        let edge = [Vec3::new(14.0, 0.0, z(14.0))];
        let r = ruled(RuledMode::Normal, 3.0, Vec3::new(0.0, 0.0, 12.0));
        let s = ruled_surface(&cover, &edge, &r).unwrap();
        assert!(s.is_surface() && s.face_count() == 1);
        let handles = ruled_far_handles(&cover, &edge, &r).unwrap();
        let [Some(h)] = handles.as_slice() else { panic!("one free strip: {handles:?}") };
        assert!(!h.is_empty(), "the far curve has interior control points to move");
        let lifted: Vec<Vec3> = h.iter().map(|p| *p + Vec3::new(0.0, 0.0, 1.0)).collect();
        let moved = ruled_surface_with(&cover, &edge, &r, &[Some(lifted.clone())]).unwrap();
        // The plan takes the handles as they are, and keeps the corners.
        let (plain, given) = (
            planned(&cover, &edge, &r, &[], Follow::OrSmoother, true).unwrap(),
            planned(&cover, &edge, &r, &[Some(lifted.clone())], Follow::OrSmoother, true).unwrap(),
        );
        let (far, far_moved) = (&plain.strips[0].top, &given.strips[0].top);
        let ctrl = |c: &CurveN<4>| c.ctrl.iter().map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])).collect::<Vec<_>>();
        let (before, after) = (ctrl(far), ctrl(far_moved));
        assert_eq!(after.len(), lifted.len() + 2);
        assert!(after[1..after.len() - 1].iter().zip(&lifted).all(|(a, b)| a.dist(*b) < 1e-12), "{after:?} vs {lifted:?}");
        assert!(before[0].dist(after[0]) < 1e-12 && before[before.len() - 1].dist(after[after.len() - 1]) < 1e-12);
        // The built strip's far edge is that curve (its edges' polylines within 1e-4 of their
        // curves), and its middle is well off the default strip's edges.
        let tol = 1e-4;
        for i in 0..=32 {
            let p = point(far_moved, f64::from(i) / 32.0).unwrap();
            let (_, d) = moved.nearest_edge(p, tol).unwrap().unwrap();
            assert!(d < 10.0 * tol, "the far curve at {i}/32, {p:?}, is {d} from the strip's edges");
        }
        let (mid, rose) = (point(far_moved, 0.5).unwrap(), point(far_moved, 0.5).unwrap().dist(point(far, 0.5).unwrap()));
        assert!(rose > 0.1, "the middle rose {rose}");
        let (_, d) = s.nearest_edge(mid, tol).unwrap().unwrap();
        assert!(d > 0.5 * rose, "the default strip has an edge {d} from the moved middle (it rose {rose})");
    }

    /// A skin lofted through three sections, one face. Its edge along the run, through the
    /// sections' last stations, is one curve whose knot at the middle section (parameter 1/2) is
    /// repeated to the curve's degree (the loft's spans are Béziers), and the curve is smooth
    /// there. The skin's normal turns along that edge, so a strip off it is ruled to a far curve
    /// of its own. The strip takes the edge without that joint: the same curve, still through the
    /// middle section's last station at 1/2, with one copy of that knot fewer. So the far
    /// curve has no corner there: its two one-sided tangents at 1/2 are parallel and as long as
    /// each other, as the edge's are, and the strip is one valid face, along the skin's normal and
    /// continuing the skin alike. Handles listed for the edge's own knots, as a design saved
    /// before lists them, are still taken, on those knots.
    ///
    /// Two skins: quarter circles of radii 120, 142 and 115 at x = 0, 300 and 600, whose edge
    /// (x, r, 0) lies in the plane z = 0 with the skin's normal in it; and arcs of ellipses
    /// (half axes 120 × 100, 142 × 130, 115 × 90, to the angle 1.2), whose edge lies in no plane.
    #[test]
    fn a_far_curve_is_smooth_where_its_edge_repeats_a_knot() {
        let at = |x: f64, [ry, rz]: [f64; 2], a: f64| Vec3::new(x, ry * a.det_sin(), rz * a.det_cos());
        // One-sided tangents of a curve at its parameter `t`: just before and just after.
        let sides = |c: &CurveN<4>, t: f64| -> (Vec3, Vec3) {
            let [t0, t1] = range(c);
            let h = 1e-9 * (t1 - t0);
            let tan = |t: f64| point_tangent(c, (t - t0) / (t1 - t0)).unwrap().1;
            (tan(t - h), tan(t + h))
        };
        let joints = |c: &CurveN<4>| -> Vec<f64> {
            let [t0, t1] = range(c);
            let inside = c.knots.iter().copied().filter(|k| *k > t0 && *k < t1);
            let mut repeated: Vec<f64> = inside.filter(|k| c.knots.iter().filter(|x| *x == k).count() >= c.degree).collect();
            repeated.dedup();
            repeated
        };
        let skins = [([[120.0; 2], [142.0; 2], [115.0; 2]], std::f64::consts::FRAC_PI_2), ([[120.0, 100.0], [142.0, 130.0], [115.0, 90.0]], 1.2)];
        for (radii, reach) in skins {
            let sections: Vec<Vec<crate::Frame>> = radii
                .iter()
                .zip([0.0, 300.0, 600.0])
                .map(|(r, x)| {
                    (0..9)
                        .map(|k| crate::Frame { p: at(x, *r, reach * f64::from(k) / 8.0), leave: Vec3::X, bend: Vec3::ZERO, bend_change: Vec3::ZERO })
                        .collect()
                })
                .collect();
            let skin = crate::loft_blend(&sections, [crate::bridge::Continuity::G0; 2], [0.0; 2], 9).unwrap();
            assert!(skin.is_surface() && skin.face_count() == 1);
            let (middle, on_skin) = (at(300.0, radii[1], reach), at(300.0, radii[1], reach / 2.0));
            let edge = [middle];
            // The edge as the skin holds it: one joint, at the middle section.
            let (chain, _) = picked_rim_chain(&skin, &edge).unwrap();
            let [(e, forward)] = chain.as_slice() else { panic!("one edge: {chain:?}") };
            let own = base_curve(skin.record(), *e, *forward).unwrap();
            assert_eq!(joints(&own), [0.5], "to {reach}: the edge's knots {:?}", own.knots);
            for mode in [RuledMode::Normal, RuledMode::Tangent] {
                let r = ruled(mode, 20.0, on_skin);
                let plan = planned(&skin, &edge, &r, &[], Follow::OrSmoother, true).unwrap();
                let [strip] = plan.strips.as_slice() else { panic!("one strip: {}", plan.strips.len()) };
                assert_eq!(plan.free, [true], "{mode:?} to {reach}: the rulings turn along the edge");
                assert!(joints(&strip.base).is_empty(), "{mode:?} to {reach}: the strip's edge keeps a joint: {:?}", strip.base.knots);
                // One copy of the knot is gone, so one control point, and the two spans are halved a
                // number of times, one point more for each span that adds.
                let halvings = 0..=solidcore_ops::ruled_strip::MAX_HALVINGS;
                let counts: Vec<usize> = halvings.map(|h| own.ctrl.len() - 1 + 2 * ((1 << h) - 1)).collect();
                assert!(counts.contains(&strip.base.ctrl.len()), "{mode:?} to {reach}: {:?}, one of {counts:?}", strip.base.knots);
                assert_eq!(strip.top.knots, strip.base.knots);
                let there = point(&strip.base, 0.5).unwrap();
                assert!(there.dist(middle) < 1e-9, "{mode:?} to {reach}: the edge at 1/2 is {there:?}, the section's station {middle:?}");
                let (before, after) = sides(&strip.base, 0.5);
                assert!(before.cross(after).len() <= 1e-6 * before.len() * after.len(), "{mode:?} to {reach}: the edge is smooth at 1/2");
                let (far_before, far_after) = sides(&strip.top, 0.5);
                let kink = far_before.cross(far_after).len() / (far_before.len() * far_after.len());
                assert!(kink <= 1e-6 && far_before.dot(far_after) > 0.0, "{mode:?} to {reach}: the far curve turns by {kink} rad at 1/2");
                let (edge_ratio, far_ratio) = (before.len() / after.len(), far_before.len() / far_after.len());
                assert!(rel(far_ratio, edge_ratio) <= 1e-6, "{mode:?} to {reach}: the far curve's speeds at 1/2: {far_ratio} vs {edge_ratio}");
                let s = ruled_surface(&skin, &edge, &r).unwrap();
                assert!(s.is_surface() && s.face_count() == 1, "{mode:?} to {reach}");
                // Handles for the edge's own knots: taken as they are, on those knots.
                let old: Vec<Vec3> = (1..own.ctrl.len() - 1).map(|i| Vec3::new(f64::from(i as u32), 0.0, 0.0)).collect();
                let kept = planned(&skin, &edge, &r, &[Some(old.clone())], Follow::OrSmoother, true).unwrap();
                assert_eq!(kept.strips[0].top.knots, own.knots, "{mode:?} to {reach}");
                let ctrl: Vec<Vec3> = kept.strips[0].top.ctrl.iter().map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])).collect();
                assert!(ctrl[1..ctrl.len() - 1].iter().zip(&old).all(|(a, b)| a.dist(*b) < 1e-12), "{mode:?} to {reach}: {ctrl:?}");
            }
        }
    }

    /// A wall 20 tall over plane cubics, each starting where the one before ends: one face when
    /// they are pieces of `one` curve, else a face each.
    fn wall(spans: &[[(f64, f64); 4]], one: bool) -> Body {
        let v = |(x, y)| Vec2::new(x, y);
        let chain = spans.iter().map(|[a, b, c, d]| solidcore_record::Seg2::Cubic { p0: v(*a), p1: v(*b), p2: v(*c), p3: v(*d) }).collect();
        crate::surfaces::extrude_sheet_whole_curves(&Plane::XY, &[chain], 0.0, 20.0, &|_, _| one).unwrap()
    }

    /// [`wall`] in one face where the cubics' curvature jumps from one to the next, which an
    /// extrude makes a face each side of: they are the spans of one spline, tangent where they meet.
    fn spline_wall(spans: &[[(f64, f64); 4]]) -> Body {
        let n = spans.len();
        let mut knots = vec![0.0; 4];
        knots.extend((1..n).flat_map(|i| [i as f64; 3]));
        knots.extend([n as f64; 4]);
        let ends = spans.iter().flat_map(|s| &s[..3]).chain(spans.last().map(|s| &s[3]));
        let foot = CurveN { degree: 3, knots, ctrl: ends.map(|(x, y)| [*x, *y, 0.0, 1.0]).collect() };
        let up = Vec3::Z * 20.0;
        let reading = |f: f64| {
            let (p, t) = point_tangent(&foot, f).unwrap();
            let t = t.normalized().unwrap();
            (p, t, t.cross(Vec3::Z), Vec3::Z)
        };
        let ends = Sampled { first: reading(0.0), last: reading(1.0), planar: false, affine: None };
        let (start, end) = (ends.first.0, ends.last.0);
        let reach = Reach { over: [0.0, 1.0], ends: [start + up, end + up], met: false };
        let strip = Strip::new(foot.clone(), mapped(&foot, |p| p + up), &ends, &reach);
        let face = strip.face(&[start, start + up], &[end, end + up], start + up, end + up, 1e-6).unwrap();
        sheet_of(vec![(face, vec![record::generated(vec![])])], true, &[]).unwrap()
    }

    /// The point of a plane cubic at `t` and its derivative there.
    fn cubic([a, b, c, d]: &[(f64, f64); 4], t: f64) -> (Vec2, Vec2) {
        let (p, s) = ([a, b, c, d].map(|(x, y)| Vec2::new(*x, *y)), 1.0 - t);
        (
            p[0] * (s * s * s) + p[1] * (3.0 * s * s * t) + p[2] * (3.0 * s * t * t) + p[3] * (t * t * t),
            (p[1] - p[0]) * (3.0 * s * s) + (p[2] - p[1]) * (6.0 * s * t) + (p[3] - p[2]) * (3.0 * t * t),
        )
    }

    /// How long plane cubics are, and by how much they turn to the left.
    fn length_and_turn(spans: &[[(f64, f64); 4]]) -> (f64, f64) {
        spans.iter().map(|s| part(s, 0.0, 1.0)).fold((0.0, 0.0), |(l, t), (length, turn)| (l + length, t + turn))
    }

    /// How long a plane cubic is from `t0` to `t1` and by how much it turns to the left there
    /// (Simpson's rule on its speed; the turns between close tangents).
    fn part(span: &[(f64, f64); 4], t0: f64, t1: f64) -> (f64, f64) {
        let (n, h) = (2000, (t1 - t0) / 2000.0);
        let der = |i: f64| cubic(span, t0 + h * i).1;
        let (mut length, mut turn) = (0.0, 0.0);
        for i in (0..n).map(f64::from) {
            let (a, m, z) = (der(i), der(i + 0.5), der(i + 1.0));
            length += (a.len() + 4.0 * m.len() + z.len()) * h / 6.0;
            turn += (a.x * z.y - a.y * z.x).det_atan2(a.x * z.x + a.y * z.y);
        }
        (length, turn)
    }

    /// The area of a strip `width` wide off the top of a wall over plane cubics, its rulings at
    /// `angle` from the wall's normal, integrated apart from the kernel. A ruling is
    /// w = σ cos(angle) n + sin(angle) z, n the unit normal to the left of the curve and σ the side
    /// the strip leaves on, square to the unit tangent t. Along the arc n' = -κ t, κ the curvature,
    /// so with X = c(s) + v w, X_s = (1 - σ v κ cos(angle)) t and X_v = w are square to each other
    /// and the area is ∫∫ (1 - σ v κ cos(angle)) dv ds = width · length - σ cos(angle) width² / 2 · turn,
    /// as long as no ruling reaches its centre of curvature.
    fn strip_area(spans: &[[(f64, f64); 4]], width: f64, angle: f64, side: f64) -> f64 {
        let (length, turn) = length_and_turn(spans);
        width * length - side * angle.det_cos() * width * width / 2.0 * turn
    }

    /// How much of two strips (as [`strip_area`]) lies past one another at the inside corner where
    /// the cubic `a` ends and `b` starts, integrated apart from the kernel. At the height of the
    /// rulings' points v out, both walls' strips are the curves moved c = σ v cos(angle) to the
    /// left; they cross at some a(t), b(u), and what a's has past t and b's before u is lost:
    /// their lengths there less c times their turns.
    fn overlap(a: &[(f64, f64); 4], b: &[(f64, f64); 4], width: f64, angle: f64, side: f64) -> f64 {
        let lost = |v: f64| {
            let c = side * v * angle.det_cos();
            let moved = |s: &[(f64, f64); 4], t: f64| {
                let (p, d) = cubic(s, t);
                p + Vec2::new(-d.y, d.x) * (c / d.len())
            };
            // The moved curve's own derivative: outside a bend it runs faster than the cubic.
            let along = |s: &[(f64, f64); 4], t: f64| (moved(s, t + 1e-6) - moved(s, t - 1e-6)) * 0.5e6;
            let (mut t, mut u) = (1.0, 0.0);
            for _ in 0..50 {
                // Along both tangents to where they cross.
                let (dp, dq) = (along(a, t), along(b, u));
                let (w, det) = (moved(b, u) - moved(a, t), dp.y * dq.x - dp.x * dq.y);
                t += (w.y * dq.x - w.x * dq.y) / det;
                u += (dp.x * w.y - dp.y * w.x) / det;
            }
            assert!(moved(a, t).dist(moved(b, u)) < 1e-10 && t <= 1.0 && u >= 0.0, "{t}, {u} at {v}");
            let ((la, ta), (lb, tb)) = (part(a, t, 1.0), part(b, 0.0, u));
            la - c * ta + lb - c * tb
        };
        let (n, h) = (20, width / 20.0);
        (0..n).map(f64::from).map(|i| (lost(h * i) + 4.0 * lost(h * (i + 0.5)) + lost(h * (i + 1.0))) * h / 6.0).sum()
    }

    /// The side σ (see [`strip_area`]) a strip off the top of [`wall`] leaves on, read from its
    /// corner over the curve's start.
    fn side_of(s: &Body, spans: &[[(f64, f64); 4]], width: f64, angle: f64) -> f64 {
        let (p, t) = cubic(&spans[0], 0.0);
        let left = Vec2::new(-t.y, t.x) * (1.0 / t.len());
        let corner = |side: f64| {
            let out = left * (side * width * angle.det_cos());
            Vec3::new(p.x + out.x, p.y + out.y, 20.0 + width * angle.det_sin())
        };
        let found = |side: f64| s.record().vertices.iter().any(|v| Vec3::new(v.point[0], v.point[1], v.point[2]).dist(corner(side)) < 1e-6);
        match (found(1.0), found(-1.0)) {
            (true, false) => 1.0,
            (false, true) => -1.0,
            sides => panic!("the strip's corner is on neither side, or both: {sides:?}"),
        }
    }

    /// Two bends, the tightest of radius 13.3, 48.8 long.
    const WAVE: [(f64, f64); 4] = [(0.0, 0.0), (15.0, 12.0), (30.0, -14.0), (45.0, 4.0)];

    /// #40675: strips off a wavy wall's top edge, tilted or along its normal, on either side and
    /// from wide to a thousandth of a millimetre, have the area their rulings sweep, so their far
    /// edge is the width asked away all along. A far edge within `tol` of the rulings' ends moves
    /// that area by no more than about `tol` times its length. The smoother far curve is 3 mm off
    /// however narrow the strip is: 0.5 wide it made four to five times the area.
    #[test]
    fn a_strip_off_a_wavy_edge_is_as_wide_as_asked() {
        let b = wall(&[WAVE], true);
        let (middle, _) = cubic(&WAVE, 0.5);
        let edge = [Vec3::new(middle.x, middle.y, 20.0)];
        let (length, _) = length_and_turn(&[WAVE]);
        for degrees in [0.0, 50.0, 70.0, 130.0] {
            for flip in [false, true] {
                for width in [0.001, 0.5, 2.0, 5.0] {
                    let angle = f64::to_radians(degrees);
                    let mode = if degrees == 0.0 { RuledMode::Normal } else { RuledMode::Angle { angle, reference: None } };
                    let r = Ruled { distance: width, mode, flip, corners: RuledCorners::Mitre, face: None, chain_side: None };
                    let s = ruled_surface(&b, &edge, &r).unwrap();
                    let told = format!("{degrees} degrees, {width} wide, flip {flip}");
                    assert!(s.is_surface() && s.face_count() == 1, "{told}");
                    // Flipped, a ruling is the other way round: the strip hangs down.
                    let up = if flip { angle + PI } else { angle };
                    let want = strip_area(&[WAVE], width, up, side_of(&s, &[WAVE], width, up));
                    let tol = solidcore_ops::ruled_strip::far_tolerance(b.size(), width);
                    assert!((area(&s) - want).abs() < 2.0 * tol * length, "{told}: {} mm², not {want}", area(&s));
                }
            }
        }
    }

    /// The strips off the two halves of a wall (its curve cut at its middle by de Casteljau's
    /// construction: the same points) add up to the strip off the whole wall.
    #[test]
    fn strips_off_two_halves_add_up_to_the_whole() {
        let mid = |a: (f64, f64), b: (f64, f64)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let [p0, p1, p2, p3] = WAVE;
        let (a, m, z) = (mid(p0, p1), mid(p1, p2), mid(p2, p3));
        let (am, mz) = (mid(a, m), mid(m, z));
        let c = mid(am, mz);
        for mode in [RuledMode::Normal, RuledMode::Angle { angle: 70f64.to_radians(), reference: None }] {
            let strip = |span: [(f64, f64); 4]| {
                let (middle, _) = cubic(&span, 0.5);
                let r = Ruled { distance: 2.0, mode, flip: false, corners: RuledCorners::Mitre, face: None, chain_side: None };
                area(&ruled_surface(&wall(&[span], true), &[Vec3::new(middle.x, middle.y, 20.0)], &r).unwrap())
            };
            let (whole, halves) = (strip(WAVE), strip([p0, a, am, c]) + strip([c, mz, z, p3]));
            assert!(rel(halves, whole) < 1e-3, "{mode:?}: {halves} mm² in halves, {whole} whole");
        }
    }

    /// An edge whose curvature jumps at a joint inside it (a bend, then a straight run into a
    /// wide one: tangent, no more): the strip's true far edge has a jump of speed there no curve as
    /// smooth as the edge can follow to the tolerance. It is followed as closely as can be, not
    /// given up for the smoother far curve, millimetres off.
    #[test]
    fn a_strip_past_a_jump_of_curvature_is_as_wide_as_asked() {
        let bends = [[(0.0, 0.0), (5.0, 0.0), (10.0, 3.0), (12.0, 8.0)], [(12.0, 8.0), (14.0, 13.0), (16.0, 18.0), (18.0, 23.0)]];
        let b = spline_wall(&bends);
        assert_eq!(b.face_count(), 1);
        for flip in [false, true] {
            let r = Ruled { distance: 2.0, mode: RuledMode::Normal, flip, corners: RuledCorners::Mitre, face: None, chain_side: None };
            let s = ruled_surface(&b, &[Vec3::new(12.0, 8.0, 20.0)], &r).unwrap();
            let up = if flip { PI } else { 0.0 };
            let want = strip_area(&bends, 2.0, up, side_of(&s, &bends, 2.0, up));
            assert!(rel(area(&s), want) < 1e-3, "flip {flip}: {} mm², not {want}", area(&s));
        }
    }

    /// Along a chain of smoothly joined edges the strips follow their rulings, share their sides and
    /// have the area of the whole; where one of them would fold (its edge's bend tighter than the
    /// strip is wide) only that one is on the smoother far curve, and they still share the side.
    #[test]
    fn a_chain_follows_its_rulings_but_for_a_strip_that_would_fold() {
        let wide = [(0.0, 0.0), (10.0, 0.0), (20.0, 4.0), (30.0, 4.0)];
        let tight = [(30.0, 4.0), (38.0, 4.0), (38.0, 10.0), (38.0, 14.0)];
        let spans = [wide, tight];
        let b = wall(&spans, false);
        assert_eq!(b.face_count(), 2);
        let at = spans.map(|s| cubic(&s, 0.5).0).map(|p| Vec3::new(p.x, p.y, 20.0));
        let normal =
            |distance: f64, flip: bool| Ruled { distance, mode: RuledMode::Normal, flip, corners: RuledCorners::Mitre, face: None, chain_side: None };
        let mut inside = None;
        for flip in [false, true] {
            let s = ruled_surface(&b, &at, &normal(1.0, flip)).unwrap();
            assert_eq!((s.face_count(), shared(&s)), (2, 1), "flip {flip}");
            let up = if flip { PI } else { 0.0 };
            let side = side_of(&s, &spans, 1.0, up);
            let want = strip_area(&spans, 1.0, up, side);
            assert!(rel(area(&s), want) < 1e-3, "flip {flip}: {} mm², not {want}", area(&s));
            // The curve turns to the left: its bend's centre is on the side where that shortens the strip.
            if side * up.det_cos() > 0.0 {
                inside = Some(flip);
            }
        }
        let r = normal(12.0, inside.expect("one of the sides is inside the bend"));
        let plan = planned(&b, &at, &r, &[], Follow::OrSmoother, true).unwrap();
        let far_off = |s: &Strip| {
            let ends = (0..=64).map(|i| f64::from(i) / 64.0);
            // Square to the edge and 12 long: how far each ruling is from that.
            ends.map(|f| (point(&s.top, f).unwrap().dist(point(&s.base, f).unwrap()) - 12.0).abs()).fold(0.0, f64::max)
        };
        let mut off: Vec<(f64, f64)> = plan.strips.iter().map(|s| (point(&s.base, 0.5).unwrap().x, far_off(s))).collect();
        off.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(off[0].1 < 0.01 && off[1].1 > 0.1, "only the tight bend's strip is off its rulings: {off:?}");
        let s = ruled_surface(&b, &at, &r).unwrap();
        assert_eq!((s.face_count(), shared(&s)), (2, 1));
    }

    /// Strips wider than their edge's tightest bend, on its inside, would fold over themselves:
    /// they keep the smoother far curve they were always given, point for point, and build.
    #[test]
    fn a_strip_that_would_fold_keeps_its_smoother_far_curve() {
        let b = wall(&[WAVE], true);
        let (middle, _) = cubic(&WAVE, 0.5);
        let edge = [Vec3::new(middle.x, middle.y, 20.0)];
        for flip in [false, true] {
            let r = Ruled { distance: 20.0, mode: RuledMode::Normal, flip, corners: RuledCorners::Mitre, face: None, chain_side: None };
            assert!(
                matches!(planned(&b, &edge, &r, &[], Follow::Within(0.01), true), Err(KernelError::Invalid(m)) if m.contains("fold over itself"))
            );
            let [kept, smoother] = [Follow::OrSmoother, Follow::Smoother].map(|f| planned(&b, &edge, &r, &[], f, true).unwrap());
            assert!(!kept.follows);
            assert_eq!(kept.strips[0].top.ctrl, smoother.strips[0].top.ctrl, "flip {flip}");
            assert_eq!(kept.strips[0].top.ctrl.len(), 4, "the edge's own knots");
            assert_eq!(ruled_surface(&b, &edge, &r).unwrap().face_count(), 1);
        }
    }

    /// The handles of a strip that follows its rulings, given back as they are, make the same
    /// strip. Those of the edge's own knots (two on a cubic), as designs saved before hold them, are
    /// still taken; any other number is refused.
    #[test]
    fn handles_of_a_strip_that_follows_its_rulings_go_back_in() {
        let b = wall(&[WAVE], true);
        let (middle, _) = cubic(&WAVE, 0.5);
        let edge = [Vec3::new(middle.x, middle.y, 20.0)];
        let r = Ruled { distance: 2.0, mode: RuledMode::Normal, flip: false, corners: RuledCorners::Mitre, face: None, chain_side: None };
        let handles = ruled_far_handles(&b, &edge, &r).unwrap();
        let count = handles[0].as_ref().unwrap().len();
        assert!(count > 2, "{count}");
        let (plain, given) = (ruled_surface(&b, &edge, &r).unwrap(), ruled_surface_with(&b, &edge, &r, &handles).unwrap());
        assert!((area(&plain) - area(&given)).abs() < 1e-9, "{} and {} mm²", area(&plain), area(&given));
        let own = vec![Vec3::new(15.0, 5.0, 22.0), Vec3::new(30.0, 5.0, 22.0)];
        let plan = planned(&b, &edge, &r, &[Some(own.clone())], Follow::OrSmoother, true).unwrap();
        let ctrl: Vec<Vec3> = plan.strips[0].top.ctrl.iter().map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])).collect();
        assert_eq!(ctrl.len(), 4);
        assert!(ctrl[1..3].iter().zip(&own).all(|(a, b)| a.dist(*b) < 1e-12), "{ctrl:?}");
        // A cubic's 4 points with its span halved are 5, 7, 11, ...: four handles are none of them.
        let e = ruled_surface_with(&b, &edge, &r, &[Some(vec![Vec3::ZERO; 4])]).unwrap_err().to_string();
        assert!(e.contains("takes 2 far-curve handles"), "{e}");
    }

    /// Inside a horseshoe 10 wide at its neck a strip 6 wide that follows its rulings would cross
    /// itself, though no bend there is tighter than 9: the strip built is the smoother one. The
    /// handles listed are that strip's, so given back as they are they make the same surface, not the
    /// one that crosses itself.
    #[test]
    fn handles_of_a_strip_that_would_cross_itself_are_those_of_the_strip_built() {
        let left = [
            [(-12.0, 28.0), (-8.0, 23.0), (-5.0, 19.0), (-5.0, 14.0)],
            [(-5.0, 14.0), (-5.0, 9.0), (-12.0, 7.0), (-12.0, 0.0)],
            [(-12.0, 0.0), (-12.0, -7.0), (-7.0, -12.0), (0.0, -12.0)],
        ];
        let right = left.iter().rev().map(|s| [s[3], s[2], s[1], s[0]].map(|(x, y)| (-x, y)));
        let spans: Vec<_> = left.iter().copied().chain(right).collect();
        let b = spline_wall(&spans);
        assert_eq!(b.face_count(), 1);
        let edge = [Vec3::new(0.0, -12.0, 20.0)];
        // The side where the strip can follow its rulings is the inside: outside, it folds at the neck.
        let sides = [false, true].map(|flip| Ruled {
            distance: 6.0,
            mode: RuledMode::Normal,
            flip,
            corners: RuledCorners::Mitre,
            face: None,
            chain_side: None,
        });
        let inside: Vec<Ruled> = sides.into_iter().filter(|r| planned(&b, &edge, r, &[], Follow::OrSmoother, true).unwrap().follows).collect();
        let [r] = inside.as_slice() else { panic!("one side: {inside:?}") };
        let crossed = |s: &Body| s.crossed_face_loops().unwrap();
        let following = built(&b, r, planned(&b, &edge, r, &[], Follow::OrSmoother, true).unwrap()).unwrap();
        assert_eq!(crossed(&following), 1, "a strip that follows its rulings crosses itself");
        let plain = ruled_surface(&b, &edge, r).unwrap();
        let given = ruled_surface_with(&b, &edge, r, &ruled_far_handles(&b, &edge, r).unwrap()).unwrap();
        assert_eq!((crossed(&plain), crossed(&given)), (0, 0));
        assert!((area(&plain) - area(&given)).abs() < 1e-9, "{} and {} mm²", area(&plain), area(&given));
    }

    /// The turn to the left from where the plane cubic `a` ends to where `b` starts.
    fn corner_turn(a: &[(f64, f64); 4], b: &[(f64, f64); 4]) -> f64 {
        let (p, q) = (cubic(a, 1.0).1, cubic(b, 0.0).1);
        (p.x * q.y - p.y * q.x).det_atan2(p.x * q.x + p.y * q.y)
    }

    /// The area of the sector between two strips at an outside corner of a wall that turns by `turn`.
    /// The wall is upright, so its rulings turn about the upright direction and lean by `angle` all the
    /// way round (#41463): each reaches |cos(angle)| of the width out from that axis. They sweep a cone
    /// of width² / 2 · |cos(angle)| · turn, for flat strips (`angle` 0 or π) a fan.
    fn sector_area(turn: f64, width: f64, angle: f64) -> f64 {
        width * width / 2.0 * angle.det_cos().abs() * turn
    }

    /// Strips off the top edges of `spans`, one after another (`closed`: round to the first), as
    /// `r` says and with round corners, are those edges' strips, less what overlaps at each inside
    /// corner ([`overlap`]), with a sector at each outside one ([`sector_area`]). Neighbours share
    /// their sides, and nothing crosses itself.
    fn assert_strips(b: &Body, spans: &[[(f64, f64); 4]], closed: bool, r: &Ruled, angle: f64, told: &str) {
        let at: Vec<Vec3> = spans.iter().map(|s| cubic(s, 0.5).0).map(|p| Vec3::new(p.x, p.y, 20.0)).collect();
        let s = ruled_surface(b, &at, r).unwrap_or_else(|e| panic!("{told}: {e}"));
        let up = if r.flip { angle + PI } else { angle };
        let alone = ruled_surface(b, &at[..1], r).unwrap();
        let side = side_of(&alone, &spans[..1], r.distance, up);
        let mut want: f64 = spans.iter().map(|x| strip_area(&[*x], r.distance, up, side)).sum();
        let (mut sectors, n) = (0, spans.len());
        for i in 0..n - usize::from(!closed) {
            let (x, y) = (&spans[i], &spans[(i + 1) % n]);
            // The strip leaves to the left where σ cos(angle) > 0: a turn to the left is inside there.
            let turn = corner_turn(x, y);
            if turn * side * up.det_cos() > 0.0 {
                want -= overlap(x, y, r.distance, up, side);
            } else {
                want += sector_area(turn.abs(), r.distance, up);
                sectors += 1;
            }
        }
        assert_eq!((s.face_count(), shared(&s)), (n + sectors, n + sectors - usize::from(!closed)), "{told}");
        assert_eq!(s.crossed_face_loops().unwrap(), 0, "{told}");
        let tol = solidcore_ops::ruled_strip::far_tolerance(b.size(), r.distance);
        let bound = 2.0 * tol * length_and_turn(spans).0;
        assert!((area(&s) - want).abs() < bound, "{told}: {} mm², not {want}", area(&s));
    }

    /// #40960: at a corner that turns towards the strips they overlap, and each is cut back to
    /// where it meets the other: a sharp corner (50 degrees) and a blunt one (5), leaning and flat
    /// strips, from 0.05 to 4 wide, on the inside and, with a sector between them, on the outside.
    #[test]
    fn curved_strips_are_cut_back_at_an_inside_corner() {
        let first = [(0.0, 0.0), (10.0, 3.0), (20.0, 3.0), (30.0, 0.0)];
        let sharp = [(30.0, 0.0), (36.0, 4.0), (48.0, 6.0), (60.0, 2.0)];
        let blunt = [(30.0, 0.0), (40.0, -2.0), (50.0, -2.0), (60.0, 2.0)];
        for (second, corner) in [(sharp, "sharp"), (blunt, "blunt")] {
            let spans = [first, second];
            let b = wall(&spans, false);
            for degrees in [0.0, 54.3] {
                for flip in [false, true] {
                    for width in [0.05, 0.25, 1.0, 4.0] {
                        let angle = f64::to_radians(degrees);
                        let mode = if degrees == 0.0 { RuledMode::Normal } else { RuledMode::Angle { angle, reference: None } };
                        let r = Ruled { distance: width, mode, flip, corners: RuledCorners::Round, face: None, chain_side: None };
                        assert_strips(&b, &spans, false, &r, angle, &format!("{corner}, {degrees} degrees, {width} wide, flip {flip}"));
                    }
                }
            }
        }
    }

    /// A short edge between two inside corners: its strip is cut back from both ends, and past a width
    /// of 8.944 nothing of its far edge is left (its neighbours' far edges cross it in the wrong order),
    /// so that the strips beside it would run into one another. 5 wide the three are cut back; 15 wide
    /// the corner is refused by its place, not built on smoother strips. Flat strips reach as far
    /// sideways at 5.749, and are refused at 7.
    #[test]
    fn a_strip_used_up_between_two_inside_corners_is_refused() {
        let spans = [
            [(0.0, 0.0), (9.49, 0.0), (20.3, -11.05), (17.15, -20.0)],
            [(17.15, -20.0), (17.2, -20.55), (17.23, -20.98), (17.2, -21.54)],
            [(17.2, -21.54), (19.9, -28.66), (10.57, -37.67), (2.97, -37.2)],
        ];
        let b = wall(&spans, false);
        let at = spans.map(|s| cubic(&s, 0.5).0).map(|p| Vec3::new(p.x, p.y, 20.0));
        let angle = 50f64.to_radians();
        let leaning = |distance: f64| Ruled {
            distance,
            mode: RuledMode::Angle { angle, reference: None },
            flip: true,
            corners: RuledCorners::Round,
            face: None,
            chain_side: None,
        };
        assert_strips(&b, &spans, false, &leaning(5.0), angle, "5 wide");
        for r in [leaning(15.0), Ruled { mode: RuledMode::Normal, ..leaning(7.0) }] {
            let e = ruled_surface(&b, &at, &r).unwrap_err().to_string();
            assert!(e.contains("overlap at the corner at [17.") && e.contains(CANT_CUT), "{r:?}: {e}");
        }
    }

    /// Whether a corner is inside is the edges' to say: on smoother strips, whose far edges point
    /// along their chords, an inside corner is still one. The first two curves above turn towards
    /// the strips by 24.6 degrees; judged by their chords' directions they would turn away from them.
    #[test]
    fn a_smoother_far_edge_does_not_turn_an_inside_corner_out() {
        let spans = [[(0.0, 0.0), (9.49, 0.0), (20.3, -11.05), (17.15, -20.0)], [(17.15, -20.0), (17.2, -20.55), (17.23, -20.98), (17.2, -21.54)]];
        assert!((corner_turn(&spans[0], &spans[1]).to_degrees() - 24.584).abs() < 0.01);
        let b = wall(&spans, false);
        let at = spans.map(|s| cubic(&s, 0.5).0).map(|p| Vec3::new(p.x, p.y, 20.0));
        let mode = RuledMode::Angle { angle: 50f64.to_radians(), reference: None };
        let r = Ruled { distance: 2.0, mode, flip: true, corners: RuledCorners::Round, face: None, chain_side: None };
        for follow in [Follow::OrSmoother, Follow::Smoother] {
            let plan = planned(&b, &at, &r, &[], follow, true).unwrap();
            let [first, second] = plan.strips.as_slice() else { panic!("two strips: {}", plan.strips.len()) };
            let joint = Joint::new(Some(first), Some(second), &plan.mode, r.corners, plan.eps).unwrap();
            assert!(matches!(joint, Joint::Cut { .. } | Joint::Shared { .. }), "followed: {}", plan.follows);
        }
    }

    /// The two halves of a gentle wave, 20 long each, that turn by `turn` degrees to the left where
    /// they meet.
    fn almost_smooth(turn: f64) -> [[(f64, f64); 4]; 2] {
        let (s, c) = (turn.to_radians().det_sin(), turn.to_radians().det_cos());
        [[(-20.0, -2.7), (-13.0, -1.5), (-7.0, 0.0), (0.0, 0.0)], [(0.0, 0.0), (7.0 * c, 7.0 * s), (13.0, 13.0 * s - 1.5), (20.0, 20.0 * s - 2.7)]]
    }

    /// Strips `width` wide off the top edges of `spans`, `degrees` from the wall's normal, on the
    /// side that is inside their first corner, which turns to the left.
    fn on_the_inside(b: &Body, spans: &[[(f64, f64); 4]], width: f64, degrees: f64) -> Ruled {
        let angle = degrees.to_radians();
        let mode = if degrees == 0.0 { RuledMode::Normal } else { RuledMode::Angle { angle, reference: None } };
        let middle = cubic(&spans[0], 0.5).0;
        let inside = [false, true]
            .map(|flip| Ruled { distance: width, mode, flip, corners: RuledCorners::Round, face: None, chain_side: None })
            .into_iter()
            .find(|r| {
                let up = if r.flip { angle + PI } else { angle };
                let one = ruled_surface(b, &[Vec3::new(middle.x, middle.y, 20.0)], r).unwrap();
                side_of(&one, &spans[..1], width, up) * up.det_cos() > 0.0
            });
        inside.expect("one of the two sides is inside")
    }

    /// Curves that miss being tangent by a fraction of a degree to three: the strips overlap by
    /// 0.0002 to 0.16 at their ends, too little or at too flat an angle for one to be cut by the other.
    /// They end where their far edges meet, share that side, and have the area they should.
    #[test]
    fn strips_at_almost_smooth_inside_corners_end_where_their_far_edges_meet() {
        for turn in [0.2, 1.0, 3.0] {
            let spans = almost_smooth(turn);
            assert!((corner_turn(&spans[0], &spans[1]).to_degrees() - turn).abs() < 1e-9);
            let b = wall(&spans, false);
            for degrees in [0.0, 50.0] {
                for width in [0.05, 1.0, 3.0] {
                    let r = on_the_inside(&b, &spans, width, degrees);
                    assert_strips(&b, &spans, false, &r, degrees.to_radians(), &format!("turned {turn}, {degrees} degrees, {width} wide"));
                }
            }
        }
    }

    /// A curve 2 long between two others, turning by a degree at both of its ends: its strip ends
    /// where it meets its neighbours at both.
    #[test]
    fn a_short_strip_between_two_almost_smooth_corners_meets_both_neighbours() {
        let on = |(x, y): (f64, f64), degrees: f64, l: f64| {
            let a = degrees.to_radians();
            (x + l * a.det_cos(), y + l * a.det_sin())
        };
        let (p, q) = ((0.0, 0.0), on((0.0, 0.0), 0.5, 2.0));
        let spans = [
            [(-20.0, -2.7), (-13.0, -1.5), (-7.0, 0.0), p],
            [p, on(p, 1.0, 0.7), on(q, 0.0, -0.7), q],
            [q, on(q, 1.0, 7.0), (15.0, -1.0), (22.0, -2.5)],
        ];
        for k in 0..2 {
            assert!((corner_turn(&spans[k], &spans[k + 1]).to_degrees() - 1.0).abs() < 1e-9, "{k}");
        }
        let b = wall(&spans, false);
        for degrees in [0.0, 50.0] {
            for width in [0.3, 3.0] {
                let r = on_the_inside(&b, &spans, width, degrees);
                assert_strips(&b, &spans, false, &r, degrees.to_radians(), &format!("{degrees} degrees, {width} wide"));
            }
        }
    }

    /// How far strips leaning by 50 degrees that end together lie off the ones their rulings sweep,
    /// measured apart from the kernel: a swept strip's points at the height z over the wall are
    /// z / tan 50° from its curve, square to it. At a corner of one degree they end together, within
    /// the tolerance every strip that follows its rulings has ([`solidcore_ops::ruled_strip::far_tolerance`]);
    /// at one of 50 degrees that would take them farther off, so they are cut by one another.
    #[test]
    fn strips_that_end_together_stay_within_the_tolerance_of_their_rulings() {
        let sharp = [[(0.0, 0.0), (10.0, 3.0), (20.0, 3.0), (30.0, 0.0)], [(30.0, 0.0), (36.0, 4.0), (48.0, 6.0), (60.0, 2.0)]];
        for (spans, width, together) in [(almost_smooth(1.0), 3.0, true), (sharp, 4.0, false)] {
            let b = wall(&spans, false);
            let r = on_the_inside(&b, &spans, width, 50.0);
            let at = spans.map(|s| cubic(&s, 0.5).0).map(|p| Vec3::new(p.x, p.y, 20.0));
            let plan = planned(&b, &at, &r, &[], Follow::OrSmoother, true).unwrap();
            let [first, second] = plan.strips.as_slice() else { panic!("two strips: {}", plan.strips.len()) };
            let joint = Joint::new(Some(first), Some(second), &plan.mode, r.corners, plan.eps).unwrap();
            assert_eq!(matches!(joint, Joint::Shared { .. }), together, "{width} wide");
            assert_eq!(matches!(joint, Joint::Cut { .. }), !together, "{width} wide");
            if !together {
                continue;
            }
            let tol = solidcore_ops::ruled_strip::far_tolerance(b.size(), width);
            let mut worst = 0.0f64;
            for (strip, span) in plan.strips.iter().zip(&spans) {
                let curve: Vec<Vec2> = (0..=4000).map(|i| cubic(span, f64::from(i) / 4000.0).0).collect();
                for i in 0..=32 {
                    let f = f64::from(i) / 32.0;
                    let (near, far) = (point(&strip.base, f).unwrap(), point(&strip.top, f).unwrap());
                    for v in [0.25, 0.5, 0.75, 1.0] {
                        let p = near + (far - near) * v;
                        let (out, up) = (curve.iter().map(|q| q.dist(Vec2::new(p.x, p.y))).fold(f64::MAX, f64::min), (p.z - 20.0).abs());
                        let (s, c) = (50f64.to_radians().det_sin(), 50f64.to_radians().det_cos());
                        // Square to the swept strip, which rises by tan 50° outwards.
                        worst = worst.max((out * s - up * c).abs());
                    }
                }
            }
            assert!(worst < tol, "{worst} mm off, the tolerance is {tol}");
        }
    }

    /// A corner that can't be cut back is refused even where smoother strips could be: the second
    /// curve is short, and the first one's strip, 6 wide, passes over all of it, so their far edges
    /// meet nowhere. The smoother strips' do, and those can be cut, but they aren't what was asked.
    #[test]
    fn a_refused_corner_is_not_built_on_smoother_strips() {
        let spans = [[(-13.11, 0.0), (-9.54, -2.89), (-4.22, 1.79), (0.0, 0.0)], [(0.0, 0.0), (1.04, 0.69), (1.74, 1.77), (1.95, 3.0)]];
        let b = wall(&spans, false);
        let r = on_the_inside(&b, &spans, 6.0, 50.0);
        let at = spans.map(|s| cubic(&s, 0.5).0).map(|p| Vec3::new(p.x, p.y, 20.0));
        let smoother = built(&b, &r, planned(&b, &at, &r, &[], Follow::Smoother, true).unwrap()).expect("the smoother strips can be cut");
        assert_eq!(smoother.crossed_face_loops().unwrap(), 0);
        let e = ruled_surface(&b, &at, &r).unwrap_err().to_string();
        assert!(e.contains(CANT_CUT), "{e}");
    }

    /// Edges that meet almost smoothly, turning by 1e-5 rad towards the strips: a strip 1 wide
    /// overlaps its neighbour by 1e-5, less than their tolerance, so they share their side.
    #[test]
    fn strips_at_an_almost_smooth_inside_corner_share_their_side() {
        let spans = [[(0.0, 0.0), (10.0, 3.0), (20.0, 0.0), (30.0, 0.0)], [(30.0, 0.0), (40.0, 1e-4), (50.0, 3.0), (60.0, 0.0)]];
        assert!((corner_turn(&spans[0], &spans[1]) - 1e-5).abs() < 1e-9);
        let b = wall(&spans, false);
        let at = spans.map(|s| cubic(&s, 0.5).0).map(|p| Vec3::new(p.x, p.y, 20.0));
        let mut inside = 0;
        for flip in [false, true] {
            let r = Ruled { distance: 1.0, mode: RuledMode::Normal, flip, corners: RuledCorners::Round, face: None, chain_side: None };
            let up = if flip { PI } else { 0.0 };
            let side = side_of(&ruled_surface(&b, &at[..1], &r).unwrap(), &spans[..1], 1.0, up);
            if side * up.det_cos() < 0.0 {
                continue;
            }
            inside += 1;
            let s = ruled_surface(&b, &at, &r).unwrap();
            assert_eq!((s.face_count(), shared(&s)), (2, 1));
            let want = strip_area(&spans, 1.0, up, side);
            assert!(rel(area(&s), want) < 1e-3, "{} mm², not {want}", area(&s));
        }
        assert_eq!(inside, 1);
    }

    /// Round a lens of two curves, on the inside: both strips are cut back at both corners, by one
    /// another. On the outside each corner has its sector.
    #[test]
    fn two_strips_that_meet_at_both_ends_are_cut_back_at_both() {
        let spans = [[(0.0, 0.0), (10.0, -8.0), (20.0, -8.0), (30.0, 0.0)], [(30.0, 0.0), (20.0, 8.0), (10.0, 8.0), (0.0, 0.0)]];
        let b = wall(&spans, false);
        for degrees in [0.0, 60.0] {
            for flip in [false, true] {
                let angle = f64::to_radians(degrees);
                let mode = if degrees == 0.0 { RuledMode::Normal } else { RuledMode::Angle { angle, reference: None } };
                let r = Ruled { distance: 1.0, mode, flip, corners: RuledCorners::Round, face: None, chain_side: None };
                assert_strips(&b, &spans, true, &r, angle, &format!("{degrees} degrees, flip {flip}"));
            }
        }
    }

    /// A plane strip under a straight edge and a curved one beside it are cut back the same way.
    #[test]
    fn a_plane_strip_and_a_curved_one_are_cut_back_at_an_inside_corner() {
        let v = Vec2::new;
        let (line, curve) = ([(-30.0, 0.0), (-20.0, 0.0), (-10.0, 0.0), (0.0, 0.0)], [(0.0, 0.0), (8.0, 6.0), (18.0, 10.0), (30.0, 10.0)]);
        let chain = vec![
            solidcore_record::Seg2::Line { a: v(-30.0, 0.0), b: v(0.0, 0.0) },
            solidcore_record::Seg2::Cubic { p0: v(0.0, 0.0), p1: v(8.0, 6.0), p2: v(18.0, 10.0), p3: v(30.0, 10.0) },
        ];
        let b = crate::extrude_sheet(&Plane::XY, &[chain], 0.0, 20.0).unwrap();
        for degrees in [0.0, 54.3] {
            for flip in [false, true] {
                let angle = f64::to_radians(degrees);
                let mode = if degrees == 0.0 { RuledMode::Normal } else { RuledMode::Angle { angle, reference: None } };
                let r = Ruled { distance: 2.0, mode, flip, corners: RuledCorners::Round, face: None, chain_side: None };
                assert_strips(&b, &[line, curve], false, &r, angle, &format!("{degrees} degrees, flip {flip}"));
            }
        }
    }

    /// A wall 20 high on the natural spline through `points`, as the app extrudes a fit spline: one
    /// face, the spline whole.
    fn fit_wall(points: &[(f64, f64)]) -> Body {
        let points: Vec<Vec2> = points.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
        let pieces = solidcore_ops::fit_projection::fit_beziers(&points, false).unwrap();
        let chain = pieces.into_iter().map(|[p0, p1, p2, p3]| solidcore_record::Seg2::Cubic { p0, p1, p2, p3 }).collect();
        crate::extrude_sheet_whole_curves(&Plane::named("XY").unwrap(), &[chain], 0.0, 20.0, &|_, _| true).unwrap()
    }

    /// The settings of a strip `d` wide along the face's normal.
    fn normal_strip(d: f64, flip: bool) -> Ruled {
        Ruled { distance: d, mode: RuledMode::Normal, flip, corners: RuledCorners::Mitre, face: None, chain_side: None }
    }

    /// #40871: the parabola y = 8 - 0.08 (x - 10)² bends tightest at its top, to a radius of
    /// 1 / 0.16 = 6.25. A strip on its inside folds once it is wider than that, and is built with
    /// a note saying so; on the outside none does. Surface Extend's strip, held to its rulings,
    /// is refused as folding from the same width on. Handles given shape the strip, and are not
    /// noted.
    #[test]
    fn a_strip_wider_than_its_edge_s_tightest_bend_is_noted() {
        let conic = solidcore_record::Seg2::Conic { a: Vec2::new(0.0, 0.0), apex: Vec2::new(10.0, 16.0), b: Vec2::new(20.0, 0.0), w: 1.0 };
        let wall = crate::extrude_sheet(&Plane::named("XY").unwrap(), &[vec![conic]], 0.0, 20.0).unwrap();
        let top = Vec3::new(10.0, 8.0, 20.0);
        // The wall's normal points to the inside of its bend. The strips as planned: some can't be
        // built yet for another reason (#40675).
        let noted = |d: f64, flip: bool| planned(&wall, &[top], &normal_strip(d, flip), &[], Follow::OrSmoother, true).unwrap().notes;
        for d in [1.0, 6.0, 6.24] {
            assert_eq!(noted(d, false), [], "{d}");
        }
        for d in [6.26, 8.0, 14.0] {
            let inside = noted(d, false);
            let [RuledNote::Folds { at, up_to }] = inside.as_slice() else { panic!("{d}: {inside:?}") };
            assert!((up_to - 6.25).abs() < 1e-4 && at.dist(top) < 0.05, "{d}: {inside:?}");
        }
        for d in [1.0, 6.24, 6.26, 14.0] {
            assert_eq!(noted(d, true), [], "outside, {d}");
        }
        for (d, flip) in [(6.0, false), (6.5, false), (6.0, true), (6.5, true)] {
            let closely = ruled_surface_close(&wall, &[top], &normal_strip(d, flip), 1e-3);
            assert_eq!(!noted(d, flip).is_empty(), closely.is_err_and(|e| e.to_string().contains("fold over itself")), "{d} {flip}");
        }
        let r = normal_strip(8.0, false);
        let handles = ruled_far_handles(&wall, &[top], &r).unwrap();
        assert_eq!(planned(&wall, &[top], &r, &handles, Follow::OrSmoother, true).unwrap().notes, []);
    }

    /// #40871, the issue's two walls. The arch through (0, 0), (10, 8), (20, 0) bends to a radius
    /// of 4.17 at its top (y'' = 3 · 8 / 10² there, the natural spline's): 6 wide the strip
    /// inside folds. The horseshoe bends to 8.06 only, but its neck is 10 across: 6 wide the
    /// strip inside runs into itself there, 4 wide it does not. Neither strip's shape changes:
    /// the areas are 0.72.1's.
    #[test]
    fn a_strip_that_runs_into_itself_at_a_neck_is_noted() {
        let arch = fit_wall(&[(0.0, 0.0), (10.0, 8.0), (20.0, 0.0)]);
        let strip = |wall: &Body, at: Vec3, d: f64, flip: bool| {
            let (strip, notes) = ruled_surface_noted(wall, &[at], &normal_strip(d, flip), &[]).unwrap();
            (area(&strip), notes)
        };
        let top = Vec3::new(10.0, 8.0, 20.0);
        let (inside, notes) = strip(&arch, top, 6.0, false);
        assert!((inside - 144.20).abs() < 0.01, "{inside}");
        let [RuledNote::Folds { up_to, .. }] = notes.as_slice() else { panic!("{notes:?}") };
        assert!((up_to - 100.0 / 24.0).abs() < 1e-4, "{up_to}");
        assert_eq!(strip(&arch, top, 6.0, true).1, []);
        let horseshoe =
            fit_wall(&[(-12.0, 27.8), (-5.0, 14.6), (-7.7, 9.2), (-11.3, -4.1), (0.0, -12.0), (11.3, -4.1), (7.7, 9.2), (5.0, 14.6), (12.0, 27.8)]);
        let foot = Vec3::new(0.0, -12.0, 20.0);
        let (inside, notes) = strip(&horseshoe, foot, 6.0, true);
        assert!((inside - 489.78).abs() < 0.01, "{inside}");
        let [RuledNote::CrossesItself { at }] = notes.as_slice() else { panic!("{notes:?}") };
        assert!(at.dist(foot) < 1e-6, "{at:?}");
        assert_eq!(strip(&horseshoe, foot, 6.0, false).1, []);
        assert_eq!(strip(&horseshoe, foot, 4.0, true).1, []);
    }

    /// Strips along x off an arc of radius 10 that starts at 0 degrees: past 90 the arc comes back and
    /// the strip lies on itself. That is said (or the strip refused) for every such arc, also where
    /// the 90 degrees fall on a parameter that is read, as halfway along the second half of one to
    /// 120, where the strip runs along its edge.
    #[test]
    fn a_strip_off_an_arc_that_comes_back_is_never_passed_over() {
        for end in [60.0_f64, 85.0, 95.0, 105.0, 112.5, 120.0, 135.0, 144.0, 150.0, 160.0, 170.0] {
            let sweep = end.to_radians();
            let arc = solidcore_record::Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep };
            let wall = crate::extrude_sheet(&Plane::named("XY").unwrap(), &[vec![arc]], 0.0, 10.0).unwrap();
            let at = Vec3::new(10.0 * (sweep / 2.0).det_cos(), 10.0 * (sweep / 2.0).det_sin(), 10.0);
            for (direction, distance) in [(Vec3::X, 5.0), (Vec3::X, 1.0), (Vec3::X * -1.0, 5.0)] {
                let r = Ruled {
                    distance,
                    mode: RuledMode::Direction(direction),
                    flip: false,
                    corners: RuledCorners::Mitre,
                    face: None,
                    chain_side: None,
                };
                let said = planned(&wall, &[at], &r, &[], Follow::OrSmoother, true).map_or(true, |plan| !plan.notes.is_empty());
                assert_eq!(said, end > 90.0, "{end} {direction:?} {distance}");
            }
        }
    }

    /// Each strip is made in place of the edge it stands on; a corner face in place of the two
    /// edges meeting at it.
    #[test]
    fn strips_come_from_their_edges() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let rim = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0)];
        let r = Ruled { corners: RuledCorners::Round, ..ruled(RuledMode::Tangent, 2.0, Vec3::new(5.0, 5.0, 10.0)) };
        let s = ruled_surface(&b, &rim, &r).unwrap();
        let h = s.history().unwrap();
        let edges = |k: usize| h.faces.get(k).unwrap().origins.iter().filter(|o| matches!(o, FaceOrigin::Edge { operand: 0, .. })).count();
        let counts: Vec<usize> = (0..s.face_count()).map(edges).collect();
        assert_eq!(counts.iter().filter(|n| **n == 1).count(), 2, "{counts:?}");
        assert!(counts.iter().all(|n| *n == 1 || *n == 2), "{counts:?}");
    }

    /// #41874: a strip 5 wide along x off an arc of radius 10 that starts at 0 degrees. To 90 it covers
    /// 5 times the arc's rise; past that the arc comes down again and the strip lies on itself, which
    /// a flat face can't be: at any width and either way along x it is refused, with the reason. One
    /// that leaves the arc's plane does not fold.
    #[test]
    fn a_flat_strip_whose_edge_turns_back_is_refused() {
        let wall = |start: f64, end: f64| {
            let (start, end) = (start.to_radians(), end.to_radians());
            let arc = solidcore_record::Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start, sweep: end - start };
            let sheet = crate::extrude_sheet(&Plane::named("XY").unwrap(), &[vec![arc]], 0.0, 10.0).unwrap();
            let middle = (start + end) / 2.0;
            (sheet, [Vec3::new(10.0 * middle.det_cos(), 10.0 * middle.det_sin(), 10.0)])
        };
        let strip = |(start, end): (f64, f64), direction: Vec3, d: f64| {
            let (sheet, at) = wall(start, end);
            ruled_surface(
                &sheet,
                &at,
                &Ruled {
                    distance: d,
                    mode: RuledMode::Direction(direction),
                    flip: false,
                    corners: RuledCorners::Mitre,
                    face: None,
                    chain_side: None,
                },
            )
        };
        for (end, rise) in [(60.0, 75f64.sqrt()), (85.0, 9.961946980917455), (89.9, 9.999984769132877)] {
            let built = strip((0.0, end), Vec3::X, 5.0).unwrap();
            assert!((area(&built) - 5.0 * rise).abs() < 1e-6, "{end}: {}", area(&built));
        }
        for (range, direction, d) in [
            ((0.0, 95.0), Vec3::X, 5.0),
            ((0.0, 120.0), Vec3::X, 5.0),
            ((0.0, 120.0), Vec3::X, 1.0),
            ((0.0, 120.0), Vec3::X, 25.0),
            ((0.0, 120.0), Vec3::X * -1.0, 5.0),
            ((0.0, 170.0), Vec3::X, 5.0),
            ((0.0, 180.0), Vec3::X, 5.0),
            ((60.0, 300.0), Vec3::X, 5.0),
        ] {
            let e = strip(range, direction, d).expect_err("folds").to_string();
            assert!(e.contains("fold back over itself"), "{range:?} {direction:?} {d}: {e}");
        }
        for direction in [Vec3::Z, Vec3::new(1.0, 0.0, 0.5)] {
            assert!(strip((0.0, 120.0), direction, 5.0).is_ok(), "{direction:?}");
        }
        assert!((area(&strip((0.0, 120.0), Vec3::Z, 5.0).unwrap()) - 5.0 * 10.0 * 120f64.to_radians()).abs() < 1e-6);
    }

    /// Hostile settings are refused, never a panic: a zero, negative or non-finite distance, a
    /// non-finite angle, no direction, a direction along the edge, edges that branch.
    #[test]
    fn hostile_settings_are_refused() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let edge = [Vec3::new(5.0, 0.0, 10.0)];
        let top = Vec3::new(5.0, 5.0, 10.0);
        for d in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e300] {
            assert!(ruled_surface(&b, &edge, &ruled(RuledMode::Normal, d, top)).is_err(), "{d}");
        }
        for m in [
            RuledMode::Angle { angle: f64::NAN, reference: None },
            RuledMode::Angle { angle: 0.5, reference: Some(Vec3::ZERO) },
            RuledMode::Angle { angle: 0.5, reference: Some(Vec3::X) },
            RuledMode::Direction(Vec3::ZERO),
            RuledMode::Direction(Vec3::X),
            RuledMode::Direction(Vec3::new(f64::NAN, 0.0, 1.0)),
        ] {
            assert!(ruled_surface(&b, &edge, &ruled(m, 2.0, top)).is_err(), "{m:?}");
        }
        // Three edges meeting at a corner branch.
        let corner = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(0.0, 5.0, 10.0), Vec3::new(0.0, 0.0, 5.0)];
        assert!(ruled_surface(&b, &corner, &ruled(RuledMode::Normal, 2.0, top)).is_err());
        assert!(ruled_surface(&b, &[], &ruled(RuledMode::Normal, 2.0, top)).is_err());
        assert!(ruled_surface(&b, &[Vec3::new(500.0, 0.0, 0.0)], &ruled(RuledMode::Normal, 2.0, top)).is_err());
    }
}
