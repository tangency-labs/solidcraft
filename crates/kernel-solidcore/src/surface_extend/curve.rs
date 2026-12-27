//! Extend up to a curve: the new edge is that curve, where it lies on the sheet's own extension.
//!
//! The curve becomes a tool, and the extension goes up to it by the one up-to-target path
//! ([`super::extend_surface_noted`] with [`ExtendLimit::UpTo`]): the same search, refusals and cut
//! back as up to a plane or a face. Only the tool and the length to start from are worked out here,
//! and how far the new edge is from the curve. The surface is never bent to reach it.
//!
//! The tool is the curve swept square to the extension, along the mean normal of the extension where
//! the curve lies over it ([`crate::splitface::swept_over`]): a curve on the extension cuts it along
//! itself, whatever sketch it was drawn in. The extension read for that is one long enough that no
//! point of the curve is nearest its far edge, so it lies under all of the curve that it can. Where the
//! sweep meets the sheet or its extension a second time (the far side of a tube open along one side) it
//! is kept to half way there. A curve that goes round a sheet, closed (a tube's end) or more than half
//! way, has no one normal: its tool is the plane it lies in. A closed one that turns out to lie beside the
//! extension on that plane, going round none of it ([`solidcore_ops::curve_spread::ring_apart`]), is refused.
//!
//! A curve that crosses the sheet as it was is told by splitting that sheet with the same tool
//! ([`crosses_the_sheet`]). One that crosses the picked edge itself is taken: the sheet ends on it,
//! longer on one side and trimmed on the other ([`super::Crossed::Cut`]). Up to any other curve the sheet
//! as it was stays whole ([`super::Crossed::Kept`]). Any other part of the sheet cut off is refused, but where
//! only the curve's straight run-on past an end cuts it, and there is a gap before it, the run-on stops in
//! that gap ([`clear_of_the_sheet`]).
//!
//! The new edge is then measured against the curve all along ([`solidcore_ops::curve_spread`]: the
//! largest distance, with a bound on what is missed). Where it is farther off than two such edges may be
//! for Stitch to close at its default tolerance, and than the kernel's working tolerance, that is said:
//! how far, and where. An edge that runs on past an end of the curve is told apart
//! ([`ExtendNote::PassesCurveBy`], [`ExtendNote::RunsPastCurveEnd`]).

use solidcraft_geom::prelude::*;
use std::collections::BTreeSet;

use solidcore_ops::curve_spread::{Piece, Reading};
use solidcore_ops::extend::{ExtendRefusal, FLAT_RUN_OFF_OF_A_TRIMMED_EDGE};
use solidcore_ops::measure::Toward;
use solidcore_ops::ruled_strip::{Reach, far_tolerance};
use solidcore_record::{Plane, Vec3, brep};

use super::{Attempted, Crossed, ExtendLimit, ExtendMode, ExtendNote, ExtendOptions, FIRST_ROOM, GROW_SAMPLES, REACH, Refusal};
use super::{
    connected_faces, continued, edge_middle, extend_meeting, extend_surface, face_origins, failed, halts, nearest_boundary_edge, off_seams,
    on_tolerance, picked_edges, searched,
};
use crate::body::Body;
use crate::splitface::{Over, ToolSide, run_on_to_gaps, split_if_crossed, swept_over};
use crate::{KernelError, PathSeg, Result, SplitTool};

/// `body`'s boundary edges picked by `at` extended up to the curve `curves`, one or more pieces that
/// join end to end, in any order and either way round (`mode` and `neighbours` as [`ExtendOptions`]
/// give them): up to the curve swept square to the extension (see the module notes), with what is to
/// be said where the new edge is not the curve.
///
/// # Errors
/// [`KernelError::Invalid`] for no curve, pieces that don't join into one, an Angle extension (not
/// supported yet), a curve the extension never comes to lie under, one that crosses the sheet anywhere
/// but across a picked edge, one round the sheet that lies in no plane, and a closed one that goes round
/// none of the extension; [`KernelError::Failed`] where the new edge could not be measured against the curve;
/// and [`super::extend_surface`]'s, up to that tool.
pub fn extend_up_to_curve(
    body: &Body,
    at: &[Vec3],
    curves: Vec<Vec<PathSeg>>,
    mode: ExtendMode,
    neighbours: bool,
) -> Result<(Body, Vec<ExtendNote>)> {
    body.require_brep("extend")?;
    if mode == ExtendMode::Law {
        return Err(KernelError::Invalid("not supported yet: an Angle extension up to a curve (pick a plane or a face)".into()));
    }
    if at.is_empty() || at.len() > super::MAX_PICKS || at.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("pick the edges to extend".into()));
    }
    let chain = joined(curves)?;
    let record = crate::native::brep_record(body)?;
    let picked = picked_edges(&record, body.size(), &off_seams(&record, body.size(), at)?)?;
    let (tool, first) = tool_of(body, at, &picked, &chain, mode)?;
    let (tool, crossed) = clear_of_the_sheet(body, at, &picked, tool, first, mode)?;
    let mut notes = Vec::new();
    let opts = ExtendOptions { mode, limit: ExtendLimit::UpTo(&tool), neighbours, angle: 0.0 };
    let (out, _) = extend_meeting(body, at, &opts, first, crossed, &mut notes)?;
    notes.extend(off_the_curve(body, &out, &tool, &chain)?);
    Ok((out, notes))
}

/// The kernel's working tolerance: how far off its exact place an edge may lie where two surfaces meet, on
/// a sheet of any size.
const WORKING: f64 = 1e-5;

/// How near two ends of the pieces of a curve are the same point.
const JOINS: f64 = WORKING;

/// How near two ends that are not the same point are taken for a joint that was missed, to say by how
/// much, rather than for two curves.
const NEARLY_JOINS: f64 = 1e-2;

/// The pieces `curves` as one curve, end to end, each turned round where it runs the other way.
fn joined(mut curves: Vec<Vec<PathSeg>>) -> Result<Vec<PathSeg>> {
    let ends = |segs: &[PathSeg]| segs.first().zip(segs.last()).map(|(a, b)| [a.start(), b.end()]);
    if curves.iter().any(|segs| ends(segs).is_none_or(|[a, b]| !a.is_finite() || !b.is_finite())) {
        return Err(KernelError::Invalid("a curve to extend up to has no points".into()));
    }
    let turned = |segs: Vec<PathSeg>| -> Vec<PathSeg> { segs.iter().rev().map(PathSeg::reversed).collect() };
    let mut chain = curves.pop().ok_or_else(|| KernelError::Invalid("pick a curve to extend up to".into()))?;
    while !curves.is_empty() {
        let Some([start, end]) = ends(&chain) else { break };
        let next = curves.iter().enumerate().find_map(|(i, segs)| {
            let [a, b] = ends(segs)?;
            let meets = |p: Vec3, q: Vec3| p.dist(q) <= JOINS;
            // Whether it goes before the chain, and whether it is turned round for that.
            [(false, meets(end, a), false), (false, meets(end, b), true), (true, meets(start, b), false), (true, meets(start, a), true)]
                .into_iter()
                .find_map(|(before, joins, turn)| joins.then_some((i, before, turn)))
        });
        let Some((i, before, turn)) = next else {
            let left = curves.iter().filter_map(|segs| ends(segs)).flatten();
            let gap = left.flat_map(|p| [p.dist(start), p.dist(end)]).fold(f64::INFINITY, f64::min);
            let by = if gap <= NEARLY_JOINS { format!(" (two of their ends are {gap:.2e} mm apart)") } else { String::new() };
            return Err(KernelError::Invalid(format!("the curves to extend up to don't join end to end{by}: pick those of one curve")));
        };
        let piece = curves.swap_remove(i);
        let piece = if turn { turned(piece) } else { piece };
        let rest = if before { std::mem::replace(&mut chain, piece) } else { piece };
        chain.extend(rest);
    }
    Ok(chain)
}

/// Whether the curve `chain` closes on itself.
fn closes(chain: &[PathSeg]) -> bool {
    let arr = |p: Vec3| [p.x, p.y, p.z];
    chain.first().zip(chain.last()).is_some_and(|(a, b)| solidcore_ops::curve_sweep::closes(arr(a.start()), arr(b.end())))
}

/// The tool the curve `chain` is for an extension of `body` past its edges `picked`, picked by `at`,
/// and the length of an extension that lies under it (see the module notes); no length for a plane, which
/// says itself how far it is.
fn tool_of(body: &Body, at: &[Vec3], picked: &[(usize, usize)], chain: &[PathSeg], mode: ExtendMode) -> Result<(SplitTool<'static>, Option<f64>)> {
    let record = crate::native::brep_record(body)?;
    let at = &off_seams(&record, body.size(), at)?;
    let middles = picked.iter().map(|(e, _)| edge_middle(&record, *e)).collect::<Result<Vec<_>>>()?;
    let size = body.size().max(1e-6);
    if closes(chain)
        && let Round::Plane(plane) = plane_round(chain, &middles, size * 1e-6)?
    {
        return Ok((SplitTool::Plane(plane), None));
    }
    // Long enough to lie under all of the curve that it can (a path on a surface runs longer than
    // the straight way); one too long for the surface is shortened.
    let (lo, hi) = crate::splitface::bounds_of(chain).ok_or_else(|| KernelError::Invalid("the curve to extend up to has no points".into()))?;
    let far = middles
        .iter()
        .map(|p| solidcore_ops::measure::box_max_distance_to_point(lo, hi, [p.x, p.y, p.z]))
        .try_fold(0.0f64, |far, d| d.map(|d| far.max(d)))
        .map_err(|e| failed("curve distance", e.to_string()))?;
    let longest = size * REACH;
    let on = on_tolerance(body, body);
    let mut nowhere = None;
    // The longest that lies under some of the curve: taken where none lies under all of it.
    let mut some: Option<(SplitTool<'static>, f64)> = None;
    let found = searched((FIRST_ROOM * far).max(super::FIRST_REACH * size).min(longest), longest, "curve", |length| {
        let (long, faces) = lengthened(body, at, picked, length, mode).map_err(|r| short_of_a_turn(r, picked))?;
        let sheet = sheet_of_faces(&long, &faces);
        let (over, beside) = swept_over(&long, &faces, &sheet, chain, on)?;
        let tool = match over {
            Over::Swept(tool) => tool,
            Over::TurnsBack => return Ok(Some(None)),
            Over::Nowhere(e) => {
                nowhere.get_or_insert(e);
                return Ok(None);
            }
        };
        if runs_past(body, &long, faces, &beside, far_tolerance(body.size(), length))? {
            if some.as_ref().is_none_or(|(_, l)| length > *l) {
                some = Some((tool, length));
            }
            return Ok(None);
        }
        Ok(Some(Some((tool, length))))
    });
    let never = |why: &str| Err(KernelError::Invalid(format!("the extension never comes to lie under the curve{why}")));
    match (found, some) {
        (Ok(Reach::Cut(Some((tool, length)))), _) => Ok((tool, Some(length))),
        // Round most of a tube there is no one way to sweep the curve either: its plane, again.
        (Ok(Reach::Cut(None)), _) => match plane_round(chain, &middles, size * 1e-6)? {
            Round::Plane(plane) => Ok((SplitTool::Plane(plane), None)),
            Round::Touches => Err(KernelError::Invalid(
                "the curve goes round the sheet and its plane passes through the middle of a picked edge: there is nothing to extend there".into(),
            )),
        },
        (Err(e), _) if halts(&e) => Err(e),
        (_, Some((tool, length))) => Ok((tool, Some(length))),
        (Err(e), None) => Err(e),
        (Ok(Reach::Missed), None) => never(&nowhere.map(|e| format!(" ({})", why(&e))).unwrap_or_default()),
        (Ok(Reach::Folded), None) => {
            Err(KernelError::Invalid("the extension folds over itself or leaves its surface before it reaches the curve".into()))
        }
    }
}

/// The refusal `r` of an extension past one edge that would wrap past a full turn, without the length
/// the kernel names as the longest: the turn itself, where the strip would close on the sheet it
/// started from. The search then looks for a length between the ones that miss and the turn.
fn short_of_a_turn(r: Refusal, picked: &[(usize, usize)]) -> Refusal {
    match r {
        Refusal::TooFar { at, distance, why: ExtendRefusal::OverATurn, .. } if picked.len() == 1 => {
            Refusal::TooFar { at, distance, why: ExtendRefusal::OverATurn, largest: None }
        }
        r => r,
    }
}

/// The far edges of the extension `long` of `body`: those of its faces `faces` with neither end on
/// `body` within `tol` (as [`super::keeps_far_edge`] tells them of an extension that is cut).
fn far_edges(body: &Body, long: &Body, faces: &BTreeSet<usize>, tol: f64) -> Result<Vec<crate::EdgeInfo>> {
    let r = long.record();
    let edges: BTreeSet<usize> = faces
        .iter()
        .filter_map(|f| r.faces.get(*f))
        .flat_map(|f| &f.loops)
        .flat_map(|l| match l {
            brep::Loop::Edges { edges } => edges.as_slice(),
            brep::Loop::Vertex { .. } => &[],
        })
        .map(|u| u.edge as usize)
        .collect();
    let off = |p: &Vec3| body.face_at(*p, tol).is_none();
    let far = long.edges(tol)?.into_iter().filter(|e| edges.contains(&e.index));
    Ok(far.filter(|e| e.points.first().is_some_and(off) && e.points.last().is_some_and(off)).collect())
}

/// Whether the curve runs on past the end of the extension `long` of `body`: one of `beside`, the
/// nearest points of its faces `faces` to the curve's points that lie beside them, is inside a far
/// edge. One at the end of a far edge is past the extension's side, where no length helps.
fn runs_past(body: &Body, long: &Body, faces: Vec<usize>, beside: &[Vec3], tol: f64) -> Result<bool> {
    if beside.is_empty() {
        return Ok(false);
    }
    let form = long.ops_body().ok_or_else(|| failed("the far edge", "the extension has no solidcore form"))?;
    let (ops, order) = &*form;
    for far in far_edges(body, long, &faces.into_iter().collect::<BTreeSet<_>>(), tol)? {
        let ends = [far.points.first(), far.points.last()];
        for p in beside.iter().filter(|p| ends.iter().flatten().all(|end| end.dist(**p) > tol)) {
            let near = ops.edge_closest_point(order, far.index, [p.x, p.y, p.z]).map_err(|e| failed("the far edge", e.to_string()))?;
            if near.is_some_and(|c| c.distance <= tol) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `tool`, the curve's, where it cuts no part of the sheet `body` off ([`crosses_the_sheet`]). Where it does,
/// the tool with the curve's run-on stopped in the gap before the next part of the sheet
/// ([`run_on_to_gaps`], read on the extension `first` long), where that cuts none off: another arm of a U is
/// not in the way of a line drawn over one arm alone. With it, what the extension may make of the sheet as
/// it was ([`crosses_the_sheet`]).
///
/// # Errors
/// [`crosses_the_sheet`]'s, where the curve itself cuts a part off, or its run-on does with no gap before it.
fn clear_of_the_sheet(
    body: &Body,
    at: &[Vec3],
    picked: &[(usize, usize)],
    tool: SplitTool<'static>,
    first: Option<f64>,
    mode: ExtendMode,
) -> Result<(SplitTool<'static>, Crossed)> {
    let refused = match crosses_the_sheet(body, picked, &tool) {
        Ok(crossed) => return Ok((tool, crossed)),
        Err(e @ KernelError::Invalid(_)) => e,
        Err(e) => return Err(e),
    };
    let Some(length) = first else { return Err(refused) };
    let record = crate::native::brep_record(body)?;
    let (long, faces) = lengthened(body, &off_seams(&record, body.size(), at)?, picked, length, mode)?;
    let sheet = sheet_of_faces(&long, &faces);
    let Some(stopped) = run_on_to_gaps(&long, &faces, &sheet, &tool, on_tolerance(body, &long))? else { return Err(refused) };
    let crossed = crosses_the_sheet(body, picked, &stopped)?;
    Ok((stopped, crossed))
}

/// The faces of `body` joined to one of `faces`, those too.
fn sheet_of_faces(body: &Body, faces: &[usize]) -> Vec<usize> {
    connected_faces(body.record()).into_iter().filter(|sheet| sheet.iter().any(|f| faces.contains(f))).flatten().collect()
}

/// Refuses a curve whose `tool` cuts the sheet `body` as it is, asked by splitting it there: the faces
/// joined to a grown one. A picked face cut only into parts that each keep some of a picked edge another
/// part keeps some of too is taken: the curve crosses that edge, and the sheet ends on it, longer on one
/// side and trimmed on the other ([`Crossed::Cut`]). A part with a picked edge all to itself is cut off as
/// any other. A sheet not cut at all is to be kept so ([`Crossed::Kept`]). A part that lies on the tool (a
/// sliver along an edge the curve follows) is none.
///
/// # Errors
/// [`KernelError::Invalid`] for a curve that cuts any other part off, or runs into the sheet and
/// ends there.
fn crosses_the_sheet(body: &Body, picked: &[(usize, usize)], tool: &SplitTool) -> Result<Crossed> {
    let grows = |sheet: &Vec<usize>| picked.iter().any(|(_, f)| sheet.contains(f));
    let faces: Vec<usize> = connected_faces(body.record()).into_iter().filter(grows).flatten().collect();
    let crosses = || {
        let or_its_run_on = if matches!(tool, SplitTool::Curves3d { .. }) { ", or the straight line it runs on along past an end," } else { "" };
        KernelError::Invalid(format!(
            "the target{or_its_run_on} crosses the sheet itself: an extension only goes on past the picked edge (Trim cuts a sheet back to a curve)"
        ))
    };
    let (split, map) = match split_if_crossed(body, &faces, tool) {
        Ok(Some(split)) => split,
        Ok(None) => return Ok(Crossed::Kept),
        Err(KernelError::Invalid(_)) => return Err(crosses()),
        Err(e) => return Err(e),
    };
    let on = on_tolerance(body, &split);
    let side = ToolSide::of(tool, body)?;
    let inside = crate::surface_untrim::face_points(&split)?;
    let form = body.ops_body().ok_or_else(|| failed("the sheet's edges", "the sheet has no solidcore form"))?;
    let (ops, order) = &*form;
    let r = split.record();
    let mut crossed = Crossed::Kept;
    for f in &faces {
        let mut parts: Vec<usize> = map.iter().enumerate().filter(|(_, of)| *of == f).map(|(part, _)| part).collect();
        parts.retain(|part| inside.get(*part).is_none_or(|p| side.at(*p).abs() > on));
        if parts.len() < 2 {
            continue;
        }
        let own: Vec<usize> = picked.iter().filter(|(_, of)| of == f).map(|(e, _)| *e).collect();
        // the picked edges each part keeps some of
        let mut kept: Vec<BTreeSet<usize>> = Vec::new();
        for part in parts {
            let mut keeps = BTreeSet::new();
            for (i, _) in r.edges.iter().enumerate().filter(|(_, e)| matches!(e.uses.as_slice(), [only] if only.face as usize == part)) {
                let p = edge_middle(r, i)?;
                for e in &own {
                    let near = ops.edge_closest_point(order, *e, [p.x, p.y, p.z]).map_err(|e| failed("the picked edge", e.to_string()))?;
                    if near.is_some_and(|c| c.distance <= on) {
                        keeps.insert(*e);
                    }
                }
            }
            kept.push(keeps);
        }
        let shares = |(i, keeps): (usize, &BTreeSet<usize>)| kept.iter().enumerate().any(|(j, other)| i != j && !keeps.is_disjoint(other));
        if !kept.iter().enumerate().all(shares) {
            return Err(crosses());
        }
        crossed = Crossed::Cut;
    }
    Ok(crossed)
}

/// Why a curve round the sheet is refused.
const NO_PLANE: &str = "not supported yet: extending up to a curve that goes round the sheet and lies in no plane";

/// The reason a refusal gives, alone.
fn why(e: &KernelError) -> String {
    match e {
        KernelError::Invalid(why) => why.clone(),
        e => e.to_string(),
    }
}

/// The extension `length` long, to read where the curve lies over it, and its faces that grew. One
/// tangent off an edge trimmed within a curved surface runs off as its own strip, or grows along the
/// surface ([`super::extend_surface`]): all its faces.
fn lengthened(body: &Body, at: &[Vec3], picked: &[(usize, usize)], length: f64, mode: ExtendMode) -> Attempted<(Body, Vec<usize>)> {
    match continued(body, at, picked, length, mode, false) {
        Ok((long, grown, ..)) => {
            let faces = face_origins(&long)?.into_iter().enumerate().filter(|(_, was)| grown.contains_key(was)).map(|(f, _)| f).collect();
            Ok((long, faces))
        }
        Err(Refusal::Other(KernelError::Invalid(m))) if mode == ExtendMode::Tangent && m.contains(FLAT_RUN_OFF_OF_A_TRIMMED_EDGE) => {
            let long = extend_surface(body, at, &ExtendOptions { mode, limit: ExtendLimit::Distance(length), neighbours: true, angle: 0.0 })?;
            let faces = (0..long.face_count()).collect();
            Ok((long, faces))
        }
        Err(e) => Err(e),
    }
}

/// How a closed curve, or one round most of the sheet, lies to the sheet it goes round ([`plane_round`]).
enum Round {
    /// The sheet comes at the curve's plane from outside it: the plane cuts the extension at the curve.
    Plane(Plane),
    /// The middle of a picked edge lies in the curve's plane: the curve lies round the edge on the
    /// sheet's own plane, as a circle round a disc does, or touches the edge.
    Touches,
}

/// The plane the curve `chain` lies in, unless a middle of a picked edge (`middles`) lies in it too,
/// within `on`.
///
/// # Errors
/// [`KernelError::Invalid`] where it lies in no plane.
fn plane_round(chain: &[PathSeg], middles: &[Vec3], on: f64) -> Result<Round> {
    let curves: Vec<brep::Curve> = crate::point_path::record_curves_of_path(chain)?.into_iter().map(|(curve, _)| curve).collect();
    let found = solidcore_ops::curve_plane::plane_of(&curves).map_err(|e| failed("the curve's plane", e.to_string()))?;
    let plane =
        found.and_then(|p| Plane::from_normal(Vec3::from(p.origin), Vec3::from(p.normal))).ok_or_else(|| KernelError::Invalid(NO_PLANE.into()))?;
    Ok(if middles.iter().all(|p| plane.height(*p).abs() > on) { Round::Plane(plane) } else { Round::Touches })
}

/// What is to be said of `out` (`body` extended up to `tool`, the curve `chain`'s): how far its new
/// edge is from the curve at the most, beside it and past its ends. Beside it, where that is more than
/// half the gap Stitch closes at its default tolerance: two sheets up to one curve may each be off it. On a
/// sheet under about 20 mm that is less than [`WORKING`], by which a new edge may be off a curve that does
/// lie on the extension: there, where it is more than that.
///
/// # Errors
/// [`KernelError::Invalid`] where the curve is closed and the new edge, on its plane, lies beside it;
/// [`KernelError::Failed`] where the new edge is not found or can't be measured.
fn off_the_curve(body: &Body, out: &Body, tool: &SplitTool, chain: &[PathSeg]) -> Result<Vec<ExtendNote>> {
    let on = (10.0 * out.tolerance().max(body.tolerance())).max(out.size() * 1e-6);
    let new = new_edges(body, out, tool, on)?;
    if new.is_empty() {
        return Err(KernelError::Failed("extend: the extension's new edge could not be found to measure it against the curve".into()));
    }
    let curve = crate::point_path::record_curves_of_path(chain)?;
    if closes(chain)
        && let SplitTool::Plane(plane) = tool
        && solidcore_ops::curve_spread::ring_apart(&new, &curve, plane.normal().into(), on)
            .map_err(|e| failed("whether the curve goes round the extension", e.to_string()))?
            == Some(true)
    {
        return Err(KernelError::Invalid(
            "the closed curve goes round none of the extension: where the extension meets the curve's plane, it lies beside the curve".into(),
        ));
    }
    let told = (0.5 * crate::surfaces::stitch_reach(out.size())).max(WORKING);
    let sweep = match tool {
        SplitTool::Curves3d { wires } => wires.first().map(|w| [w.along.x, w.along.y, w.along.z]),
        _ => None,
    };
    let how = Reading { closed: closes(chain), sweep, on, within: 0.1 * told };
    let spread = solidcore_ops::curve_spread::spread(&new, &curve, &how)
        .map_err(|e| failed("the new edge's distance from the curve", e.to_string()))?
        .ok_or_else(|| KernelError::Failed("extend: the new edge's distance from the curve could not be measured".into()))?;
    let beside = spread.beside.filter(|s| s.distance + spread.within > told);
    let beside = beside.map(|s| ExtendNote::PassesCurveBy { distance: s.distance, at: Vec3::from(s.at) });
    let past = spread.past.map(|s| ExtendNote::RunsPastCurveEnd { distance: s.distance, at: Vec3::from(s.at) });
    Ok(beside.into_iter().chain(past).collect())
}

/// Points along an edge that tell whether it was one of the sheet's own ([`new_edges`]).
const OWN_SAMPLES: usize = 3;

/// The curves of the boundary edges of `out` that lie on `tool` all along, within `on`, each over its
/// edge, but not of those that lie along an edge `body` had: an edge of the sheet that happens to lie in
/// the tool's plane is no new edge.
fn new_edges(body: &Body, out: &Body, tool: &SplitTool, on: f64) -> Result<Vec<Piece>> {
    let side = ToolSide::of(tool, out)?;
    let form = out.ops_body().ok_or_else(|| failed("the new edge", "the extension has no solidcore form"))?;
    let (ops, order) = &*form;
    let r = out.record();
    let mut new = Vec::new();
    for (i, e) in r.edges.iter().enumerate().filter(|(_, e)| e.uses.len() == 1) {
        let inside = |n: usize| ops.edge_points(order, i, n).map_err(|err| failed("the new edge", err.to_string()));
        let ends = e.vertices.map(|v| r.vertices.get(v as usize).map(|v| v.point));
        let [Some(start), Some(end)] = ends else { return Err(failed("the new edge", format!("edge {i} has no ends"))) };
        let along: Vec<[f64; 3]> = std::iter::once(start).chain(inside(GROW_SAMPLES)?).chain([end]).collect();
        // (no side to be told is not on the tool)
        if !along.iter().all(|p| side.at(Vec3::from(*p)).abs() <= on) {
            continue;
        }
        let mut own = true;
        for p in inside(OWN_SAMPLES)? {
            own = own && nearest_boundary_edge(body, Vec3::from(p))?.is_some_and(|(_, d)| d <= on);
        }
        if own {
            continue;
        }
        // (a traced intersection has no form to bound a distance by, and the measuring says so)
        new.push((e.parameters().clone(), e.interval));
    }
    Ok(new)
}

/// Where the first extension up to a tool of 3D curves is measured to ([`super::toward_tool`]).
pub(super) fn toward_curves(tool: &SplitTool) -> Option<Toward> {
    let (lo, hi) = crate::splitface::bounds_of_curves(tool)?;
    Some(Toward::Box { lo, hi })
}

#[cfg(test)]
#[path = "curve_tests.rs"]
mod tests;
